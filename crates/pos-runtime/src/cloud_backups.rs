//! A linked till's backups in the cloud (ADR-028): the newest one goes up once a day, in pieces,
//! and a cut-off upload goes on where it stopped. Only an encrypted backup is sent, and the cloud
//! never gets the key, so there it is safe but unreadable.

use crate::ApiError;
use crate::phone_folder::Fetched;
use pos_application::context::AppError;
use pos_application::link::LinkError;
use pos_application::sync::TransportError;
use pos_domain::{ErrorCode, Timestamp};
use pos_local_db::backup::{BackupInfo, BackupKind, BackupMeta};
use pos_sync::backups::{BackupAbout, CloudBackup, NewBackup, PIECE_BYTES, pieces};
use pos_sync_http::DeviceSession;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const DAY_MS: i64 = 24 * 3_600_000;
/// After a failure that will not pass by itself, the till asks again only this much later.
const REFUSED_WAIT_MS: i64 = 3_600_000;
/// How long the settings page waits to hear which backups the cloud has.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);

/// What was sent, kept in `backup-config.json`. It counts for the link it was sent under.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Sent {
    pub device_id: String,
    /// A backup whose upload has begun: it is finished before another is started.
    pub sending: Option<String>,
    /// When the last one that arrived was made, and when it had arrived (epoch ms).
    pub made_at: i64,
    pub sent_at: i64,
}

impl Sent {
    pub(crate) fn due(&self, device: &str, now: i64) -> bool {
        // A clock that was once ahead must not stop the backups until then.
        let today = (0..DAY_MS).contains(&(now - self.sent_at));
        self.device_id != device || self.sending.is_some() || !today
    }
}

/// How sending stands, for the settings page.
#[derive(Clone, Copy, Debug, Default)]
struct State {
    problem: Option<ErrorCode>,
    not_before: i64,
}

pub(crate) struct CloudCopies {
    session: Arc<DeviceSession>,
    state: Mutex<State>,
    /// What the cloud has, as last heard.
    known: Mutex<Option<Vec<CloudBackup>>>,
    /// One upload at a time.
    pub sending: tokio::sync::Mutex<()>,
}

