//! Local backups and restore (E19-T03, ADR-007, PRD §13 and §18).
//!
//! A backup is a consistent, compacted copy made with `VACUUM INTO` from a read-only
//! connection (sales are never blocked), next to a small JSON description: when, why, the
//! schema version, the last outbox sequence and how many sales it holds. Each kind keeps its
//! own number of copies (ADR-007: hourly 24, daily 14).
//!
//! A restore replaces the database file while it is closed. The current database is kept
//! first as a `pre-restore` backup, so a restore can itself be undone.

use crate::crypto::DbKey;
use crate::{DbOptions, MIGRATOR, StoreError};
use pos_domain::{Timestamp, UserId};
use pos_sync::pull::ReplayedEvent;
use serde::{Deserialize, Serialize};
use sqlx::{ConnectOptions, Connection};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Why a backup was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupKind {
    /// Every hour there were changes.
    Hourly,
    /// Once a day.
    Daily,
    /// When the app closes normally.
    Shutdown,
    /// Before the schema is upgraded.
    PreMigration,
    /// The owner asked for one.
    Manual,
    /// The database as it was just before a restore replaced it.
    PreRestore,
}

impl BackupKind {
    pub const ALL: [BackupKind; 6] = [
        Self::Hourly,
        Self::Daily,
        Self::Shutdown,
        Self::PreMigration,
        Self::Manual,
        Self::PreRestore,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Shutdown => "shutdown",
            Self::PreMigration => "pre_migration",
            Self::Manual => "manual",
            Self::PreRestore => "pre_restore",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// How many copies of this kind are kept (ADR-007 for hourly and daily).
    pub const fn keep(self) -> usize {
        match self {
            Self::Hourly => 24,
            Self::Daily => 14,
            Self::Shutdown | Self::PreRestore => 5,
            Self::PreMigration => 10,
            Self::Manual => 20,
        }
    }
}

/// The room that a till's backups may take in one folder. A busy till grows by about a gigabyte a year:
/// as many backups as [`BackupKind::keep`] says would fill a small disk, and a full disk stops selling.
pub const ROOM: u64 = 6 * 1024 * 1024 * 1024;

/// What goes when they take more, the first kind first, and how many of it stay whatever they take. The
/// daily ones reach back the furthest, so they go last.
const GIVES_WAY: [(BackupKind, usize); 6] = [
    (BackupKind::Hourly, 2),
    (BackupKind::Shutdown, 1),
    (BackupKind::PreMigration, 1),
    (BackupKind::Manual, 2),
    (BackupKind::PreRestore, 1),
    (BackupKind::Daily, 3),
];

/// The description written next to each backup (`<backup>.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupMeta {
    pub kind: BackupKind,
    /// Milliseconds since the epoch.
    pub created_at: i64,
    pub schema_version: i64,
    /// The last outbox sequence in the copy (0 when empty).
    pub outbox_sequence: i64,
    /// `None` when its description is gone and only its name is left to go by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sales: Option<i64>,
    pub app_version: String,
    /// Which till it is of, in letters that say nothing to anyone else: several tills can share a
    /// folder, and each clears away only its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub till: Option<String>,
    /// The number of the key that opens it ([`DbKey::number`]); none when it is not encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl BackupMeta {
    /// Whether `other` is of the same till. One from before backups said so is taken for it.
    pub fn same_till(&self, other: &BackupMeta) -> bool {
        self.till.is_none() || other.till.is_none() || self.till == other.till
    }
}

/// Which older copies go when a new one has arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// As many of each kind as [`BackupKind::keep`] says.
    ByKind,
    /// This many, of whatever kind.
    Newest(usize),
}

/// A backup on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupInfo {
    /// The file name, which is also how the UI names it (never a path).
    pub id: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub meta: BackupMeta,
}

/// What a full check of a backup found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
    /// `None` when `integrity_check` says ok.
    pub problem: Option<String>,
    pub schema_version: i64,
    /// Written by a newer app than this one: it cannot be restored here.
    pub too_new: bool,
}

impl Verification {
    pub fn restorable(&self) -> bool {
        self.problem.is_none() && !self.too_new
    }
}

/// What a restore did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreReport {
    pub restored: BackupMeta,
    /// The database as it was, kept as a backup (`None` if there was none).
    pub kept: Option<BackupInfo>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn io(context: &'static str) -> impl Fn(std::io::Error) -> StoreError {
    move |e| StoreError::io(context, e)
}

fn meta_path(backup: &Path) -> PathBuf {
    let mut p = backup.as_os_str().to_owned();
    p.push(".json");
    PathBuf::from(p)
}

/// A read-only connection to a database file that is not the live one.
async fn open_file(path: &Path, key: Option<&DbKey>) -> Result<sqlx::SqliteConnection, StoreError> {
    // An encrypted file the key does not open reads as "not a database": say what it is.
    if crate::crypto::file_kind(path) == crate::crypto::FileKind::Encrypted {
        match key {
            Some(k) if crate::crypto::key_opens(path, k).await => {}
            _ => return Err(StoreError::Locked),
        }
    }
    crate::crypto::keyed(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .read_only(true),
        path,
        key,
    )
    .connect()
    .await
    .map_err(StoreError::from_sqlx)
}

