//! Ordinary SQLite in place of Cloudflare's, for tests and the development server.

use crate::schema;
use crate::sql::{DbError, Row, Shared, Sql, Value, check, transaction};
use rusqlite::types::{ToSqlOutput, ValueRef};
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

/// One SQLite database, in memory or in a file. As in a Durable Object, whoever has a transaction open
/// has the database to themselves until it is done: several tills ask at the same time.
pub struct LocalSql {
    connection: Mutex<rusqlite::Connection>,
    /// Whose transaction is open.
    turn: Mutex<Option<ThreadId>>,
    over: Condvar,
}

/// A transaction under way. It is undone when the work in it panics.
struct Turn<'a>(&'a LocalSql, bool);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if !self.1 {
            let _ = self.0.script("ROLLBACK");
        }
        *held(&self.0.turn) = None;
        self.0.over.notify_all();
    }
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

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
        Ok(Self {
            connection: Mutex::new(c),
            turn: Mutex::new(None),
            over: Condvar::new(),
        })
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

    /// Waits until nobody else has a transaction open.
    fn mine(&self) -> MutexGuard<'_, Option<ThreadId>> {
        let me = std::thread::current().id();
        let turn = held(&self.turn);
        self.over
            .wait_while(turn, |t| t.is_some_and(|t| t != me))
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self) -> MutexGuard<'_, rusqlite::Connection> {
        // Nobody opens a transaction between the look and the statement.
        let _turn = self.mine();
        held(&self.connection)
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
        let me = std::thread::current().id();
        {
            let mut turn = self.mine();
            if *turn == Some(me) {
                return Err(DbError::Failed("a transaction within a transaction".into()));
            }
            held(&self.connection)
                .execute_batch("BEGIN IMMEDIATE")
                .map_err(failed)?;
            *turn = Some(me);
        }
        let mut turn = Turn(self, false);
        if work() {
            self.script("COMMIT")?;
            turn.1 = true;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Shared for LocalSql {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError> {
        Sql::query(self, sql, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight at once, each adding to one number and undoing every third time: nobody is refused, nobody
    /// sees or undoes what another one is in the middle of.
    #[test]
    fn several_at_once_have_their_turn() {
        let db = LocalSql::in_memory().unwrap();
        db.script(
            "CREATE TABLE n (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER); INSERT INTO n VALUES (1, 0, 0)",
        )
        .unwrap();
        let both = || {
            let rows = Sql::query(&db, "SELECT a, b FROM n", vec![]).unwrap();
            (rows[0].int(0).unwrap(), rows[0].int(1).unwrap())
        };
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for n in 0..150 {
                        let done: Result<(), DbError> = transaction(&db, || {
                            db.script("UPDATE n SET a = a + 1")?;
                            std::thread::yield_now();
                            db.script("UPDATE n SET b = b + 1")?;
                            if n % 3 == 0 {
                                Err(DbError::Failed("changed my mind".into()))
                            } else {
                                Ok(())
                            }
                        });
                        assert_eq!(done.is_err(), n % 3 == 0, "{done:?}");
                        let (a, b) = both();
                        assert_eq!(a, b, "half of someone's change");
                    }
                });
            }
        });
        assert_eq!(both(), (800, 800));
    }

    #[test]
    fn work_that_panics_leaves_nothing_and_holds_up_nobody() {
        let db = LocalSql::in_memory().unwrap();
        db.script("CREATE TABLE n (a INTEGER)").unwrap();
        let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            db.atomic(&mut || {
                db.script("INSERT INTO n VALUES (1)").unwrap();
                panic!("on purpose")
            })
        }));
        assert!(broke.is_err());
        let there = |sql| Sql::query(&db, sql, vec![]).unwrap()[0].int(0).unwrap();
        assert_eq!(there("SELECT count(*) FROM n"), 0);
        let nested = db.atomic(&mut || db.atomic(&mut || true).is_err());
        assert!(nested.is_ok());
    }
}