impl CloudCopies {
    pub(crate) fn new(session: Arc<DeviceSession>) -> Self {
        Self {
            session,
            state: Mutex::default(),
            known: Mutex::default(),
            sending: tokio::sync::Mutex::new(()),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn problem(&self) -> Option<ErrorCode> {
        self.state().problem
    }

    pub(crate) fn may_try(&self, now: i64) -> bool {
        now >= self.state().not_before
    }

    pub(crate) fn went_well(&self) {
        *self.state() = State::default();
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(crate) fn failed(&self, code: ErrorCode, now: i64) {
        *self.state() = State {
            problem: Some(code),
            not_before: if code == ErrorCode::SyncOffline {
                now
            } else {
                now + REFUSED_WAIT_MS
            },
        };
    }

    /// Asks the cloud which backups of this till it has.
    pub(crate) async fn look(&self) -> Result<(), ErrorCode> {
        let found = tokio::time::timeout(LIST_TIMEOUT, self.session.backups())
            .await
            .map_err(|_| ErrorCode::SyncOffline)?
            .map_err(|e| code_of(&e))?;
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
        Ok(())
    }

    /// What it said the last time.
    pub(crate) fn known(&self) -> Option<Vec<CloudBackup>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Sends a backup, from the piece the cloud says is next.
    pub(crate) async fn send(&self, backup: &BackupInfo) -> Result<(), ErrorCode> {
        let from = backup.clone();
        let new = blocking(move || describe(&from)).await?;
        let mut at = self.session.start_backup(&new).await.map_err(|e| code_of(&e))?;
        while !at.complete {
            let (path, n) = (backup.path.clone(), at.have);
            let piece = blocking(move || read_piece(&path, n)).await?;
            let next = self
                .session
                .send_backup_piece(&new.backup_id, n, &piece)
                .await
                .map_err(|e| code_of(&e))?;
            if next.have <= n && !next.complete {
                tracing::error!(
                    piece = n,
                    "the cloud took a piece of a backup and does not have it"
                );
                return Err(ErrorCode::Internal);
            }
            at = next;
        }
        tracing::info!(file = %backup.id, bytes = new.size_bytes, "backup sent to the cloud");
        Ok(())
    }

    /// Brings one of this till's backups back.
    pub(crate) async fn fetch(
        &self,
        backup: &BackupInfo,
        work: &Path,
    ) -> Result<(PathBuf, Fetched), ApiError> {
        fetch(self, &backup.id, backup.size_bytes, work).await
    }
}

/// Where a cloud backup's pieces are read from: with this till's credentials, or the owner's.
#[async_trait::async_trait]
pub(crate) trait Pieces: Sync {
    async fn piece(&self, backup_id: &str, n: u64) -> Result<Vec<u8>, ApiError>;
}

#[async_trait::async_trait]
impl Pieces for CloudCopies {
    async fn piece(&self, backup_id: &str, n: u64) -> Result<Vec<u8>, ApiError> {
        self.session.backup_piece(backup_id, n).await.map_err(|e| {
            ApiError::coded(
                code_of(&e),
                format!("the backup could not be read from the cloud: {e}"),
            )
        })
    }
}

/// Why the cloud did not take or give something, for the owner to read.
fn code_of(e: &TransportError) -> ErrorCode {
    match e {
        TransportError::Offline | TransportError::Timeout => ErrorCode::SyncOffline,
        TransportError::DeviceRevoked => ErrorCode::SyncDeviceRevoked,
        TransportError::UpgradeRequired { .. } => ErrorCode::SyncUpgradeRequired,
        TransportError::Server { code: Some(c), .. } if c == ErrorCode::SyncBackupsFull.as_str() => {
            ErrorCode::SyncBackupsFull
        }
        // The cloud's own trouble, or its daily limit: later is soon enough.
        TransportError::Server { status, .. } if *status >= 500 || *status == 429 => ErrorCode::SyncOffline,
        TransportError::Server { .. } | TransportError::Decode(_) | TransportError::Unauthorized => {
            tracing::warn!(error = %e, "the cloud refused a backup");
            ErrorCode::Internal
        }
    }
}

/// A cloud backup as one of the till's own; it is known by its file's SHA-256.
pub(crate) fn info(b: &CloudBackup) -> BackupInfo {
    BackupInfo {
        id: b.backup_id.clone(),
        path: PathBuf::new(),
        size_bytes: b.size_bytes,
        meta: BackupMeta {
            kind: serde_json::from_value(serde_json::Value::String(b.about.kind.clone()))
                .unwrap_or(BackupKind::Manual),
            created_at: Timestamp::parse_rfc3339(&b.about.created_at).map_or(0, Timestamp::as_millis),
            schema_version: b.about.schema_version,
            outbox_sequence: b.about.outbox_sequence,
            sales: Some(b.about.sales),
            app_version: b.about.app_version.clone(),
            till: None,
            key: None,
        },
    }
}

fn hex(sum: Sha256) -> String {
    use std::fmt::Write as _;
    sum.finalize().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn piece_of(file: &mut std::fs::File) -> io::Result<Vec<u8>> {
    let mut piece = Vec::new();
    file.take(PIECE_BYTES).read_to_end(&mut piece)?;
    Ok(piece)
}

fn describe(b: &BackupInfo) -> io::Result<NewBackup> {
    let mut file = std::fs::File::open(&b.path)?;
    let (mut whole, mut sums, mut size) = (Sha256::new(), Vec::new(), 0);
    loop {
        let piece = piece_of(&mut file)?;
        if piece.is_empty() {
            break;
        }
        size += piece.len() as u64;
        whole.update(&piece);
        sums.push(hex(Sha256::new_with_prefix(&piece)));
    }
    Ok(NewBackup {
        backup_id: hex(whole),
        size_bytes: size,
        pieces: sums,
        about: BackupAbout {
            file_name: b.id.clone(),
            kind: b.meta.kind.as_str().to_owned(),
            created_at: Timestamp::from_millis(b.meta.created_at).to_rfc3339(),
            schema_version: b.meta.schema_version,
            outbox_sequence: b.meta.outbox_sequence,
            sales: b.meta.sales.unwrap_or(0),
            app_version: b.meta.app_version.clone(),
        },
    })
}

fn read_piece(path: &Path, n: u64) -> io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(n * PIECE_BYTES))?;
    piece_of(&mut file)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, ErrorCode> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e)))
        .map_err(|e| {
            tracing::warn!(error = %e, "a backup for the cloud could not be read or written");
            ErrorCode::StoreIo
        })
}