/// A private copy of a database file that someone else may have written (a backup on a USB
/// stick), removed when dropped. RUSTSEC-2026-0459 (SQLite before 3.54) can leak process
/// memory when a database is opened with a crafted sibling `-wal` file. A backup is one
/// self-contained file (`VACUUM INTO`), so only that file is copied, into a new folder of our
/// own: a `-wal` placed next to the original is never read.
///
/// The folder is made in `work`, one of the app's own: Android before 13 names a temporary folder
/// that apps may not write to.
pub struct Staged {
    dir: PathBuf,
    pub file: PathBuf,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn stage(path: &Path, work: &Path) -> Result<Staged, StoreError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(work).map_err(io("stage backup"))?;
    let dir = work.join(format!(
        "sale-os-stage-{}-{}-{}",
        std::process::id(),
        now_ms(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // `create_dir`, not `create_dir_all`: the folder must be new.
    std::fs::create_dir(&dir).map_err(io("stage backup"))?;
    let staged = Staged {
        file: dir.join("backup.db"),
        dir,
    };
    std::fs::copy(path, &staged.file).map_err(io("stage backup"))?;
    Ok(staged)
}

/// Reads what a database file holds, for its description.
async fn describe(
    path: &Path,
    kind: BackupKind,
    created_at: i64,
    key: Option<&DbKey>,
) -> Result<BackupMeta, StoreError> {
    let mut c = open_file(path, key).await?;
    // A scalar from `table`, or 0 if the file has no such table (an empty or very old one).
    async fn scalar(c: &mut sqlx::SqliteConnection, table: &str, sql: &str) -> Result<i64, StoreError> {
        let exists: i64 =
            sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?")
                .bind(table)
                .fetch_one(&mut *c)
                .await
                .map_err(StoreError::from_sqlx)?;
        if exists == 0 {
            return Ok(0);
        }
        sqlx::query_scalar(sql)
            .fetch_one(&mut *c)
            .await
            .map_err(StoreError::from_sqlx)
    }
    let schema_version = scalar(
        &mut c,
        "_sqlx_migrations",
        "SELECT coalesce(max(version), 0) FROM _sqlx_migrations WHERE success = 1",
    )
    .await?;
    let outbox_sequence = scalar(
        &mut c,
        "outbox_events",
        "SELECT coalesce(max(local_sequence), 0) FROM outbox_events",
    )
    .await?;
    let sales = scalar(&mut c, "sales", "SELECT count(*) FROM sales").await?;
    // The part of the till's id that was drawn at random.
    let till: Option<String> =
        sqlx::query_scalar("SELECT substr(register_id, 25) FROM device_identity WHERE id = 1")
            .fetch_optional(&mut c)
            .await
            .ok()
            .flatten();
    c.close().await.map_err(StoreError::from_sqlx)?;
    Ok(BackupMeta {
        kind,
        created_at,
        schema_version,
        outbox_sequence,
        sales: Some(sales),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        till,
        key: key
            .filter(|_| crate::crypto::file_kind(path) == crate::crypto::FileKind::Encrypted)
            .map(DbKey::number),
    })
}

fn write_meta(backup: &Path, meta: &BackupMeta) -> Result<(), StoreError> {
    let text = serde_json::to_string_pretty(meta).map_err(|e| StoreError::Io {
        context: "describe backup",
        message: e.to_string(),
    })?;
    crate::write_whole(&meta_path(backup), text.as_bytes()).map_err(io("write backup description"))
}

fn info(path: PathBuf, meta: BackupMeta) -> BackupInfo {
    BackupInfo {
        id: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size_bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        path,
        meta,
    }
}

/// Makes a backup of the database at `db_path` into `dir` with `VACUUM INTO`, describes it
/// and prunes that kind down to its retention.
pub(crate) async fn create(
    readers: &sqlx::SqlitePool,
    dir: &Path,
    kind: BackupKind,
    key: Option<&DbKey>,
    files: &[PathBuf],
) -> Result<BackupInfo, StoreError> {
    std::fs::create_dir_all(dir).map_err(io("create backups directory"))?;
    let created_at = now_ms();
    let path = dir.join(format!("pos.{}.{created_at}.db", kind.as_str()));
    // Written under a temporary name, so a crash part-way never leaves a file that looks
    // like a backup.
    let partial = dir.join(format!("pos.{}.{created_at}.db.partial", kind.as_str()));
    // What a power cut left of an earlier one. One backup is made at a time.
    clear_partial(dir, None);
    let written = async {
        sqlx::query("VACUUM INTO ?")
            .bind(partial.to_string_lossy().into_owned())
            .execute(readers)
            .await
            .map_err(StoreError::from_sqlx)?;
        if !files.is_empty() {
            crate::main_till::put_into(&partial, key, files).await?;
        }
        crate::sync_file(&partial).map_err(io("sync backup"))
    };
    if let Err(e) = written.await {
        // Half a backup helps nobody, and on a full disk it is in the way.
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    crate::replace_file(&partial, &path).map_err(io("name backup"))?;
    let meta = describe(&path, kind, created_at, key).await?;
    write_meta(&path, &meta)?;
    prune(dir, &meta, Keep::ByKind)?;
    tracing::info!(kind = kind.as_str(), file = %path.display(), "backup written");
    Ok(info(path, meta))
}

/// The backups in `dir`, newest first. Files without a description (older pre-migration
/// copies, or one whose description was lost) are listed from their name.
pub fn list(dir: &Path) -> Vec<BackupInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<BackupInfo> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter_map(|p| described(&p).or_else(|| named(&p)).map(|meta| info(p, meta)))
        .collect();
    out.sort_by(|a, b| b.meta.created_at.cmp(&a.meta.created_at).then(b.id.cmp(&a.id)));
    out
}

/// What is written beside a backup about it.
fn described(p: &Path) -> Option<BackupMeta> {
    if p.extension().is_none_or(|x| x != "db") {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(meta_path(p)).ok()?).ok()
}

/// What a backup's name says: `pos.daily.1700000000000.db`, or, from before there were
/// descriptions, `pos.pre-migrate-v3-v4-1700000000000.db`.
fn named(p: &Path) -> Option<BackupMeta> {
    let name = p
        .file_name()?
        .to_str()?
        .strip_prefix("pos.")?
        .strip_suffix(".db")?;
    let (kind, created_at, schema_version) = match name.strip_prefix("pre-migrate-v") {
        Some(rest) => {
            let mut parts = rest.splitn(3, '-');
            let from: i64 = parts.next()?.parse().ok()?;
            let _to = parts.next()?;
            (BackupKind::PreMigration, parts.next()?, from)
        }
        None => {
            let (kind, at) = name.split_once('.')?;
            (BackupKind::parse(kind)?, at, 0)
        }
    };
    Some(BackupMeta {
        kind,
        created_at: created_at.parse().ok()?,
        schema_version,
        outbox_sequence: 0,
        sales: None,
        app_version: String::new(),
        till: None,
        key: None,
    })
}

/// The backups in a folder that someone chose, or right inside its folders: a stick is often
/// chosen itself, and not the folder on it.
pub fn look_in(folder: &Path) -> Vec<BackupInfo> {
    /// A folder of folders is not searched for ever.
    const MOST: usize = 200;
    let mut out = list(folder);
    if out.is_empty()
        && let Ok(inside) = std::fs::read_dir(folder)
    {
        let folders = inside
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir());
        out = folders.take(MOST).flat_map(|p| list(&p)).collect();
        out.sort_by_key(|b| std::cmp::Reverse(b.meta.created_at));
    }
    out
}

/// One file that someone chose, whatever it is called now: a copy that came by email or from a
/// drive on the web has often lost its name.
pub fn look_at(file: &Path) -> BackupInfo {
    let meta = described(file)
        .or_else(|| named(file))
        .unwrap_or_else(|| BackupMeta {
            kind: BackupKind::Manual,
            created_at: std::fs::metadata(file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_millis()).ok())
                .unwrap_or(0),
            schema_version: 0,
            outbox_sequence: 0,
            sales: None,
            app_version: String::new(),
            till: None,
            key: None,
        });
    info(file.to_owned(), meta)
}

/// The till in a database file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TillIn {
    pub business_id: String,
    pub business: String,
    pub register: String,
    pub code: String,
    pub sales: i64,
    pub last_receipt: Option<String>,
    /// Milliseconds since the epoch.
    pub last_sale_at: Option<i64>,
    /// `unlinked`, `linking`, `linked` or `revoked`.
    pub link_state: String,
    pub outbox_sequence: i64,
    /// What it was in a shop with several tills and no cloud.
    pub part: Option<crate::main_till::Role>,
}

