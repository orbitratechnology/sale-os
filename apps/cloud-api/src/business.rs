//! One business's side of the API, beside that business's own database. The front hands it
//! whole requests; it checks the token again and then the caller against its own tables, so
//! nothing here depends on the front having asked the right business.

use crate::auth::jwt::{Claims, TokenSigner};
use crate::auth::{UserPrincipal, bearer, now_secs};
use crate::backups::Vault;
use crate::sync::Appliers;
use crate::{Config, Problem};
use axum::Router;
use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use pos_cloud_db::business::{Business as Record, business, device_seen};
use pos_cloud_db::{DbError, Shared, Sql, directory, now_ms, schema};
use pos_domain::ErrorCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

/// What a business needs from where it runs.
#[async_trait::async_trait]
pub trait Host: Send + Sync {
    /// Calls [`Business::woken`] at this time (epoch milliseconds), or soon after.
    async fn wake_at(&self, ms: i64) -> Result<(), String>;
    /// Removes everything this business has stored.
    async fn wipe(&self) -> Result<(), String>;
}

/// Shared request state.
#[derive(Clone)]
pub struct Business {
    pub config: Arc<Config>,
    pub(crate) signer: Arc<TokenSigner>,
    pub db: Arc<dyn Sql>,
    pub(crate) directory: Arc<dyn Shared>,
    pub(crate) host: Arc<dyn Host>,
    /// The tills' backups.
    pub(crate) vault: Arc<dyn Vault>,
    /// Sync event appliers by type (E17-T04..T06).
    pub(crate) appliers: Arc<Appliers>,
    /// The database is known to exist, with the latest tables.
    open: Arc<AtomicBool>,
}

impl Business {
    pub fn new(
        config: Arc<Config>,
        db: Arc<dyn Sql>,
        directory: Arc<dyn Shared>,
        host: Arc<dyn Host>,
        vault: Arc<dyn Vault>,
    ) -> Self {
        Self {
            signer: Arc::new(TokenSigner::from_seed(
                &config.jwt_signing_key,
                &config.jwt_issuer,
            )),
            config,
            db,
            directory,
            host,
            vault,
            appliers: Arc::new(Appliers::standard()),
            open: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The same with another applier set (tests).
    pub fn with_appliers(mut self, appliers: Appliers) -> Self {
        self.appliers = Arc::new(appliers);
        self
    }

    pub fn router(&self) -> Router {
        let v1 = Router::new()
            .merge(crate::devices::routes())
            .merge(crate::sync::routes())
            .merge(crate::catalog::routes())
            .merge(crate::reports::routes())
            .merge(crate::stock::routes())
            .merge(crate::backups::routes());
        Router::new().nest("/v1", v1).with_state(self.clone())
    }

    /// The business, if it has been created. Looking writes nothing.
    pub fn record(&self) -> Result<Option<Record>, DbError> {
        if !self.open.load(Ordering::Relaxed) {
            if !schema::open_business(&*self.db, now_ms())? {
                return Ok(None);
            }
            self.open.store(true, Ordering::Relaxed);
        }
        business(&*self.db)
    }

    /// The host's call at the time asked for in [`Host::wake_at`]: removes the business when
    /// its deletion is due (E19-T10). True when it did.
    pub async fn woken(&self) -> Result<bool, String> {
        let Some(b) = self.record().map_err(|e| e.to_string())? else {
            return Ok(false);
        };
        let Some(due) = b.deletion_due_at else {
            return Ok(false);
        };
        if due > now_ms() {
            self.host.wake_at(due).await?;
            return Ok(false);
        }
        // The data last: if a step before it fails, the host calls again.
        crate::backups::remove(&*self.vault, &format!("{}/", b.business_id)).await?;
        directory::forget_business(&*self.directory, b.business_id)
            .await
            .map_err(|e| e.to_string())?;
        self.host.wipe().await?;
        self.open.store(false, Ordering::Relaxed);
        tracing::warn!(business_id = %b.business_id, "cloud business deleted: its grace period ended");
        Ok(true)
    }
}

impl FromRef<Business> for Arc<TokenSigner> {
    fn from_ref(b: &Business) -> Self {
        b.signer.clone()
    }
}

// ---------- problems ----------

pub(crate) fn problem(status: StatusCode, code: ErrorCode, title: &str) -> Problem {
    Problem::new(status, code, title, None)
}

/// Someone else's business, or none: the same answer.
pub(crate) fn not_found() -> Problem {
    problem(StatusCode::NOT_FOUND, ErrorCode::NotFound, "Not found")
}

impl From<DbError> for Problem {
    fn from(e: DbError) -> Self {
        if let DbError::Range(n) = e {
            return Problem::validation(format!("{n} is out of range"));
        }
        tracing::error!(error = %e, "database error");
        problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::Internal,
            "Internal error",
        )
    }
}

// ---------- who is calling ----------

/// What a device token says, its signature checked and nothing else.
#[derive(Clone, Copy, Debug)]
pub struct DeviceToken {
    pub business_id: Uuid,
    pub register_id: Uuid,
    pub device_id: Uuid,
}

fn device_token_required() -> Problem {
    problem(
        StatusCode::UNAUTHORIZED,
        ErrorCode::AuthRequired,
        "Device token required",
    )
}

impl DeviceToken {
    fn read(c: Claims) -> Option<Self> {
        let id = |v: Option<String>| v?.parse().ok();
        Some(Self {
            business_id: id(c.business_id)?,
            register_id: id(c.register_id)?,
            device_id: id(c.device_id)?,
        })
    }
}

impl<S> FromRequestParts<S> for DeviceToken
where
    S: Send + Sync,
    Arc<TokenSigner>: FromRef<S>,
{
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let signer = Arc::<TokenSigner>::from_ref(state);
        bearer(&parts.headers)
            .and_then(|token| signer.verify(token, "device", now_secs()).ok())
            .and_then(Self::read)
            .ok_or_else(device_token_required)
    }
}

