//! The slow and the counted parts of signing in. Hashing a password takes far longer than a
//! Worker may compute for, and attempts must be counted in one place, so both happen at a
//! desk of their own: a Durable Object per address and per email on Cloudflare.

use super::password::Hasher;
use pos_cloud_db::{DbError, Sql, limits, schema};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What a desk is asked. It holds passwords, so it has no `Debug`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Ask {
    /// Count an attempt.
    Attempt { key: String },
    /// Hash a new password.
    Hash { password: String },
    /// Compare a password with a hash. Without a hash there is nothing to match, which takes
    /// as long: the two cannot be told apart from outside.
    Verify { hash: Option<String>, password: String },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase")]
pub enum Answer {
    /// The attempt may go on, or must wait this long first.
    Attempt {
        wait_ms: Option<i64>,
    },
    Hash {
        hash: String,
    },
    Verify {
        matches: bool,
    },
}

/// Reaches the desk named `desk`; the same name is always the same desk.
#[async_trait::async_trait]
pub trait SignIn: Send + Sync {
    async fn ask(&self, desk: &str, ask: Ask) -> Result<Answer, String>;
}

/// A desk, wherever it stands.
#[derive(Clone)]
pub struct Desk {
    db: Arc<dyn Sql>,
    hasher: Arc<Hasher>,
}

impl Desk {
    pub fn new(db: Arc<dyn Sql>, hasher: Arc<Hasher>) -> Self {
        Self { db, hasher }
    }

    pub fn answer(&self, ask: &Ask, now: i64) -> Result<Answer, DbError> {
        Ok(match ask {
            Ask::Attempt { key } => {
                schema::create_limits(&*self.db, now)?;
                Answer::Attempt {
                    wait_ms: limits::attempt(&*self.db, key, now)?,
                }
            }
            Ask::Hash { password } => Answer::Hash {
                hash: self.hasher.hash(password),
            },
            Ask::Verify {
                hash: Some(hash),
                password,
            } => Answer::Verify {
                matches: self.hasher.verify(hash, password),
            },
            Ask::Verify { hash: None, password } => {
                self.hasher.hash(password);
                Answer::Verify { matches: false }
            }
        })
    }
}