/// Which till a database file is of; `None` when no shop was ever set up in it. The file is read
/// as a private copy (see [`Staged`]).
pub async fn till_in(path: &Path, key: Option<&DbKey>, work: &Path) -> Result<Option<TillIn>, StoreError> {
    let staged = stage(path, work)?;
    let mut c = open_file(&staged.file, key).await?;
    let found = async {
        let who: Option<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT b.business_id, b.name, r.name, r.code, r.register_id
               FROM device_identity d JOIN registers r USING (register_id)
               JOIN businesses b ON b.business_id = r.business_id WHERE d.id = 1",
        )
        .fetch_optional(&mut c)
        .await?;
        let Some((business_id, business, register, code, id)) = who else {
            return Ok(None);
        };
        let last: Option<(String, i64)> = sqlx::query_as(
            "SELECT receipt_number, occurred_at FROM sales WHERE register_id = ?
              ORDER BY receipt_seq DESC LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&mut c)
        .await?;
        let (sales, link_state, outbox_sequence) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM sales),
                    coalesce((SELECT link_state FROM sync_state WHERE id = 1), 'unlinked'),
                    (SELECT coalesce(max(local_sequence), 0) FROM outbox_events)",
        )
        .fetch_one(&mut c)
        .await?;
        // Not in a backup from before there were main tills.
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'main_till')",
        )
        .fetch_one(&mut c)
        .await?;
        let role: Option<String> = if known {
            sqlx::query_scalar("SELECT role FROM main_till WHERE id = 1")
                .fetch_optional(&mut c)
                .await?
        } else {
            None
        };
        let (last_receipt, last_sale_at) = last.unzip();
        Ok(Some(TillIn {
            business_id,
            business,
            register,
            code,
            sales,
            last_receipt,
            last_sale_at,
            link_state,
            outbox_sequence,
            part: role.as_deref().map(crate::main_till::Role::of),
        }))
    }
    .await
    .map_err(StoreError::from_sqlx);
    let _ = c.close().await;
    found
}

/// What a till did after a point, as far as its damaged database still tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Later {
    /// In order and without a gap.
    pub events: Vec<ReplayedEvent>,
    /// Who did what, by the event and by the entry of the audit log.
    pub by: HashMap<String, UserId>,
    /// Nothing after them is missing.
    pub whole: bool,
}

/// A copy of a database with its journal, to be read however damaged it is: the files are our own.
async fn open_damaged(
    path: &Path,
    key: Option<&DbKey>,
    work: &Path,
) -> Result<(Staged, sqlx::SqliteConnection), StoreError> {
    let staged = stage(path, work)?;
    let beside = |p: &Path| {
        let mut wal = p.as_os_str().to_owned();
        wal.push("-wal");
        PathBuf::from(wal)
    };
    if beside(path).exists() {
        std::fs::copy(beside(path), beside(&staged.file)).map_err(io("stage journal"))?;
    }
    let c = crate::crypto::keyed(
        sqlx::sqlite::SqliteConnectOptions::new().filename(&staged.file),
        &staged.file,
        key,
    )
    .connect()
    .await
    .map_err(StoreError::from_sqlx)?;
    Ok((staged, c))
}

