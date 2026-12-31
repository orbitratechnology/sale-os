//! This till's part in a shop with several (ADR-041): the main till, or one that joined it. And the
//! main till's shared data inside its backups, as files in a table of their own.

use crate::crypto::DbKey;
use crate::{LocalDb, StoreError};
use sqlx::{Connection, Row};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Main,
    Joined,
}

impl Role {
    pub(crate) fn of(text: &str) -> Self {
        if text == "main" { Self::Main } else { Self::Joined }
    }
}

/// What a till knows of its shop's main till, itself perhaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainTill {
    pub role: Role,
    /// The SHA-256 of its certificate, in hexadecimal.
    pub certificate: String,
    pub address: String,
    pub port: u16,
    pub epoch: String,
}

fn sql(e: sqlx::Error) -> StoreError {
    StoreError::from_sqlx(e)
}

pub async fn get(db: &LocalDb) -> Result<Option<MainTill>, StoreError> {
    let row = sqlx::query("SELECT role, certificate, address, port, epoch FROM main_till WHERE id = 1")
        .fetch_optional(db.readers())
        .await
        .map_err(sql)?;
    row.map(|r| {
        let text = |i: usize| r.try_get::<String, _>(i).map_err(sql);
        let port: i64 = r.try_get(3).map_err(sql)?;
        Ok(MainTill {
            role: Role::of(&text(0)?),
            certificate: text(1)?,
            address: text(2)?,
            port: u16::try_from(port).unwrap_or_default(),
            epoch: text(4)?,
        })
    })
    .transpose()
}

pub async fn set(db: &LocalDb, m: &MainTill) -> Result<(), StoreError> {
    let mut c = db.writer().acquire().await.map_err(sql)?;
    put(&mut c, m).await
}

async fn put(c: &mut sqlx::SqliteConnection, m: &MainTill) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO main_till (id, role, certificate, address, port, epoch) VALUES (1, ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET role = ?1, certificate = ?2, address = ?3, port = ?4, epoch = ?5",
    )
    .bind(match m.role {
        Role::Main => "main",
        Role::Joined => "joined",
    })
    .bind(&m.certificate)
    .bind(&m.address)
    .bind(i64::from(m.port))
    .bind(&m.epoch)
    .execute(c)
    .await
    .map(drop)
    .map_err(sql)
}

/// The main till is somewhere else on the network now.
pub async fn moved(db: &LocalDb, address: &str, port: u16) -> Result<(), StoreError> {
    sqlx::query("UPDATE main_till SET address = ?1, port = ?2 WHERE id = 1")
        .bind(address)
        .bind(i64::from(port))
        .execute(db.writer())
        .await
        .map(drop)
        .map_err(sql)
}

/// Why the last talk with it failed, by its code; `None` when it did not.
pub async fn trouble(db: &LocalDb) -> Option<String> {
    let code: Result<Option<Option<String>>, _> =
        sqlx::query_scalar("SELECT last_error_code FROM sync_state WHERE id = 1")
            .fetch_optional(db.readers())
            .await;
    code.ok().flatten().flatten()
}

/// Whether the shop was set up on this till: then it can be the main till, as everything the shop has
/// is among its events. One that joined has them only since.
pub async fn made_here(db: &LocalDb) -> Result<bool, StoreError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM outbox_events e JOIN device_identity d ON d.id = 1
                         WHERE e.event_type = 'business.updated' AND e.aggregate_id = d.business_id
                           AND coalesce(e.base_version, 0) = 0)",
    )
    .fetch_one(db.readers())
    .await
    .map_err(sql)
}

/// Goes on alone: what is not sent stays here, and a till that was one of several can be one again.
pub async fn leave(db: &LocalDb) -> Result<(), StoreError> {
    let mut tx = db.writer().begin().await.map_err(sql)?;
    sqlx::query("DELETE FROM main_till")
        .execute(&mut *tx)
        .await
        .map_err(sql)?;
    sqlx::query(
        "UPDATE sync_state SET link_state = 'unlinked', link_progress = NULL, last_error_code = NULL,
           last_error_message = NULL WHERE id = 1",
    )
    .execute(&mut *tx)
    .await
    .map_err(sql)?;
    tx.commit().await.map_err(sql)
}

/// How a bootstrap is marked in which the server's word counts, whatever is here.
pub(crate) const OVER: char = '!';

/// What a till sends its main till again, and takes from it, once one of them came back from a backup.
async fn anew(c: &mut sqlx::SqliteConnection, ack: u64) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE sync_state SET last_ack_sequence = min(?1, last_ack_sequence), bootstrap_page = ?2 WHERE id = 1",
    )
    .bind(i64::try_from(ack).unwrap_or(i64::MAX))
    .bind(OVER.to_string())
    .execute(c)
    .await
    .map(drop)
    .map_err(sql)
}

