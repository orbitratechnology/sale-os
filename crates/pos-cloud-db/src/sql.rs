//! The two kinds of SQLite the cloud uses, and nothing else about where they run.

use serde::de::DeserializeOwned;
use uuid::Uuid;

/// A bound parameter, or a column of a result.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Int(i64::from(v))
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Text(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Text(v)
    }
}
impl From<&String> for Value {
    fn from(v: &String) -> Self {
        Value::Text(v.clone())
    }
}
impl From<Uuid> for Value {
    fn from(v: Uuid) -> Self {
        Value::Text(v.to_string())
    }
}
impl From<&[u8]> for Value {
    fn from(v: &[u8]) -> Self {
        Value::Blob(v.to_vec())
    }
}
impl From<&serde_json::Value> for Value {
    fn from(v: &serde_json::Value) -> Self {
        Value::Text(v.to_string())
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DbError {
    /// A key that is already taken.
    #[error("{0}")]
    Taken(String),
    /// Another rule of the tables (a check, a reference to nothing).
    #[error("{0}")]
    Refused(String),
    /// A number the database cannot hold exactly: Cloudflare hands integers over as
    /// JavaScript numbers.
    #[error("{0} is out of range")]
    Range(i64),
    /// Anything else: the same request may work later.
    #[error("{0}")]
    Failed(String),
}

impl DbError {
    /// From SQLite's own words, which are the same on Cloudflare and locally.
    pub fn from_message(text: impl Into<String>) -> Self {
        let text = text.into();
        if text.contains("UNIQUE constraint failed") {
            Self::Taken(text)
        } else if text.contains("constraint failed") {
            Self::Refused(text)
        } else {
            Self::Failed(text)
        }
    }

    /// Whether sending the same data again can never work.
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::Failed(_))
    }
}

/// The largest integer a JavaScript number holds exactly.
const MAX_SAFE: i64 = (1 << 53) - 1;

/// Refuses parameters that would not come back as they went in.
pub fn check(params: &[Value]) -> Result<(), DbError> {
    for p in params {
        if let Value::Int(n) = p
            && !(-MAX_SAFE..=MAX_SAFE).contains(n)
        {
            return Err(DbError::Range(*n));
        }
    }
    Ok(())
}

/// One row of a result, read by position.
#[derive(Clone, Debug, PartialEq)]
pub struct Row(pub Vec<Value>);

impl Row {
    fn at(&self, i: usize) -> &Value {
        self.0.get(i).unwrap_or(&Value::Null)
    }

    fn wrong(&self, i: usize, wanted: &str) -> DbError {
        DbError::Failed(format!("column {i} is not {wanted}"))
    }

    pub fn int(&self, i: usize) -> Result<i64, DbError> {
        self.opt_int(i)?.ok_or_else(|| self.wrong(i, "a number"))
    }

    pub fn opt_int(&self, i: usize) -> Result<Option<i64>, DbError> {
        match self.at(i) {
            Value::Null => Ok(None),
            Value::Int(n) => Ok(Some(*n)),
            _ => Err(self.wrong(i, "a number")),
        }
    }

    pub fn flag(&self, i: usize) -> Result<bool, DbError> {
        self.int(i).map(|n| n != 0)
    }

    pub fn text(&self, i: usize) -> Result<String, DbError> {
        self.opt_text(i)?.ok_or_else(|| self.wrong(i, "text"))
    }

    pub fn opt_text(&self, i: usize) -> Result<Option<String>, DbError> {
        match self.at(i) {
            Value::Null => Ok(None),
            Value::Text(s) => Ok(Some(s.clone())),
            _ => Err(self.wrong(i, "text")),
        }
    }

    pub fn blob(&self, i: usize) -> Result<Vec<u8>, DbError> {
        match self.at(i) {
            Value::Blob(b) => Ok(b.clone()),
            _ => Err(self.wrong(i, "bytes")),
        }
    }

    pub fn uuid(&self, i: usize) -> Result<Uuid, DbError> {
        self.opt_uuid(i)?.ok_or_else(|| self.wrong(i, "an id"))
    }

    pub fn opt_uuid(&self, i: usize) -> Result<Option<Uuid>, DbError> {
        self.opt_text(i)?
            .map(|s| s.parse().map_err(|_| self.wrong(i, "an id")))
            .transpose()
    }

    /// A JSON column.
    pub fn json<T: DeserializeOwned>(&self, i: usize) -> Result<T, DbError> {
        serde_json::from_str(&self.text(i)?).map_err(|e| DbError::Failed(format!("column {i}: {e}")))
    }
}

/// A database that belongs to one caller at a time: a Durable Object's own SQLite. Its calls
/// do not wait, so nothing else runs between two of them within one request step.
pub trait Sql: Send + Sync {
    /// Runs one statement and returns its rows.
    fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError>;

    /// Runs statements without parameters (a migration).
    fn script(&self, sql: &str) -> Result<(), DbError>;

    /// Runs `work` as one transaction: kept if it returns true, undone otherwise. Not nested.
    fn atomic(&self, work: &mut dyn FnMut() -> bool) -> Result<(), DbError>;
}

/// `work` as one transaction, undone when it fails.
pub fn transaction<T, E: From<DbError>>(db: &dyn Sql, work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let mut work = Some(work);
    let mut result = None;
    db.atomic(&mut || {
        let Some(work) = work.take() else { return false };
        let r = work();
        let keep = r.is_ok();
        result = Some(r);
        keep
    })?;
    result.unwrap_or_else(|| Err(DbError::Failed("the transaction did not run".into()).into()))
}

/// The database every part of the cloud shares (D1), reached over the network. Each statement
/// is a transaction of its own.
#[async_trait::async_trait]
pub trait Shared: Send + Sync {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError>;
}

/// The time now, in epoch milliseconds.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlites_words_become_kinds() {
        let taken =
            DbError::from_message("UNIQUE constraint failed: facts.kind, facts.id: SQLITE_CONSTRAINT");
        assert!(matches!(taken, DbError::Taken(_)) && taken.is_final());
        let check = DbError::from_message("CHECK constraint failed: one = 1");
        assert!(matches!(check, DbError::Refused(_)) && check.is_final());
        let locked = DbError::from_message("database is locked");
        assert!(matches!(locked, DbError::Failed(_)) && !locked.is_final());
    }

    #[test]
    fn numbers_javascript_cannot_hold_are_refused() {
        assert_eq!(check(&[Value::Int(MAX_SAFE), Value::Int(-MAX_SAFE)]), Ok(()));
        assert_eq!(
            check(&[Value::Int(MAX_SAFE + 1)]),
            Err(DbError::Range(MAX_SAFE + 1))
        );
        assert!(DbError::Range(1).is_final());
    }
}
