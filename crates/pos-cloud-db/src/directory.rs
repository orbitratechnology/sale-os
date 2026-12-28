//! Who the owners are and which business each one has (D1). The owner a business answers to is
//! recorded in its own database; the row here is what finds it from the account.

use crate::sql::{DbError, Shared};
use uuid::Uuid;

/// What sign-in needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub account_id: Uuid,
    pub password_hash: String,
    pub active: bool,
}

/// Creates an account; false when the email (compared without case) already has one.
pub async fn create_account(
    db: &dyn Shared,
    account_id: Uuid,
    email: &str,
    password_hash: &str,
    now: i64,
) -> Result<bool, DbError> {
    let made = db
        .query(
            "INSERT INTO accounts (account_id, email, password_hash, created_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (email) DO NOTHING RETURNING 1",
            vec![account_id.into(), email.into(), password_hash.into(), now.into()],
        )
        .await?;
    Ok(!made.is_empty())
}

pub async fn account(db: &dyn Shared, email: &str) -> Result<Option<Account>, DbError> {
    db.query(
        "SELECT account_id, password_hash, status = 'active' FROM accounts WHERE email = ?1",
        vec![email.into()],
    )
    .await?
    .first()
    .map(|r| {
        Ok(Account {
            account_id: r.uuid(0)?,
            password_hash: r.text(1)?,
            active: r.flag(2)?,
        })
    })
    .transpose()
}

/// Reserves a business's id for `owner`; false when another account has it.
pub async fn claim_business(
    db: &dyn Shared,
    business_id: Uuid,
    owner: Uuid,
    now: i64,
) -> Result<bool, DbError> {
    db.query(
        "INSERT INTO businesses (business_id, owner_id, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (business_id) DO NOTHING",
        vec![business_id.into(), owner.into(), now.into()],
    )
    .await?;
    Ok(owner_of(db, business_id).await? == Some(owner))
}

pub async fn owner_of(db: &dyn Shared, business_id: Uuid) -> Result<Option<Uuid>, DbError> {
    db.query(
        "SELECT owner_id FROM businesses WHERE business_id = ?1",
        vec![business_id.into()],
    )
    .await?
    .first()
    .map(|r| r.uuid(0))
    .transpose()
}

/// The owner's businesses, oldest first.
pub async fn businesses_of(db: &dyn Shared, owner: Uuid) -> Result<Vec<Uuid>, DbError> {
    db.query(
        "SELECT business_id FROM businesses WHERE owner_id = ?1 ORDER BY created_at, business_id",
        vec![owner.into()],
    )
    .await?
    .iter()
    .map(|r| r.uuid(0))
    .collect()
}

/// The room every business's files take together.
pub async fn stored(db: &dyn Shared) -> Result<i64, DbError> {
    db.query("SELECT coalesce(sum(bytes), 0) FROM stored", vec![])
        .await?
        .first()
        .map_or(Ok(0), |r| r.int(0))
}

/// Records the room one business's files take.
pub async fn set_stored(db: &dyn Shared, business_id: Uuid, bytes: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO stored (business_id, bytes) VALUES (?1, ?2)
         ON CONFLICT (business_id) DO UPDATE SET bytes = ?2",
        vec![business_id.into(), bytes.into()],
    )
    .await
    .map(drop)
}

/// Forgets a business whose data has been removed.
pub async fn forget_business(db: &dyn Shared, business_id: Uuid) -> Result<(), DbError> {
    db.query(
        "DELETE FROM stored WHERE business_id = ?1",
        vec![business_id.into()],
    )
    .await?;
    db.query(
        "DELETE FROM businesses WHERE business_id = ?1",
        vec![business_id.into()],
    )
    .await
    .map(|_| ())
}

/// Whether the directory answers.
pub async fn ping(db: &dyn Shared) -> Result<(), DbError> {
    db.query("SELECT 1", vec![]).await.map(|_| ())
}