/// Reads what the till did after event `after` from its database, which may be damaged: up to the
/// first event that cannot be read. An event is written in the transaction of what it tells of,
/// so with it a sale can be made again as it was.
pub async fn later_than(
    path: &Path,
    key: Option<&DbKey>,
    after: i64,
    work: &Path,
) -> Result<Later, StoreError> {
    let (_staged, mut c) = match open_damaged(path, key, work).await {
        Err(StoreError::Corrupt(why)) => {
            tracing::warn!(why, "nothing can be read of a damaged database");
            return Ok(Later::default());
        }
        opened => opened?,
    };
    let mut rows = std::collections::BTreeMap::new();
    // One that broke before this version opened it has no packed events yet.
    let packed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pragma_table_info('outbox_events') WHERE name = 'packed'")
            .fetch_one(&mut c)
            .await
            .unwrap_or(1);
    let packed = if packed == 0 { "NULL" } else { "packed" };
    // By the index first; where that is damaged, by reading the table through.
    for from in [
        "outbox_events WHERE local_sequence > ? ORDER BY local_sequence",
        "outbox_events NOT INDEXED WHERE local_sequence > ?",
    ] {
        use futures_util::TryStreamExt;
        let sql = format!(
            "SELECT local_sequence, event_id, event_type, schema_version, occurred_at, aggregate_type,
                    aggregate_id, base_version, payload_json, status, {packed} FROM {from}"
        );
        let mut found = sqlx::query(&sql).bind(after).fetch(&mut c);
        let read = loop {
            match found.try_next().await {
                Ok(Some(r)) => {
                    if let Some(e) = event_in(&r) {
                        rows.insert(e.local_sequence, e);
                    }
                }
                Ok(None) => break true,
                Err(e) => {
                    tracing::warn!(error = %e, "the events of a damaged database are read in part");
                    break false;
                }
            }
        };
        if read {
            break;
        }
    }
    let last: Result<i64, _> =
        sqlx::query_scalar("SELECT value FROM register_counters WHERE name = 'outbox_seq'")
            .fetch_one(&mut c)
            .await;
    // An event does not say who made it; the audit log beside it does.
    let mut by = HashMap::new();
    let since = rows
        .first_key_value()
        .and_then(|(_, e)| Timestamp::parse_rfc3339(&e.occurred_at))
        .map_or(i64::MAX, Timestamp::as_millis);
    let who: Result<Vec<(String, Option<String>, String)>, _> = sqlx::query_as(
        "SELECT audit_id, outbox_event_id, actor_user_id FROM audit_events
          WHERE occurred_at >= ? AND actor_user_id IS NOT NULL",
    )
    .bind(since)
    .fetch_all(&mut c)
    .await;
    for (audit_id, event_id, user) in who.unwrap_or_default() {
        if let Ok(user) = user.parse::<UserId>() {
            by.extend(event_id.map(|e| (e, user)));
            by.insert(audit_id, user);
        }
    }
    let _ = c.close().await;
    let mut next = u64::try_from(after).unwrap_or(0);
    let events: Vec<ReplayedEvent> = rows
        .into_values()
        .take_while(|e| {
            next += 1;
            e.local_sequence == next
        })
        .collect();
    let reached = events
        .last()
        .map_or(after, |e| i64::try_from(e.local_sequence).unwrap_or(i64::MAX));
    Ok(Later {
        whole: last.is_ok_and(|last| last <= reached),
        events,
        by,
    })
}

