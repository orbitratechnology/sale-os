//! `/v1/backups`: each till's own backups, kept in the object store (ADR-028). A till sends and
//! reads its own; the owner reads all of the business's, to bring a till back on a new device.
//! They are encrypted on the till with a key the cloud never sees.

use crate::Problem;
use crate::business::{Business, Caller, DevicePrincipal, not_found, problem};
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::DateTime;
use pos_cloud_db::backups::{self as db, Stored};
use pos_cloud_db::{directory, now_ms};
use pos_domain::ErrorCode;
use pos_sync::backups::{
    BackupProgress, CloudBackup, KEPT, MAX_BYTES, NewBackup, PIECE_BYTES, piece_bytes, pieces,
};
use serde::Deserialize;
use uuid::Uuid;

/// An upload that has not moved on for this long is given up.
const LEFT_AFTER_MS: i64 = 2 * 24 * 3600 * 1000;

/// Files by key, somewhere that keeps them (Cloudflare R2).
#[async_trait::async_trait]
pub trait Vault: Send + Sync {
    /// Stores `bytes` if this is their SHA-256. Storing the same under the same key again is fine.
    async fn put(&self, key: &str, bytes: Bytes, sha256: [u8; 32]) -> Result<(), VaultError>;
    async fn get(&self, key: &str) -> Result<Option<Bytes>, String>;
    /// The first keys, some or all, that begin with this.
    async fn list(&self, prefix: &str) -> Result<Vec<String>, String>;
    /// Asks for these to be deleted. The answer proves nothing: R2 says yes for a file that a
    /// lock still holds, and keeps it. [`remove`] looks again.
    async fn delete(&self, keys: Vec<String>) -> Result<(), String>;
}

/// Deletes everything whose key begins with `prefix`, and is only happy once it is gone.
pub(crate) async fn remove(vault: &dyn Vault, prefix: &str) -> Result<(), String> {
    let mut asked: Option<String> = None;
    loop {
        let keys = vault.list(prefix).await?;
        let Some(first) = keys.first().cloned() else {
            return Ok(());
        };
        if asked.as_ref() == Some(&first) {
            return Err(format!("{first} is still there: the store holds it"));
        }
        vault.delete(keys).await?;
        asked = Some(first);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("not what its SHA-256 says")]
    Damaged,
    #[error("{0}")]
    Failed(String),
}

pub(crate) fn routes() -> Router<Business> {
    let most = usize::try_from(PIECE_BYTES).unwrap_or(usize::MAX);
    Router::new().route("/backups", post(start).get(list)).route(
        "/backups/{backup_id}/pieces/{n}",
        get(read).put(store).layer(DefaultBodyLimit::max(most)),
    )
}

fn key(business: Uuid, backup_id: &str, n: u64) -> String {
    format!("{business}/{backup_id}/{n:04}")
}

fn sha256(hex: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if hex.len() != 64 {
        return None;
    }
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks(2)) {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        *byte = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Some(out)
}

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn unavailable(what: &str, e: &str) -> Problem {
    tracing::error!(error = %e, "{what}");
    problem(StatusCode::SERVICE_UNAVAILABLE, ErrorCode::Internal, "Try again")
}

fn described(b: &Stored) -> Result<NewBackup, Problem> {
    serde_json::from_str(&b.about)
        .map_err(|e| unavailable("a backup's description is unreadable", &e.to_string()))
}

fn progress(b: &Stored) -> BackupProgress {
    BackupProgress {
        have: count(b.have),
        complete: b.complete,
    }
}

/// What a description must be, and when the backup was made.
fn check(b: &NewBackup) -> Result<i64, Problem> {
    let wrong = |what: &str| Err(Problem::validation(what));
    if sha256(&b.backup_id).is_none() || b.pieces.iter().any(|p| sha256(p).is_none()) {
        return wrong("a SHA-256 is 64 digits, 0-9 and a-f");
    }
    if b.size_bytes == 0 || b.size_bytes > MAX_BYTES {
        return wrong("sizeBytes is out of range");
    }
    if u64::try_from(b.pieces.len()) != Ok(pieces(b.size_bytes)) {
        return wrong("pieces do not add up to sizeBytes");
    }
    let a = &b.about;
    if a.file_name.is_empty()
        || [&a.file_name, &a.kind, &a.app_version]
            .iter()
            .any(|t| t.chars().count() > 100)
    {
        return wrong("about holds text that is empty or too long");
    }
    if a.schema_version < 0 || a.outbox_sequence < 0 || a.sales < 0 {
        return wrong("about holds a negative number");
    }
    DateTime::parse_from_rfc3339(&a.created_at)
        .map(|t| t.timestamp_millis())
        .map_err(|_| Problem::validation("createdAt is not a time"))
}