/// The main till came back from a backup. It has this till's events up to `ack` only, so the rest go
/// there again; then its goods, prices and staff are taken as they are there now, older ones too, or
/// each till of the shop would go on with prices of its own.
pub async fn came_back(db: &LocalDb, epoch: &str, ack: u64) -> Result<(), StoreError> {
    let mut tx = db.writer().begin().await.map_err(sql)?;
    sqlx::query("UPDATE main_till SET epoch = ? WHERE id = 1")
        .bind(epoch)
        .execute(&mut *tx)
        .await
        .map_err(sql)?;
    anew(&mut tx, ack).await?;
    tx.commit().await.map_err(sql)
}

/// This till is of its shop again, with what it has. The main till has its events up to `ack`; when
/// those are more than there are here, they come back first.
pub async fn joined_again(db: &LocalDb, m: &MainTill, device_id: &str, ack: u64) -> Result<(), StoreError> {
    let mut tx = db.writer().begin().await.map_err(sql)?;
    put(&mut tx, m).await?;
    sqlx::query(
        "INSERT INTO sync_state (id, link_state, device_id) VALUES (1, 'linked', ?1)
         ON CONFLICT (id) DO UPDATE SET link_state = 'linked', device_id = ?1, link_progress = NULL,
           last_error_code = NULL",
    )
    .bind(device_id)
    .execute(&mut *tx)
    .await
    .map_err(sql)?;
    anew(&mut tx, ack).await?;
    sqlx::query(
        "UPDATE sync_state SET replay_after = last_ack_sequence
          WHERE id = 1 AND ?1 > (SELECT coalesce(max(local_sequence), 0) FROM outbox_events)",
    )
    .bind(i64::try_from(ack).unwrap_or(i64::MAX))
    .execute(&mut *tx)
    .await
    .map_err(sql)?;
    tx.commit().await.map_err(sql)
}

/// The size of a piece of a file in a backup.
const PIECE: usize = 4 * 1024 * 1024;

/// Puts the main till's shared files into its backup, which nobody uses yet.
pub(crate) async fn put_into(
    backup: &Path,
    key: Option<&DbKey>,
    files: &[PathBuf],
) -> Result<(), StoreError> {
    use sqlx::ConnectOptions;
    use std::io::Read;
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(backup)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Delete);
    let mut c = crate::crypto::keyed(options, backup, key)
        .connect()
        .await
        .map_err(sql)?;
    sqlx::query("CREATE TABLE shop_files (name TEXT NOT NULL, part INTEGER NOT NULL, bytes BLOB NOT NULL, UNIQUE (name, part))")
        .execute(&mut c)
        .await
        .map_err(sql)?;
    for file in files {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned());
        let mut from = std::fs::File::open(file).map_err(|e| StoreError::io("back up the shop's data", e))?;
        for part in 0_i64.. {
            let mut bytes = Vec::with_capacity(PIECE);
            from.by_ref()
                .take(PIECE as u64)
                .read_to_end(&mut bytes)
                .map_err(|e| StoreError::io("back up the shop's data", e))?;
            if bytes.is_empty() {
                break;
            }
            sqlx::query("INSERT INTO shop_files VALUES (?, ?, ?)")
                .bind(&name)
                .bind(part)
                .bind(bytes)
                .execute(&mut c)
                .await
                .map_err(sql)?;
        }
    }
    c.close().await.map_err(sql)
}

/// Whether this database came from the backup of a main till, and its shared files are still in it.
pub async fn has_files(db: &LocalDb) -> Result<bool, StoreError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'shop_files')",
    )
    .fetch_one(db.readers())
    .await
    .map_err(sql)
}

/// Writes them to `dir`, which is new.
pub async fn take_out(db: &LocalDb, dir: &Path) -> Result<(), StoreError> {
    use std::io::Write;
    let io = |e: std::io::Error| StoreError::io("bring back the shop's data", e);
    std::fs::create_dir_all(dir).map_err(io)?;
    let names: Vec<String> = sqlx::query_scalar("SELECT DISTINCT name FROM shop_files")
        .fetch_all(db.readers())
        .await
        .map_err(sql)?;
    for name in names {
        // A name, never a way out of the folder.
        if name.contains(['/', '\\']) || name.starts_with('.') {
            continue;
        }
        let mut to = std::fs::File::create(dir.join(&name)).map_err(io)?;
        for part in 0_i64.. {
            let bytes: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT bytes FROM shop_files WHERE name = ? AND part = ?")
                    .bind(&name)
                    .bind(part)
                    .fetch_optional(db.readers())
                    .await
                    .map_err(sql)?;
            let Some(bytes) = bytes else { break };
            to.write_all(&bytes).map_err(io)?;
        }
        to.sync_all().map_err(io)?;
    }
    Ok(())
}

/// They are in their own place now.
pub async fn drop_files(db: &LocalDb) -> Result<(), StoreError> {
    sqlx::query("DROP TABLE IF EXISTS shop_files")
        .execute(db.writer())
        .await
        .map_err(sql)?;
    // Megabytes that would be in every backup from now on.
    sqlx::query("VACUUM").execute(db.writer()).await.map_err(sql)?;
    Ok(())
}