/// Brings over what no event tells of, from a damaged database into the one that took its place:
/// the orders that were open, the photos taken since, that the till was live, and what the audit
/// log says of such things. Each as a whole or not at all; the answer says which could not be read.
pub async fn carry_local(
    db: &crate::LocalDb,
    damaged: &Path,
    since: i64,
    work: &Path,
) -> Result<Vec<&'static str>, StoreError> {
    let staged = match open_damaged(damaged, db.key(), work).await {
        Ok((staged, c)) => {
            let _ = c.close().await;
            staged
        }
        Err(StoreError::Corrupt(_)) => return Ok(vec!["everything"]),
        Err(e) => return Err(e),
    };
    let mut c = db.writer().acquire().await.map_err(StoreError::from_sqlx)?;
    let key = match db.key() {
        Some(k) if crate::crypto::file_kind(&staged.file) == crate::crypto::FileKind::Encrypted => k.pragma(),
        _ => "''".to_owned(),
    };
    sqlx::query(&format!("ATTACH DATABASE ? AS old KEY {key}"))
        .bind(staged.file.to_string_lossy().into_owned())
        .execute(&mut *c)
        .await
        .map_err(StoreError::from_sqlx)?;
    let same: Result<bool, _> = sqlx::query_scalar(
        "SELECT (SELECT max(version) FROM main._sqlx_migrations) = (SELECT max(version) FROM old._sqlx_migrations)",
    )
    .fetch_one(&mut *c)
    .await;
    let mut lost = Vec::new();
    for (what, steps) in [
        (
            "orders",
            "DELETE FROM main.carts WHERE status IN ('open', 'parked')
               AND NOT EXISTS (SELECT 1 FROM main.sales s WHERE s.cart_id = carts.cart_id);
             INSERT INTO main.carts SELECT * FROM old.carts o WHERE status IN ('open', 'parked')
               AND NOT EXISTS (SELECT 1 FROM main.carts m WHERE m.cart_id = o.cart_id);
             INSERT INTO main.cart_lines SELECT l.* FROM old.cart_lines l JOIN old.carts o USING (cart_id)
               WHERE o.status IN ('open', 'parked')
                 AND NOT EXISTS (SELECT 1 FROM main.cart_lines m WHERE m.cart_line_id = l.cart_line_id);",
        ),
        (
            "photos",
            "INSERT OR REPLACE INTO main.product_photos SELECT * FROM old.product_photos
               WHERE taken_at >= $since AND product_id IN (SELECT product_id FROM main.products);
             INSERT OR IGNORE INTO main.display_pictures SELECT * FROM old.display_pictures
               WHERE added_at >= $since;
             INSERT OR REPLACE INTO main.shop_logo SELECT * FROM old.shop_logo WHERE set_at >= $since;",
        ),
        (
            "mode",
            "UPDATE main.device_identity SET mode = 'live'
               WHERE mode = 'sandbox' AND (SELECT mode FROM old.device_identity WHERE id = 1) = 'live';",
        ),
        (
            "log",
            "INSERT INTO main.audit_events SELECT * FROM old.audit_events o WHERE occurred_at >= $since
               AND NOT EXISTS (SELECT 1 FROM main.audit_events m WHERE m.audit_id = o.audit_id)
               AND NOT EXISTS (SELECT 1 FROM main.audit_events m WHERE m.entity_type = o.entity_type
                                 AND m.entity_id = o.entity_id AND m.action = o.action);",
        ),
    ] {
        let done = match &same {
            Ok(true) => {
                let sql = format!(
                    "BEGIN IMMEDIATE; {}; COMMIT",
                    steps.replace("$since", &since.to_string())
                );
                sqlx::query(&sql).execute(&mut *c).await.map(drop)
            }
            Ok(false) => Err(sqlx::Error::RowNotFound),
            Err(_) => Err(sqlx::Error::RowNotFound),
        };
        if let Err(e) = done {
            tracing::warn!(error = %e, what, "not brought over from the damaged database");
            let _ = sqlx::query("ROLLBACK").execute(&mut *c).await;
            lost.push(what);
        }
    }
    let _ = sqlx::query("DETACH DATABASE old").execute(&mut *c).await;
    Ok(lost)
}

fn event_in(r: &sqlx::sqlite::SqliteRow) -> Option<ReplayedEvent> {
    use sqlx::Row;
    let number = |i: usize| r.try_get::<i64, _>(i).ok();
    Some(ReplayedEvent {
        local_sequence: u64::try_from(number(0)?).ok()?,
        event_id: r.try_get::<String, _>(1).ok()?.parse().ok()?,
        event_type: r.try_get(2).ok()?,
        schema_version: u32::try_from(number(3)?).ok()?,
        occurred_at: Timestamp::from_millis(number(4)?).to_rfc3339(),
        aggregate_type: r.try_get(5).ok()?,
        aggregate_id: r.try_get(6).ok()?,
        base_version: r
            .try_get::<Option<i64>, _>(7)
            .ok()?
            .and_then(|v| u64::try_from(v).ok()),
        payload: serde_json::from_str(&crate::packed::text(r.try_get(8).ok()?, r.try_get(10).ok()?).ok()?)
            .ok()?,
        status: r.try_get(9).ok()?,
    })
}

/// Clears away the older backups of the till that `newest` is of.
fn prune(dir: &Path, newest: &BackupMeta, keep: Keep) -> Result<(), StoreError> {
    let (of_kind, n) = match keep {
        Keep::ByKind => (Some(newest.kind), newest.kind.keep()),
        Keep::Newest(n) => (None, n),
    };
    for old in list(dir)
        .into_iter()
        .filter(|b| b.meta.same_till(newest) && of_kind.is_none_or(|k| b.meta.kind == k))
        .skip(n)
    {
        gone(&old)?;
    }
    if keep == Keep::ByKind {
        fit(dir, newest, ROOM)?;
    }
    Ok(())
}

fn gone(old: &BackupInfo) -> Result<(), StoreError> {
    std::fs::remove_file(&old.path).map_err(io("remove old backup"))?;
    let _ = std::fs::remove_file(meta_path(&old.path));
    Ok(())
}

/// Clears away older backups of this till until they take no more than `room`, in the order of
/// [`GIVES_WAY`].
fn fit(dir: &Path, newest: &BackupMeta, room: u64) -> Result<(), StoreError> {
    let mut there = list(dir);
    there.retain(|b| b.meta.same_till(newest));
    let mut takes: u64 = there.iter().map(|b| b.size_bytes).sum();
    for (kind, stay) in GIVES_WAY {
        while takes > room {
            let of_kind: Vec<usize> = (0..there.len()).filter(|i| there[*i].meta.kind == kind).collect();
            if of_kind.len() <= stay {
                break;
            }
            // The list is newest first.
            let old = there.remove(of_kind[of_kind.len() - 1]);
            gone(&old)?;
            takes -= old.size_bytes;
        }
    }
    Ok(())
}

/// Makes room on a disk that is full: only what always stays is left.
pub fn make_room(dir: &Path) -> Result<(), StoreError> {
    match list(dir).first() {
        Some(newest) => fit(dir, &newest.meta, 0),
        None => Ok(()),
    }
}

/// Removes copies that were cut off: all, or those that nobody wrote to for as long as `idle`.
fn clear_partial(dir: &Path, idle: Option<std::time::Duration>) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let old = idle.is_none_or(|idle| {
            let written = file.metadata().and_then(|m| m.modified()).ok();
            written
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > idle)
        });
        if old && name.starts_with("pos.") && name.ends_with(".db.partial") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Copies a backup (and its description) into another folder, such as one on a USB drive, and
