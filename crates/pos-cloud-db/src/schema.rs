//! The tables, and moving a database to their latest version. A business's database is created
//! by [`create_business`] alone: opening one that does not exist writes nothing.

use crate::sql::{DbError, Sql, transaction};

/// The migrations of a business's database, in order. Append-only once merged to main.
pub const BUSINESS: &[&str] = &[
    include_str!("../business/0001_business.sql"),
    include_str!("../business/0002_backups.sql"),
];
/// Those of the sign-in limits.
pub const LIMITS: &[&str] = &[include_str!("../limits/0001_limits.sql")];
/// Those of the directory, which `wrangler d1 migrations apply` runs on Cloudflare.
pub const DIRECTORY: &[&str] = &[
    include_str!("../directory/0001_directory.sql"),
    include_str!("../directory/0002_stored.sql"),
];

/// The version of the tables, 0 for an empty database.
fn version(db: &dyn Sql) -> Result<usize, DbError> {
    let made = db.query(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'migrations'",
        vec![],
    )?;
    if made.is_empty() {
        return Ok(0);
    }
    let rows = db.query("SELECT count(*) FROM migrations", vec![])?;
    let n = rows.first().map_or(Ok(0), |r| r.int(0))?;
    usize::try_from(n).map_err(|_| DbError::Range(n))
}

/// Brings `db` to the last of `all`, each step in one transaction.
fn migrate(db: &dyn Sql, all: &[&str], now: i64) -> Result<(), DbError> {
    let have = version(db)?;
    if have > all.len() {
        return Err(DbError::Failed(
            "the database is from a newer version of the cloud".into(),
        ));
    }
    for (i, step) in all.iter().enumerate().skip(have) {
        transaction(db, || {
            if i == 0 {
                db.script("CREATE TABLE migrations (n INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)")?;
            }
            db.script(step)?;
            let n = i64::try_from(i + 1).unwrap_or(i64::MAX);
            db.query("INSERT INTO migrations VALUES (?, ?)", vec![n.into(), now.into()])
        })?;
    }
    Ok(())
}

/// Whether this business's database exists; if it does, it is brought up to date.
pub fn open_business(db: &dyn Sql, now: i64) -> Result<bool, DbError> {
    if version(db)? == 0 {
        return Ok(false);
    }
    migrate(db, BUSINESS, now).map(|()| true)
}

/// Creates a business's tables (nothing to do when they exist).
pub fn create_business(db: &dyn Sql, now: i64) -> Result<(), DbError> {
    migrate(db, BUSINESS, now)
}

pub fn create_limits(db: &dyn Sql, now: i64) -> Result<(), DbError> {
    migrate(db, LIMITS, now)
}