/// A till is about to send a backup, or goes on with one: the answer says which piece is next.
async fn start(
    me: DevicePrincipal,
    State(b): State<Business>,
    ApiJson(new): ApiJson<NewBackup>,
) -> Result<Json<BackupProgress>, Problem> {
    let made_at = check(&new)?;
    if let Some(known) = db::find(&*b.db, &new.backup_id)? {
        if known.register_id != me.register_id {
            return Err(Problem::validation("another till sent this backup"));
        }
        return Ok(Json(progress(&known)));
    }
    tidy(&b, me).await?;
    let size = i64::try_from(new.size_bytes).unwrap_or(i64::MAX);
    let all = directory::stored(&*b.directory).await?;
    if all.saturating_add(size) > b.config.backup_limit_bytes {
        tracing::error!(stored = all, "the room for backups is used up");
        return Err(problem(
            StatusCode::CONFLICT,
            ErrorCode::SyncBackupsFull,
            "No room for backups",
        ));
    }
    let about = serde_json::to_string(&new).map_err(|e| unavailable("a backup", &e.to_string()))?;
    db::start(
        &*b.db,
        &db::New {
            backup_id: &new.backup_id,
            register_id: me.register_id,
            made_at,
            size_bytes: size,
            about: &about,
        },
        now_ms(),
    )?;
    directory::set_stored(&*b.directory, me.business_id, db::bytes(&*b.db)?).await?;
    Ok(Json(BackupProgress {
        have: 0,
        complete: false,
    }))
}

/// Lets go of what a till need not keep, and deletes the files of what was let go. Files that
/// cannot be deleted yet (the store holds each for a week) are tried again next time.
async fn tidy(b: &Business, me: DevicePrincipal) -> Result<(), Problem> {
    let keep = i64::try_from(KEPT).unwrap_or(i64::MAX);
    db::let_go(&*b.db, me.register_id, keep, now_ms() - LEFT_AFTER_MS)?;
    let mut gone = false;
    for old in db::to_remove(&*b.db)? {
        match remove(&*b.vault, &format!("{}/{}/", me.business_id, old.backup_id)).await {
            Ok(()) => {
                db::removed(&*b.db, &old.backup_id)?;
                gone = true;
            }
            Err(e) => tracing::info!(error = %e, "an old backup is not deleted yet"),
        }
    }
    if gone {
        directory::set_stored(&*b.directory, me.business_id, db::bytes(&*b.db)?).await?;
    }
    Ok(())
}

/// One piece. The last one finishes the backup.
async fn store(
    me: DevicePrincipal,
    State(b): State<Business>,
    ApiPath((backup_id, n)): ApiPath<(String, u64)>,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<BackupProgress>, Problem> {
    let mine = |found: Option<Stored>| {
        found
            .filter(|s| s.register_id == me.register_id)
            .ok_or_else(not_found)
    };
    let known = mine(db::find(&*b.db, &backup_id)?)?;
    let bytes = body.map_err(|e| {
        Problem::new(
            e.status(),
            ErrorCode::ValidationFailed,
            "Request too large",
            Some(e.body_text()),
        )
    })?;
    let size = count(known.size_bytes);
    if piece_bytes(size, n) != u64::try_from(bytes.len()).ok() {
        return Err(Problem::validation(
            "there is no such piece, or it is not this long",
        ));
    }
    if n < count(known.have) {
        return Ok(Json(progress(&known)));
    }
    if n > count(known.have) {
        return Err(Problem::validation(format!("piece {} is next", known.have)));
    }
    let what = described(&known)?;
    let sum = usize::try_from(n)
        .ok()
        .and_then(|n| sha256(what.pieces.get(n)?))
        .ok_or_else(not_found)?;
    b.vault
        .put(&key(me.business_id, &backup_id, n), bytes, sum)
        .await
        .map_err(|e| match e {
            VaultError::Damaged => Problem::validation("the piece was damaged on its way"),
            VaultError::Failed(e) => unavailable("a piece of a backup was not stored", &e),
        })?;
    let at = i64::try_from(n).unwrap_or(i64::MAX);
    let all = i64::try_from(pieces(size)).unwrap_or(i64::MAX);
    db::arrived(&*b.db, &backup_id, at, all, now_ms())?;
    let now = mine(db::find(&*b.db, &backup_id)?)?;
    if now.complete {
        tracing::info!(register_id = %me.register_id, bytes = size, "a till's backup arrived");
        tidy(&b, me).await?;
    }
    Ok(Json(progress(&now)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    business_id: Option<Uuid>,
}

/// The finished backups, newest first.
async fn list(
    State(b): State<Business>,
    caller: Caller,
    ApiQuery(q): ApiQuery<Named>,
) -> Result<Json<Vec<CloudBackup>>, Problem> {
    caller.may_read(q.business_id)?;
    db::list(&*b.db, caller.only_register())?
        .into_iter()
        .map(|l| {
            Ok(CloudBackup {
                about: described(&l.backup)?.about,
                size_bytes: count(l.backup.size_bytes),
                backup_id: l.backup.backup_id,
                register_id: l.backup.register_id,
                register_code: l.register_code,
                register_name: l.register_name,
            })
        })
        .collect::<Result<_, _>>()
        .map(Json)
}

/// One piece of a finished backup.
async fn read(
    State(b): State<Business>,
    caller: Caller,
    ApiPath((backup_id, n)): ApiPath<(String, u64)>,
    ApiQuery(q): ApiQuery<Named>,
) -> Result<Response, Problem> {
    caller.may_read(q.business_id)?;
    let found = db::find(&*b.db, &backup_id)?
        .filter(|s| s.complete && caller.only_register().is_none_or(|r| r == s.register_id))
        .filter(|s| piece_bytes(count(s.size_bytes), n).is_some())
        .ok_or_else(not_found)?;
    let bytes = b
        .vault
        .get(&key(caller.business_id(), &found.backup_id, n))
        .await
        .map_err(|e| unavailable("a piece of a backup could not be read", &e))?
        .ok_or_else(|| unavailable("a piece of a backup is missing", &found.backup_id))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}