/// clears away the older ones there. The folder is not made: where a stick is out, a new folder
/// would be on this computer's own disk.
pub fn copy_to(backup: &BackupInfo, folder: &Path, keep: Keep) -> Result<BackupInfo, StoreError> {
    let target = folder.join(&backup.id);
    let partial = folder.join(format!("{}.partial", backup.id));
    // Another till may be writing to the same folder just now.
    clear_partial(folder, Some(std::time::Duration::from_secs(24 * 60 * 60)));
    let copied = std::fs::copy(&backup.path, &partial)
        .map_err(io("copy backup"))
        .and_then(|_| crate::sync_file(&partial).map_err(io("sync backup copy")));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    crate::replace_file(&partial, &target).map_err(io("name backup copy"))?;
    write_meta(&target, &backup.meta)?;
    prune(folder, &backup.meta, keep)?;
    Ok(info(target, backup.meta.clone()))
}

/// A full `integrity_check` of a backup file, and whether this app can open it. The file is
/// checked as a private copy in `work` (see [`Staged`]).
/// An encrypted backup that `key` does not open is refused with [`StoreError::Locked`].
pub async fn verify(path: &Path, key: Option<&DbKey>, work: &Path) -> Result<Verification, StoreError> {
    let staged = stage(path, work)?;
    check(&staged.file, key).await
}

/// [`verify`] for a file of our own (no stranger's `-wal` can be beside it).
async fn check(path: &Path, key: Option<&DbKey>) -> Result<Verification, StoreError> {
    let head = MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0);
    let mut c = open_file(path, key).await?;
    let check: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut c)
        .await
        .map_err(StoreError::from_sqlx)?;
    c.close().await.map_err(StoreError::from_sqlx)?;
    let meta = describe(path, BackupKind::Manual, 0, key).await?;
    Ok(Verification {
        problem: (check != ["ok"]).then(|| check.join("; ")),
        schema_version: meta.schema_version,
        too_new: meta.schema_version > head,
    })
}

/// How a database file is linked to the cloud: `(link_state, device_id)` from its
/// `sync_state` (`("unlinked", None)` if it has none).
pub async fn link_of(
    path: &Path,
    key: Option<&DbKey>,
    work: &Path,
) -> Result<(String, Option<String>), StoreError> {
    let staged = stage(path, work)?;
    let mut c = open_file(&staged.file, key).await?;
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT link_state, device_id FROM sync_state WHERE id = 1")
            .fetch_optional(&mut c)
            .await
            .map_err(StoreError::from_sqlx)?;
    c.close().await.map_err(StoreError::from_sqlx)?;
    Ok(row.unwrap_or_else(|| ("unlinked".into(), None)))
}

/// The device id the open database is linked with, if any.
pub async fn device_of(db: &crate::LocalDb) -> Result<Option<String>, StoreError> {
    link(db).await.map(|(_, device)| device)
}

/// How the open database is linked to the cloud: `(link_state, device_id)`.
pub async fn link(db: &crate::LocalDb) -> Result<(String, Option<String>), StoreError> {
    let row = sqlx::query_as("SELECT link_state, device_id FROM sync_state WHERE id = 1")
        .fetch_optional(db.readers())
        .await
        .map_err(StoreError::from_sqlx)?;
    Ok(row.unwrap_or_else(|| ("unlinked".into(), None)))
}

