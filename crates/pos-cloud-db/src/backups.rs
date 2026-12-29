//! Which backups of its tills a business has in the object store.

use crate::sql::{DbError, Row, Sql};
use uuid::Uuid;

/// A backup's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub backup_id: String,
    pub register_id: Uuid,
    pub size_bytes: i64,
    /// The till's description, JSON.
    pub about: String,
    pub have: i64,
    pub complete: bool,
}

const COLUMNS: &str = "backup_id, register_id, size_bytes, about, have, completed_at IS NOT NULL";

fn stored(r: &Row) -> Result<Stored, DbError> {
    Ok(Stored {
        backup_id: r.text(0)?,
        register_id: r.uuid(1)?,
        size_bytes: r.int(2)?,
        about: r.text(3)?,
        have: r.int(4)?,
        complete: r.flag(5)?,
    })
}

/// A register's backup that is kept or being sent.
pub fn find(db: &dyn Sql, backup_id: &str) -> Result<Option<Stored>, DbError> {
    db.query(
        &format!("SELECT {COLUMNS} FROM backups WHERE backup_id = ? AND NOT removing"),
        vec![backup_id.into()],
    )?
    .first()
    .map(stored)
    .transpose()
}

pub struct New<'a> {
    pub backup_id: &'a str,
    pub register_id: Uuid,
    pub made_at: i64,
    pub size_bytes: i64,
    pub about: &'a str,
}

/// Makes room for a backup that is about to be sent. One that was let go comes back as new.
pub fn start(db: &dyn Sql, b: &New<'_>, now: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO backups (backup_id, register_id, made_at, size_bytes, about, started_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (backup_id) DO UPDATE SET register_id = ?2, about = ?5, started_at = ?6,
           have = 0, completed_at = NULL, removing = 0",
        vec![
            b.backup_id.into(),
            b.register_id.into(),
            b.made_at.into(),
            b.size_bytes.into(),
            b.about.into(),
            now.into(),
        ],
    )
    .map(drop)
}

/// Piece `n` of `pieces` has arrived. Nothing changes when it had before.
pub fn arrived(db: &dyn Sql, backup_id: &str, n: i64, pieces: i64, now: i64) -> Result<(), DbError> {
    db.query(
        "UPDATE backups SET have = ?2 + 1, completed_at = CASE WHEN ?2 + 1 = ?3 THEN ?4 END
          WHERE backup_id = ?1 AND have = ?2 AND NOT removing",
        vec![backup_id.into(), n.into(), pieces.into(), now.into()],
    )
    .map(drop)
}

/// A finished backup and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub backup: Stored,
    pub register_code: String,
    pub register_name: String,
}

/// The finished backups, newest first; of one register when `register_id` is given.
pub fn list(db: &dyn Sql, register_id: Option<Uuid>) -> Result<Vec<Listed>, DbError> {
    db.query(
        &format!(
            "SELECT {COLUMNS}, r.code, r.name FROM backups JOIN registers r USING (register_id)
              WHERE completed_at IS NOT NULL AND NOT removing AND (?1 IS NULL OR register_id = ?1)
              ORDER BY made_at DESC, backup_id"
        ),
        vec![register_id.into()],
    )?
    .iter()
    .map(|r| {
        Ok(Listed {
            backup: stored(r)?,
            register_code: r.text(6)?,
            register_name: r.text(7)?,
        })
    })
    .collect()
}

/// Lets go of a register's finished backups beyond its newest `keep`, and of uploads it left
/// unfinished before `left_before`.
pub fn let_go(db: &dyn Sql, register_id: Uuid, keep: i64, left_before: i64) -> Result<(), DbError> {
    db.query(
        "UPDATE backups SET removing = 1
          WHERE register_id = ?1 AND NOT removing AND CASE WHEN completed_at IS NULL
            THEN started_at < ?3
            ELSE backup_id NOT IN (SELECT backup_id FROM backups
                   WHERE register_id = ?1 AND completed_at IS NOT NULL AND NOT removing
                   ORDER BY made_at DESC, backup_id LIMIT ?2) END",
        vec![register_id.into(), keep.into(), left_before.into()],
    )
    .map(drop)
}

/// Those whose files are to be deleted.
pub fn to_remove(db: &dyn Sql) -> Result<Vec<Stored>, DbError> {
    db.query(
        &format!("SELECT {COLUMNS} FROM backups WHERE removing ORDER BY started_at"),
        vec![],
    )?
    .iter()
    .map(stored)
    .collect()
}

/// The files of a backup that was let go are gone.
pub fn removed(db: &dyn Sql, backup_id: &str) -> Result<(), DbError> {
    db.query(
        "DELETE FROM backups WHERE backup_id = ? AND removing",
        vec![backup_id.into()],
    )
    .map(drop)
}

/// The room all of them take, those under way at their full size.
pub fn bytes(db: &dyn Sql) -> Result<i64, DbError> {
    db.query("SELECT coalesce(sum(size_bytes), 0) FROM backups", vec![])?
        .first()
        .map_or(Ok(0), |r| r.int(0))
}
