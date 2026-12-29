//! Who an owner is (D-09): email and password for the pilot, behind `IdentityProvider` so a
//! managed OIDC provider can replace it before general availability.

use super::sign_in::{Answer, Ask, SignIn};
use pos_cloud_db::{DbError, Shared, directory, now_ms};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    /// Wrong email or wrong password: deliberately one case.
    #[error("the email or the password is wrong")]
    InvalidCredentials,
    #[error("an account with this email already exists")]
    EmailTaken,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("identity store: {0}")]
    Store(String),
}

impl From<DbError> for IdentityError {
    fn from(e: DbError) -> Self {
        Self::Store(e.to_string())
    }
}

#[async_trait::async_trait]
pub trait IdentityProvider: Send + Sync {
    async fn signup(&self, email: &str, password: &str) -> Result<Uuid, IdentityError>;
    async fn login(&self, email: &str, password: &str) -> Result<Uuid, IdentityError>;
}

/// The desk an email's passwords are hashed and its attempts counted at. Named by a digest,
/// so that no address shows in the platform's list of objects.
pub(crate) fn desk_for(email: &str) -> String {
    let digest = Sha256::digest(email.trim().to_lowercase().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("email:{hex}")
}

/// Email and password accounts in the directory, hashed with Argon2id.
pub struct PasswordIdentity {
    pub directory: Arc<dyn Shared>,
    pub sign_in: Arc<dyn SignIn>,
}

/// Trimmed, and plausibly an email address.
fn check_email(email: &str) -> Result<(), IdentityError> {
    let user = |part: &str| {
        let own = |b: u8| b.is_ascii_graphic() && !b"\"(),:;<>@[\\]".contains(&b);
        !part.is_empty() && part.bytes().all(own)
    };
    let host = |part: &str| {
        let own = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
        (1..=63).contains(&part.len())
            && part.bytes().all(own)
            && !part.starts_with('-')
            && !part.ends_with('-')
    };
    let ok = email.len() <= 254
        && email.split_once('@').is_some_and(|(u, h)| {
            u.len() <= 64 && u.split('.').all(user) && h.contains('.') && h.split('.').all(host)
        });
    ok.then_some(())
        .ok_or(IdentityError::Invalid("that is not an email address"))
}

#[async_trait::async_trait]
impl IdentityProvider for PasswordIdentity {
    async fn signup(&self, email: &str, password: &str) -> Result<Uuid, IdentityError> {
        check_email(email)?;
        super::password::check(password).map_err(IdentityError::Invalid)?;
        let ask = Ask::Hash {
            password: password.to_owned(),
        };
        let Answer::Hash { hash } = self
            .sign_in
            .ask(&desk_for(email), ask)
            .await
            .map_err(IdentityError::Store)?
        else {
            return Err(IdentityError::Store("no hash came back".into()));
        };
        let id = Uuid::now_v7();
        if directory::create_account(&*self.directory, id, email, &hash, now_ms()).await? {
            Ok(id)
        } else {
            Err(IdentityError::EmailTaken)
        }
    }

    async fn login(&self, email: &str, password: &str) -> Result<Uuid, IdentityError> {
        let account = match check_email(email) {
            Ok(()) => directory::account(&*self.directory, email).await?,
            Err(_) => None,
        }
        .filter(|a| a.active);
        let ask = Ask::Verify {
            hash: account.as_ref().map(|a| a.password_hash.clone()),
            password: password.to_owned(),
        };
        let answer = self
            .sign_in
            .ask(&desk_for(email), ask)
            .await
            .map_err(IdentityError::Store)?;
        match (account, answer) {
            (Some(a), Answer::Verify { matches: true }) => Ok(a.account_id),
            _ => Err(IdentityError::InvalidCredentials),
        }
    }
}