/// Makes a till's database, brought back from its backup, that of the device now taking its
/// place in the cloud. The till's events after the backup are to come back first, as after
/// [`begin_replay`].
pub async fn move_to_device(
    db: &crate::LocalDb,
    installation_id: &str,
    device_id: &str,
) -> Result<(), StoreError> {
    let mut tx = db
        .writer()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(StoreError::from_sqlx)?;
    sqlx::query("UPDATE device_identity SET installation_id = ? WHERE id = 1")
        .bind(installation_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
    sqlx::query(
        "INSERT INTO sync_state (id, link_state, device_id, replay_after) VALUES (1, 'linked', ?1, 0)
         ON CONFLICT (id) DO UPDATE SET link_state = 'linked', device_id = ?1, link_progress = NULL,
           last_error_code = NULL, replay_after = last_ack_sequence",
    )
    .bind(device_id)
    .execute(&mut *tx)
    .await
    .map_err(StoreError::from_sqlx)?;
    tx.commit().await.map_err(StoreError::from_sqlx)
}

/// Makes a till's database that of the device it is now on. If it was linked to a cloud, that is
/// over until the owner links it again: the device it was on has the credentials.
pub async fn on_a_new_device(db: &crate::LocalDb, installation_id: &str) -> Result<(), StoreError> {
    let mut tx = db.writer().begin().await.map_err(StoreError::from_sqlx)?;
    sqlx::query("UPDATE device_identity SET installation_id = ? WHERE id = 1")
        .bind(installation_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
    sqlx::query("UPDATE sync_state SET link_state = 'revoked' WHERE id = 1 AND link_state <> 'unlinked'")
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
    tx.commit().await.map_err(StoreError::from_sqlx)
}

/// Whether a database file was never set up. `false` when it cannot be read.
async fn has_no_shop(path: &Path, key: Option<&DbKey>) -> bool {
    let Ok(mut c) = open_file(path, key).await else {
        return false;
    };
    let shops: Result<i64, _> = sqlx::query_scalar("SELECT count(*) FROM businesses")
        .fetch_one(&mut c)
        .await;
    let _ = c.close().await;
    matches!(shops, Ok(0))
}

/// A copy in `work` of a backup that `old` opens, encrypted with `new` instead. The backup stays as
/// it is.
pub async fn with_another_key(
    path: &Path,
    old: &DbKey,
    new: &DbKey,
    work: &Path,
) -> Result<Staged, StoreError> {
    let staged = stage(path, work)?;
    if !crate::crypto::key_opens(&staged.file, old).await {
        return Err(StoreError::Locked);
    }
    crate::crypto::change_key(&staged.file, old, new).await?;
    Ok(staged)
}

/// Encrypts the backups in `dir` that `old` opens with `new` instead, one after the other. The
/// answer is how many still need the old one. One that neither opens is left as it is.
pub async fn change_key(dir: &Path, old: &DbKey, new: &DbKey) -> usize {
    let mut left = 0;
    for b in list(dir) {
        crate::crypto::clear_half_done(&b.path);
        if crate::crypto::file_kind(&b.path) != crate::crypto::FileKind::Encrypted {
            continue;
        }
        if !crate::crypto::key_opens(&b.path, new).await {
            if !crate::crypto::key_opens(&b.path, old).await {
                continue;
            }
            if let Err(e) = crate::crypto::change_key(&b.path, old, new).await {
                tracing::warn!(error = %e, file = %b.path.display(), "a backup keeps its old key");
                left += 1;
                continue;
            }
        }
        let number = Some(new.number());
        if b.meta.key != number {
            let meta = BackupMeta {
                key: number,
                ..b.meta.clone()
            };
            if let Err(e) = write_meta(&b.path, &meta) {
                tracing::warn!(error = %e, "a backup's description was not brought up to date");
            }
        }
    }
    left
}

/// Whether the newest backup in `dir` opens with what this till has, a key or none, and is of a
/// till that was set up: a database that does not open is then damaged, and not locked.
pub(crate) async fn newest_of_a_till(dir: &Path, key: Option<&DbKey>) -> bool {
    let Some(newest) = list(dir)
        .into_iter()
        .find(|b| b.meta.kind != BackupKind::PreRestore)
    else {
        return false;
    };
    let opens = match key {
        Some(key) => crate::crypto::key_opens(&newest.path, key).await,
        None => crate::crypto::file_kind(&newest.path) == crate::crypto::FileKind::Plain,
    };
    opens && !has_no_shop(&newest.path, key).await
}

/// Puts a till's database in place on a device where no shop was set up. **The database there
/// must be closed.** It holds nothing and `old_key` is given up with it, so it is not kept, and
/// neither are the backups made of it.
pub async fn install(
    opts: &DbOptions,
    old_key: Option<&DbKey>,
    database: &Path,
) -> Result<RestoreReport, StoreError> {
    if opts.path.exists() && !has_no_shop(&opts.path, old_key).await {
        return Err(StoreError::io(
            "install a till's database",
            std::io::Error::other("a shop is already set up here"),
        ));
    }
    for b in list(&opts.backups_dir) {
        if has_no_shop(&b.path, old_key).await {
            crate::remove_file_patient(&b.path).map_err(io("remove an empty backup"))?;
            let _ = std::fs::remove_file(meta_path(&b.path));
        }
    }
    for suffix in ["-wal", "-shm", ""] {
        let mut p = opts.path.as_os_str().to_owned();
        p.push(suffix);
        crate::remove_file_patient(&PathBuf::from(p)).map_err(io("remove the empty database"))?;
    }
    restore(opts, database).await
}

/// After restoring a linked register: its events after what the backup knew the cloud had are
/// to come back from the cloud before anything new is synced, and the cloud's master data
/// after them (E19-T03).
pub async fn begin_replay(db: &crate::LocalDb) -> Result<u64, StoreError> {
    let after: i64 = sqlx::query_scalar(
        "UPDATE sync_state SET replay_after = last_ack_sequence WHERE id = 1 RETURNING last_ack_sequence",
    )
    .fetch_one(db.writer())
    .await
    .map_err(StoreError::from_sqlx)?;
    Ok(u64::try_from(after).unwrap_or(0))
}

/// Replaces the database at `opts.path` with `backup`. **The database must be closed.**
///
/// The backup is checked first. The current database is kept as a `pre-restore` backup
/// (a consistent copy if it opens; otherwise its files as they are). The new file is put in
/// place under a temporary name and renamed, so a crash leaves either database whole. An
/// older backup is upgraded the next time the database is opened.
pub async fn restore(opts: &DbOptions, backup: &Path) -> Result<RestoreReport, StoreError> {
    let dir = opts
        .path
        .parent()
        .ok_or_else(|| StoreError::io("restore", std::io::Error::other("database path has no folder")))?;
    // Copied in first, then checked and described as our own file: what is checked is what is
    // restored, and nothing beside the original (a stranger's `-wal`) is ever opened.
    let incoming = dir.join("pos.db.restoring");
    let siblings = |p: &Path| {
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut s = p.as_os_str().to_owned();
            s.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(s));
        }
    };
    siblings(&incoming);
    std::fs::copy(backup, &incoming).map_err(io("copy backup into place"))?;
    let checked = async {
        let v = check(&incoming, opts.key.as_ref()).await?;
        if let Some(problem) = v.problem {
            return Err(StoreError::Corrupt(format!(
                "the backup failed its integrity check: {problem}"
            )));
        }
        if v.too_new {
            return Err(StoreError::SchemaTooNew {
                db_version: v.schema_version,
                app_version: MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0),
            });
        }
        describe(&incoming, BackupKind::Manual, now_ms(), opts.key.as_ref()).await
    }
    .await;
    let restored = match checked {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_file(&incoming);
            siblings(&incoming);
            return Err(e);
        }
    };
    siblings(&incoming);
    let kept = if opts.path.exists() {
        Some(keep_current(opts).await?)
    } else {
        None
    };
    crate::sync_file(&incoming).map_err(io("sync restored database"))?;
    for suffix in ["-wal", "-shm"] {
        let mut p = opts.path.as_os_str().to_owned();
        p.push(suffix);
        let p = PathBuf::from(p);
        crate::remove_file_patient(&p).map_err(io("remove old journal"))?;
    }
    crate::replace_file_patient(&incoming, &opts.path).map_err(io("put restored database in place"))?;
    tracing::warn!(
        backup = %backup.display(),
        outbox_sequence = restored.outbox_sequence,
        "database restored from a backup"
    );
    Ok(RestoreReport { restored, kept })
}

