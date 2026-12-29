//! A Durable Object's own SQLite.

use pos_cloud_db::{DbError, Row, Sql, Value, check};
use std::sync::atomic::{AtomicUsize, Ordering};
use worker::durable::Storage;
use worker::send::SendWrapper;
use worker::{SqlStorage, SqlStorageValue};

pub struct ObjectSql {
    sql: SqlStorage,
    storage: SendWrapper<Storage>,
    written: AtomicUsize,
}

fn failed(e: worker::Error) -> DbError {
    DbError::from_message(e.to_string())
}

pub fn into_js(v: Value) -> SqlStorageValue {
    match v {
        Value::Null => SqlStorageValue::Null,
        Value::Int(n) => SqlStorageValue::Integer(n),
        Value::Text(s) => SqlStorageValue::String(s),
        Value::Blob(b) => SqlStorageValue::Blob(b),
    }
}

pub fn from_js(v: SqlStorageValue) -> Result<Value, DbError> {
    Ok(match v {
        SqlStorageValue::Null => Value::Null,
        SqlStorageValue::Boolean(b) => b.into(),
        SqlStorageValue::Integer(n) => Value::Int(n),
        SqlStorageValue::String(s) => Value::Text(s),
        SqlStorageValue::Blob(b) => Value::Blob(b),
        SqlStorageValue::Float(_) => return Err(DbError::Failed("not a whole number".into())),
    })
}

impl ObjectSql {
    pub fn new(storage: Storage) -> Self {
        Self {
            sql: storage.sql(),
            storage: SendWrapper(storage),
            written: AtomicUsize::new(0),
        }
    }

    /// Rows written since this was last asked, as Cloudflare counts them.
    pub fn written(&self) -> usize {
        self.written.swap(0, Ordering::Relaxed)
    }
}

impl Sql for ObjectSql {
    fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError> {
        check(&params)?;
        let params: Vec<SqlStorageValue> = params.into_iter().map(into_js).collect();
        let cursor = self.sql.exec(sql, params).map_err(failed)?;
        let rows = cursor
            .raw()
            .map(|row| {
                let row = row.map_err(failed)?;
                row.into_iter().map(from_js).collect::<Result<_, _>>().map(Row)
            })
            .collect();
        self.written.fetch_add(cursor.rows_written(), Ordering::Relaxed);
        rows
    }

    fn script(&self, sql: &str) -> Result<(), DbError> {
        self.sql.exec(sql, None).map(|_| ()).map_err(failed)
    }

    fn atomic(&self, work: &mut dyn FnMut() -> bool) -> Result<(), DbError> {
        let mut undone = false;
        let done = self.storage.transaction_sync(|| {
            if work() {
                Ok(())
            } else {
                undone = true;
                // What undoes it; nobody sees it.
                Err(worker::Error::from("undone"))
            }
        });
        match done {
            Err(e) if !undone => Err(failed(e)),
            _ => Ok(()),
        }
    }
}
