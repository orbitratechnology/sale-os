//! Ordinary SQLite in place of Cloudflare's, for tests and the development server.

use crate::schema;
use crate::sql::{DbError, Row, Shared, Sql, Value, check, transaction};
use rusqlite::types::{ToSqlOutput, ValueRef};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One SQLite database, in memory or in a file.
pub struct LocalSql(Mutex<rusqlite::Connection>);

fn failed(e: rusqlite::Error) -> DbError {
    DbError::from_message(e.to_string())
}

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self {
            Value::Null => ValueRef::Null,
            Value::Int(n) => ValueRef::Integer(*n),
            Value::Text(s) => ValueRef::Text(s.as_bytes()),
            Value::Blob(b) => ValueRef::Blob(b),
        }))
    }
}

fn read(v: ValueRef<'_>) -> Result<Value, DbError> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => Value::Int(n),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
        ValueRef::Real(r) => return Err(DbError::Failed(format!("{r} is not a whole number"))),
    })
}

impl LocalSql {
    pub fn in_memory() -> Result<Self, DbError> {
        Self::set_up(rusqlite::Connection::open_in_memory().map_err(failed)?)
    }

    pub fn at(path: &Path) -> Result<Self, DbError> {
        Self::set_up(rusqlite::Connection::open(path).map_err(failed)?)
    }

    /// A file of the shop's main till: encrypted with the till's key (as SQLCipher takes it), and safe
    /// against a power cut while others read.
    pub fn keyed(path: &Path, key: Option<&str>) -> Result<Self, DbError> {
        let c = rusqlite::Connection::open(path).map_err(failed)?;
        if let Some(key) = key {
            c.execute_batch(&format!("PRAGMA key = {key};")).map_err(failed)?;
        }
        // The first look at the file: a wrong key shows here.
        c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(failed)?;
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")
            .map_err(failed)?;
        Self::set_up(c)
    }

    fn set_up(c: rusqlite::Connection) -> Result<Self, DbError> {
        // On in Durable Objects and D1 too.
        c.pragma_update(None, "foreign_keys", true).map_err(failed)?;
        Ok(Self(Mutex::new(c)))
    }

    /// The directory's tables, as `wrangler d1 migrations apply` makes them on Cloudflare.
    pub fn with_directory(self) -> Result<Self, DbError> {
        let have = Sql::query(&self, "PRAGMA user_version", vec![])?;
        let have = have.first().map_or(Ok(0), |r| r.int(0))?;
        for (n, step) in (1..).zip(schema::DIRECTORY) {
            if n > have {
                transaction(&self, || {
                    self.script(step)?;
                    self.script(&format!("PRAGMA user_version = {n}"))
                })?;
            }
        }
        Ok(self)
    }

    /// Removes everything, as a Durable Object's storage can.
    pub fn clear(&self) -> Result<(), DbError> {
        self.script("PRAGMA foreign_keys = OFF")?;
        for r in Sql::query(
            self,
            "SELECT type, name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%'",
            vec![],
        )? {
            self.script(&format!("DROP {} \"{}\"", r.text(0)?, r.text(1)?))?;
        }
        self.script("PRAGMA foreign_keys = ON")
    }

    fn lock(&self) -> MutexGuard<'_, rusqlite::Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Sql for LocalSql {
    fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError> {
        check(&params)?;
        let c = self.lock();
        let mut s = c.prepare_cached(sql).map_err(failed)?;
        let columns = s.column_count();
        let mut rows = s.query(rusqlite::params_from_iter(params)).map_err(failed)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(failed)? {
            let row = (0..columns)
                .map(|i| read(r.get_ref(i).map_err(failed)?))
                .collect::<Result<_, _>>()?;
            out.push(Row(row));
        }
        Ok(out)
    }

    fn script(&self, sql: &str) -> Result<(), DbError> {
        self.lock().execute_batch(sql).map_err(failed)
    }

    fn atomic(&self, work: &mut dyn FnMut() -> bool) -> Result<(), DbError> {
        self.script("BEGIN IMMEDIATE")?;
        if work() {
            self.script("COMMIT").inspect_err(|_| {
                let _ = self.script("ROLLBACK");
            })
        } else {
            self.script("ROLLBACK")
        }
    }
}

#[async_trait::async_trait]
impl Shared for LocalSql {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError> {
        Sql::query(self, sql, params)
    }
}