/// Keeps the current database as a `pre-restore` backup before it is replaced.
async fn keep_current(opts: &DbOptions) -> Result<BackupInfo, StoreError> {
    std::fs::create_dir_all(&opts.backups_dir).map_err(io("create backups directory"))?;
    let created_at = now_ms();
    let target = opts
        .backups_dir
        .join(format!("pos.{}.{created_at}.db", BackupKind::PreRestore.as_str()));
    // A consistent copy (WAL included) if the database opens; its files as they are if not
    // (it may be the damaged one being replaced).
    let copied = async {
        let mut c = crate::crypto::keyed(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&opts.path),
            &opts.path,
            opts.key.as_ref(),
        )
        .connect()
        .await?;
        sqlx::query("VACUUM INTO ?")
            .bind(target.to_string_lossy().into_owned())
            .execute(&mut c)
            .await?;
        c.close().await
    }
    .await;
    if let Err(e) = copied {
        tracing::warn!(error = %e, "current database does not open; keeping its files as they are");
        let _ = std::fs::remove_file(&target);
        std::fs::copy(&opts.path, &target).map_err(io("keep current database"))?;
        for suffix in ["-wal", "-shm"] {
            let mut from = opts.path.as_os_str().to_owned();
            from.push(suffix);
            let mut to = target.as_os_str().to_owned();
            to.push(suffix);
            if Path::new(&from).exists() {
                std::fs::copy(&from, &to).map_err(io("keep current journal"))?;
            }
        }
    }
    let meta = describe(&target, BackupKind::PreRestore, created_at, opts.key.as_ref())
        .await
        .unwrap_or(BackupMeta {
            kind: BackupKind::PreRestore,
            created_at,
            schema_version: 0,
            outbox_sequence: 0,
            sales: None,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            till: None,
            key: None,
        });
    write_meta(&target, &meta)?;
    prune(&opts.backups_dir, &meta, Keep::ByKind)?;
    Ok(info(target, meta))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backup by its name and its size; nothing is in it.
    fn fake(dir: &Path, kind: BackupKind, at: i64, size: u64) {
        let path = dir.join(format!("pos.{}.{at}.db", kind.as_str()));
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        let meta = BackupMeta {
            kind,
            created_at: at,
            schema_version: 1,
            outbox_sequence: 0,
            sales: None,
            app_version: String::new(),
            till: Some("one".into()),
            key: None,
        };
        write_meta(&path, &meta).unwrap();
    }

    fn kept(dir: &Path) -> Vec<(BackupKind, i64)> {
        list(dir)
            .iter()
            .map(|b| (b.meta.kind, b.meta.created_at))
            .collect()
    }

    #[test]
    fn large_backups_give_way_and_the_daily_ones_last() {
        use BackupKind::{Daily, Hourly, Manual};
        let dir = tempfile::TempDir::new().unwrap();
        for day in 0..5 {
            fake(dir.path(), Daily, day * 100, 10);
        }
        for hour in 0..6 {
            fake(dir.path(), Hourly, 410 + hour, 10);
        }
        fake(dir.path(), Manual, 250, 10);
        let newest = list(dir.path())[0].meta.clone();
        fit(dir.path(), &newest, 1_000).unwrap();
        assert_eq!(kept(dir.path()).len(), 12, "there is room");
        fit(dir.path(), &newest, 85).unwrap();
        let now = kept(dir.path());
        assert_eq!(now.len(), 8);
        assert_eq!(now[..2], [(Hourly, 415), (Hourly, 414)]);
        assert!(now.contains(&(Daily, 0)) && now.contains(&(Manual, 250)));
        // However large they are, some always stay.
        make_room(dir.path()).unwrap();
        let least = [
            (Hourly, 415),
            (Hourly, 414),
            (Daily, 400),
            (Daily, 300),
            (Manual, 250),
            (Daily, 200),
        ];
        assert_eq!(kept(dir.path()), least);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            12,
            "each with its description"
        );
    }

    #[test]
    fn what_was_cut_off_is_cleared_away() {
        let dir = tempfile::TempDir::new().unwrap();
        for name in [
            "pos.daily.1.db.partial",
            "pos.daily.1.db",
            "someone else's.partial",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        clear_partial(dir.path(), Some(std::time::Duration::from_secs(60)));
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            3,
            "it may be under way"
        );
        clear_partial(dir.path(), None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_staged_copy_is_private_and_removed() {
        let dir = tempfile::TempDir::new().unwrap();
        let original = dir.path().join("b.db");
        std::fs::write(&original, b"abc").unwrap();
        let mut wal = original.as_os_str().to_owned();
        wal.push("-wal");
        std::fs::write(&wal, b"stranger").unwrap();
        let staged = stage(&original, &dir.path().join("work")).unwrap();
        let folder = staged.dir.clone();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"abc");
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["backup.db"], "only the database file is copied");
        drop(staged);
        assert!(!folder.exists());
    }
}