/// Brings a backup into a folder of our own, piece by piece. It is given only when it is the
/// file whose SHA-256 is `id`.
pub(crate) async fn fetch(
    from: &dyn Pieces,
    id: &str,
    size: u64,
    work: &Path,
) -> Result<(PathBuf, Fetched), ApiError> {
    let failed = |code: ErrorCode| ApiError::coded(code, "a backup could not be brought from the cloud");
    let work = work.to_owned();
    let (own, mut file, path) = blocking(move || {
        let own = Fetched::new(&work)?;
        let path = own.dir().join("backup.db");
        let file = std::fs::File::create(&path)?;
        Ok((own, file, path))
    })
    .await
    .map_err(failed)?;
    let mut sum = Sha256::new();
    for n in 0..pieces(size) {
        let piece = from.piece(id, n).await?;
        (file, sum) = blocking(move || {
            file.write_all(&piece)?;
            sum.update(&piece);
            Ok((file, sum))
        })
        .await
        .map_err(failed)?;
    }
    blocking(move || file.sync_all()).await.map_err(failed)?;
    if hex(sum) != id {
        return Err(ApiError::coded(
            ErrorCode::StoreCorrupt,
            "the backup from the cloud is damaged",
        ));
    }
    Ok((path, own))
}

/// The owner's side of the same, as an answer to the screen.
pub(crate) fn owner_error(e: LinkError) -> ApiError {
    ApiError::from_error(&AppError::from(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_goes_up_a_day_and_one_under_way_is_finished_first() {
        let now = 100 * DAY_MS;
        let sent = Sent {
            device_id: "a".into(),
            sending: None,
            made_at: now,
            sent_at: now - DAY_MS + 1,
        };
        assert!(!sent.due("a", now));
        assert!(sent.due("a", now + 1), "a day later");
        assert!(sent.due("a", now - 2 * DAY_MS), "the clock was put back");
        assert!(sent.due("b", now), "linked anew: that business has none yet");
        let begun = Sent {
            sending: Some("pos.daily.1.db".into()),
            ..sent
        };
        assert!(begun.due("a", now));
        assert!(Sent::default().due("a", now), "never sent");
    }

    #[test]
    fn a_file_is_described_by_what_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.db");
        let bytes: Vec<u8> = (0..PIECE_BYTES + 3).map(|n| (n % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let b = BackupInfo {
            id: "pos.daily.1700000000000.db".into(),
            path: path.clone(),
            size_bytes: bytes.len() as u64,
            meta: BackupMeta {
                kind: BackupKind::Daily,
                created_at: 1_700_000_000_000,
                schema_version: 16,
                outbox_sequence: 9,
                sales: Some(4),
                app_version: "0.1.0".into(),
                till: None,
                key: None,
            },
        };
        let new = describe(&b).unwrap();
        assert_eq!((new.size_bytes, new.pieces.len()), (PIECE_BYTES + 3, 2));
        assert_eq!(read_piece(&path, 1).unwrap(), bytes[PIECE_BYTES as usize..]);
        let there = CloudBackup {
            backup_id: new.backup_id.clone(),
            register_id: uuid::Uuid::nil(),
            register_code: "R01".into(),
            register_name: "Till".into(),
            size_bytes: new.size_bytes,
            about: new.about,
        };
        let back = info(&there);
        assert_eq!((back.id, back.meta), (new.backup_id, b.meta));
    }
}