/// A linked register of this business. The device's status is looked at on every request, so
/// one that was cut off stops at once rather than when its token expires.
#[derive(Clone, Copy, Debug)]
pub struct DevicePrincipal {
    pub business_id: Uuid,
    pub register_id: Uuid,
    pub device_id: Uuid,
}

impl FromRequestParts<Business> for DevicePrincipal {
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, b: &Business) -> Result<Self, Self::Rejection> {
        let t = DeviceToken::from_request_parts(parts, b).await?;
        if b.record()?.is_none_or(|r| r.business_id != t.business_id) {
            return Err(device_token_required());
        }
        match device_seen(&*b.db, t.device_id, now_ms())? {
            Some(true) => Ok(Self {
                business_id: t.business_id,
                register_id: t.register_id,
                device_id: t.device_id,
            }),
            Some(false) => Err(crate::devices::revoked()),
            None => Err(device_token_required()),
        }
    }
}

/// The owner of this business, whatever its status. Anyone else is told there is none.
#[derive(Clone, Debug)]
pub struct Owner {
    pub account_id: Uuid,
    pub business: Record,
}

impl FromRequestParts<Business> for Owner {
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, b: &Business) -> Result<Self, Self::Rejection> {
        let user = UserPrincipal::from_request_parts(parts, b).await?;
        b.record()?
            .filter(|r| r.owner_id == user.account_id)
            .map(|business| Self {
                account_id: user.account_id,
                business,
            })
            .ok_or_else(not_found)
    }
}

impl Owner {
    /// The owner, asking about the business `named` in the request while it is in use.
    pub fn of_active(&self, named: Uuid) -> Result<(), Problem> {
        if self.business.active && self.business.business_id == named {
            Ok(())
        } else {
            Err(not_found())
        }
    }
}

/// Whoever may read a business's reports and backups: one of its linked registers (the business comes
/// from the token) or its owner (the business is named by `businessId`).
pub enum Caller {
    Device(DevicePrincipal),
    Owner(Owner),
}

impl FromRequestParts<Business> for Caller {
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, b: &Business) -> Result<Self, Self::Rejection> {
        match DevicePrincipal::from_request_parts(parts, b).await {
            Ok(d) => Ok(Self::Device(d)),
            // A revoked device stays refused; anything else may be an account token.
            Err(e) if e.code == ErrorCode::SyncDeviceRevoked => Err(e),
            Err(e) => match UserPrincipal::from_request_parts(parts, b).await {
                Ok(_) => Owner::from_request_parts(parts, b).await.map(Self::Owner),
                Err(_) => Err(e),
            },
        }
    }
}

impl Caller {
    /// Refuses a device that names another business than its own, and an owner who does not
    /// name theirs.
    pub fn may_read(&self, named: Option<Uuid>) -> Result<(), Problem> {
        match self {
            Self::Device(d) if named.is_some_and(|n| n != d.business_id) => Err(not_found()),
            Self::Device(_) => Ok(()),
            Self::Owner(o) => {
                o.of_active(named.ok_or_else(|| Problem::validation("businessId is required"))?)
            }
        }
    }

    pub fn business_id(&self) -> Uuid {
        match self {
            Self::Device(d) => d.business_id,
            Self::Owner(o) => o.business.business_id,
        }
    }

    /// The one register a device may read about; the owner may read about all.
    pub fn only_register(&self) -> Option<Uuid> {
        match self {
            Self::Device(d) => Some(d.register_id),
            Self::Owner(_) => None,
        }
    }
}
