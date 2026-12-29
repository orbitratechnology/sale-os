//! The business, its linked devices, refresh-token rotation and revocation (E16-T04,
//! SYN-001, ADR-013), as the business itself answers them.

use crate::Problem;
use crate::auth::jwt::Claims;
use crate::auth::{UserPrincipal, now_secs};
use crate::business::{Business, DevicePrincipal, Owner, not_found, problem};
use crate::extract::{ApiJson, ApiPath};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use pos_cloud_db::business::{self as db, Rotation};
use pos_cloud_db::{now_ms, schema, transaction};
use pos_domain::ErrorCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Device access tokens live 15 minutes; refresh tokens 90 days (rotated on every use).
pub const DEVICE_TOKEN_SECS: i64 = 15 * 60;
pub const REFRESH_DAYS: i64 = 90;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub(crate) fn routes() -> Router<Business> {
    Router::new()
        .route("/businesses", post(create_business).get(this_business))
        .route(
            "/businesses/{business_id}/deletion",
            post(request_deletion).delete(cancel_deletion),
        )
        .route("/devices/register", post(register_device))
        .route("/devices", get(list_devices))
        .route("/devices/{device_id}/revoke", post(revoke))
        .route("/auth/device/refresh", post(refresh))
}

/// RFC 3339, to the millisecond.
pub(crate) fn rfc3339(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

// ---------- the business ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewBusinessRequest {
    pub business_id: Uuid,
    name: String,
    country_code: String,
    timezone: String,
    currency_code: String,
    currency_exponent: i16,
    prices_include_tax: bool,
}

impl NewBusinessRequest {
    pub fn check(&self) -> Result<(), Problem> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(Problem::validation("name: required, at most 80 characters"));
        }
        if self.country_code.len() != 2 || !self.country_code.chars().all(|c| c.is_ascii_uppercase()) {
            return Err(Problem::validation("countryCode: two capital letters (ISO 3166)"));
        }
        if self.timezone.len() > 64 || pos_domain::time::parse_time_zone(&self.timezone).is_err() {
            return Err(Problem::validation("timezone: an IANA time zone name"));
        }
        let currency = pos_domain::Currency::from_iso(&self.currency_code)
            .map_err(|e| Problem::validation(e.to_string()))?;
        if i16::from(currency.exponent) != self.currency_exponent {
            return Err(Problem::validation(
                "currencyExponent: does not match the currency",
            ));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BusinessDto {
    pub business_id: Uuid,
    pub name: String,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub currency_exponent: i64,
    pub prices_include_tax: bool,
    pub version: i64,
    pub status: String,
    /// While a deletion can still be cancelled: when the data goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletion_due_at: Option<String>,
}

impl From<db::Business> for BusinessDto {
    fn from(b: db::Business) -> Self {
        Self {
            business_id: b.business_id,
            name: b.name,
            country_code: b.country_code,
            timezone: b.timezone,
            currency_code: b.currency_code,
            currency_exponent: b.currency_exponent,
            prices_include_tax: b.prices_include_tax,
            version: b.version,
            status: if b.active { "active" } else { "deleted" }.to_owned(),
            deletion_due_at: b.deletion_due_at.map(rfc3339),
        }
    }
}

/// Creates this business, whose id the front has claimed for the caller.
async fn create_business(
    State(b): State<Business>,
    user: UserPrincipal,
    ApiJson(req): ApiJson<NewBusinessRequest>,
) -> Result<Response, Problem> {
    req.check()?;
    if let Some(existing) = b.record()? {
        if existing.owner_id != user.account_id || existing.business_id != req.business_id {
            return Err(problem(
                StatusCode::CONFLICT,
                ErrorCode::SyncBusinessIdTaken,
                "Business ID taken",
            ));
        }
        return Ok(Json(BusinessDto::from(existing)).into_response());
    }
    let now = now_ms();
    schema::create_business(&*b.db, now)?;
    transaction(&*b.db, || {
        db::insert_business(
            &*b.db,
            &db::NewBusiness {
                business_id: req.business_id,
                owner_id: user.account_id,
                name: req.name.trim(),
                country_code: &req.country_code,
                timezone: &req.timezone,
                currency_code: &req.currency_code,
                currency_exponent: i64::from(req.currency_exponent),
                prices_include_tax: req.prices_include_tax,
            },
            now,
        )
    })?;
    let created = b.record()?.ok_or_else(not_found)?;
    tracing::info!(business_id = %req.business_id, account_id = %user.account_id, "business created");
    Ok((StatusCode::CREATED, Json(BusinessDto::from(created))).into_response())
}

/// This business, as a list of one: the front joins the lists of all an owner has.
async fn this_business(owner: Owner) -> Json<[BusinessDto; 1]> {
    Json([owner.business.into()])
}

// ---------- devices ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegisterRequest {
    pub business_id: Uuid,
    register_id: Uuid,
    register_name: String,
    /// Omitted, or taken by another register: the next free `Rnn` is assigned.
    #[serde(default)]
    register_code: Option<String>,
    /// Omitted when joining a business: its first location.
    #[serde(default)]
    location_id: Option<Uuid>,
    installation_id: Uuid,
    app_version: String,
    os_info: Option<String>,
    /// The owner confirmed replacing the device already linked to this register.
    #[serde(default)]
    replace_existing: bool,
}

/// A device's credentials. Never logged; never derive Debug.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCredentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<Uuid>,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    /// Registration only: the register's code and location, which may have been assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
}

/// A refresh token: which business and device it is for, its number, and 32 random bytes. The
/// device keeps the text; the cloud keeps its SHA-256. Never derive Debug.
pub(crate) struct RefreshToken {
    pub business_id: Uuid,
    device_id: Uuid,
    n: i64,
    text: String,
}

impl RefreshToken {
    const LEN: usize = 16 + 16 + 8 + 32;

    fn new(business_id: Uuid, device_id: Uuid, n: i64) -> Self {
        use argon2::password_hash::rand_core::{OsRng, RngCore};
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        let mut bytes = Vec::with_capacity(Self::LEN);
        bytes.extend(business_id.as_bytes());
        bytes.extend(device_id.as_bytes());
        bytes.extend(n.to_be_bytes());
        bytes.extend(secret);
        Self {
            business_id,
            device_id,
            n,
            text: B64.encode(bytes),
        }
    }

    pub fn read(text: &str) -> Option<Self> {
        let bytes: [u8; Self::LEN] = B64.decode(text).ok()?.try_into().ok()?;
        Some(Self {
            business_id: Uuid::from_slice(&bytes[..16]).ok()?,
            device_id: Uuid::from_slice(&bytes[16..32]).ok()?,
            n: i64::from_be_bytes(bytes[32..40].try_into().ok()?),
            text: text.to_owned(),
        })
    }

    fn hash(&self) -> Vec<u8> {
        Sha256::digest(self.text.as_bytes()).to_vec()
    }
}

/// Stores a new token for the device and signs an access token to go with it.
fn credentials(
    b: &Business,
    business_id: Uuid,
    register_id: Uuid,
    token: RefreshToken,
) -> Result<DeviceCredentials, Problem> {
    let expires = now_ms() + REFRESH_DAYS * DAY_MS;
    db::insert_refresh_token(&*b.db, token.device_id, token.n, &token.hash(), expires)?;
    let now = now_secs();
    Ok(DeviceCredentials {
        device_id: None,
        access_token: b.signer.sign(&Claims {
            sub: token.device_id.to_string(),
            kind: "device".into(),
            iss: b.signer.issuer().to_owned(),
            iat: now,
            exp: now + DEVICE_TOKEN_SECS,
            business_id: Some(business_id.to_string()),
            register_id: Some(register_id.to_string()),
            device_id: Some(token.device_id.to_string()),
        }),
        refresh_token: token.text,
        expires_in: DEVICE_TOKEN_SECS,
        register_code: None,
        location_id: None,
    })
}

/// Links this installation to a register of the business. A device already active on the
/// register is revoked only when the owner confirmed it.
async fn register_device(
    State(b): State<Business>,
    owner: Owner,
    ApiJson(req): ApiJson<RegisterRequest>,
) -> Result<Response, Problem> {
    let code_ok = req.register_code.as_deref().is_none_or(|c| {
        (1..=6).contains(&c.len()) && c.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    });
    if !code_ok || req.register_name.trim().is_empty() || req.app_version.trim().is_empty() {
        return Err(Problem::validation(
            "registerCode (A-Z, 0-9, up to 6), registerName and appVersion are required",
        ));
    }
    owner.of_active(req.business_id)?;
    let device_id = Uuid::now_v7();
    let now = now_ms();
    let made = transaction(&*b.db, || {
        let placed = db::ensure_register(
            &*b.db,
            req.location_id,
            req.register_id,
            req.register_name.trim(),
            req.register_code.as_deref(),
        )?
        .ok_or_else(|| Problem::validation("this business has no location yet: give locationId"))?;
        if let Some(previous) = db::active_device(&*b.db, req.register_id)? {
            if !req.replace_existing {
                return Err(problem(
                    StatusCode::CONFLICT,
                    ErrorCode::SyncRegisterInUse,
                    "Register already linked",
                ));
            }
            db::revoke_device(&*b.db, previous, now)?;
            tracing::info!(device_id = %previous, "device replaced and revoked");
        }
        db::insert_device(
            &*b.db,
            &db::NewDevice {
                device_id,
                register_id: req.register_id,
                installation_id: req.installation_id,
                app_version: req.app_version.trim(),
                os_info: req.os_info.as_deref(),
                registered_by: owner.account_id,
            },
            now,
        )?;
        let token = RefreshToken::new(req.business_id, device_id, 1);
        Ok(DeviceCredentials {
            device_id: Some(device_id),
            register_code: Some(placed.code),
            location_id: Some(placed.location_id),
            ..credentials(&b, req.business_id, req.register_id, token)?
        })
    })?;
    tracing::info!(%device_id, register_id = %req.register_id, "device registered");
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefreshRequest {
    pub refresh_token: String,
}

/// Rotation: the token is spent and a new one issued. A spent token used again revokes
/// the device (`401 SYNC_DEVICE_REVOKED`), as does a revoked device.
async fn refresh(
    State(b): State<Business>,
    ApiJson(req): ApiJson<RefreshRequest>,
) -> Result<Json<DeviceCredentials>, Problem> {
    let token = RefreshToken::read(&req.refresh_token).ok_or_else(link_again)?;
    let known = b.record()?.is_some_and(|r| r.business_id == token.business_id);
    if !known {
        return Err(link_again());
    }
    // A refusal is an outcome here, not a failure: what a reused token changes must be kept.
    transaction(&*b.db, || {
        let spent = db::spend_refresh_token(&*b.db, token.device_id, token.n, &token.hash(), now_ms())?;
        Ok::<_, Problem>(match spent {
            Rotation::Spent { register_id } => {
                let next = RefreshToken::new(token.business_id, token.device_id, token.n + 1);
                Ok(Json(credentials(&b, token.business_id, register_id, next)?))
            }
            Rotation::Reused => {
                tracing::warn!(device_id = %token.device_id, "a spent refresh token was reused; the device is revoked");
                Err(revoked())
            }
            Rotation::Revoked => Err(revoked()),
            Rotation::Expired | Rotation::Unknown => Err(link_again()),
        })
    })?
}

pub(crate) fn link_again() -> Problem {
    problem(StatusCode::UNAUTHORIZED, ErrorCode::AuthRequired, "Link again")
}

pub(crate) fn revoked() -> Problem {
    Problem::new(
        StatusCode::UNAUTHORIZED,
        ErrorCode::SyncDeviceRevoked,
        "Device disconnected",
        Some("This register was disconnected by the owner".into()),
    )
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    pub device_id: Uuid,
    pub business_id: Uuid,
    pub register_id: Uuid,
    pub register_code: String,
    pub register_name: String,
    pub app_version: String,
    pub os_info: Option<String>,
    pub status: String,
    pub registered_at: String,
    pub last_seen_at: Option<String>,
    pub revoked_at: Option<String>,
}

async fn list_devices(State(b): State<Business>, owner: Owner) -> Result<Json<Vec<DeviceDto>>, Problem> {
    let business_id = owner.business.business_id;
    Ok(Json(
        db::devices(&*b.db)?
            .into_iter()
            .map(|d| DeviceDto {
                device_id: d.device_id,
                business_id,
                register_id: d.register_id,
                register_code: d.register_code,
                register_name: d.register_name,
                app_version: d.app_version,
                os_info: d.os_info,
                status: if d.active { "active" } else { "revoked" }.to_owned(),
                registered_at: rfc3339(d.registered_at),
                last_seen_at: d.last_seen_at.map(rfc3339),
                revoked_at: d.revoked_at.map(rfc3339),
            })
            .collect(),
    ))
}

/// The owner disconnects a device.
async fn revoke(
    State(b): State<Business>,
    owner: Owner,
    ApiPath(device_id): ApiPath<Uuid>,
) -> Result<StatusCode, Problem> {
    owner.of_active(owner.business.business_id)?;
    transaction(&*b.db, || db::revoke_device(&*b.db, device_id, now_ms()))?.ok_or_else(not_found)?;
    tracing::info!(%device_id, "device revoked by the owner");
    Ok(StatusCode::NO_CONTENT)
}

// ---------- deletion ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeletionRequest {
    /// The business's name, typed again: a deletion is never one click.
    confirm_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeletionDto {
    business_id: Uuid,
    /// RFC 3339: when the data is removed; until then the owner can cancel.
    deletion_due_at: String,
}

/// E19-T10: the owner asks for the cloud business to be deleted. It disappears from use at
/// once (its tills are revoked, owner reports refuse it) and its data is removed after the
/// grace period (`POS_DELETION_GRACE_DAYS`). The tills keep their own data.
async fn request_deletion(
    State(b): State<Business>,
    owner: Owner,
    ApiPath(business_id): ApiPath<Uuid>,
    ApiJson(body): ApiJson<DeletionRequest>,
) -> Result<(StatusCode, Json<DeletionDto>), Problem> {
    owner.of_active(business_id)?;
    if body.confirm_name.trim() != owner.business.name.trim() {
        return Err(Problem::validation("confirmName must be the business's name"));
    }
    let now = now_ms();
    let due = now + i64::from(b.config.deletion_grace_days) * DAY_MS;
    // Asked for first: woken for nothing is harmless, never woken would keep the data.
    b.host.wake_at(due).await.map_err(|e| {
        tracing::error!(error = %e, "the deletion could not be scheduled");
        problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::Internal,
            "Internal error",
        )
    })?;
    if !transaction(&*b.db, || db::request_deletion(&*b.db, due, now))? {
        return Err(not_found());
    }
    let deletion_due_at = rfc3339(due);
    tracing::warn!(%business_id, due = %deletion_due_at, "cloud business deletion requested");
    Ok((
        StatusCode::ACCEPTED,
        Json(DeletionDto {
            business_id,
            deletion_due_at,
        }),
    ))
}

/// Cancels a pending deletion during the grace period. The tills were revoked: link them again.
async fn cancel_deletion(
    State(b): State<Business>,
    owner: Owner,
    ApiPath(business_id): ApiPath<Uuid>,
) -> Result<StatusCode, Problem> {
    if owner.business.business_id != business_id
        || !transaction(&*b.db, || db::cancel_deletion(&*b.db, now_ms()))?
    {
        return Err(not_found());
    }
    tracing::warn!(%business_id, "cloud business deletion cancelled");
    Ok(StatusCode::NO_CONTENT)
}

/// PRD §10.2: the tenant comes from the token. A request body that names a business or a
/// register (sync events do) must name the token's own, or the request is refused (403).
pub fn same_tenant(
    me: &DevicePrincipal,
    business_id: Option<Uuid>,
    register_id: Option<Uuid>,
) -> Result<(), Problem> {
    let business_ok = business_id.is_none_or(|b| b == me.business_id);
    let register_ok = register_id.is_none_or(|r| r == me.register_id);
    if business_ok && register_ok {
        Ok(())
    } else {
        tracing::warn!(device_id = %me.device_id, "request body names another business or register");
        Err(problem(
            StatusCode::FORBIDDEN,
            ErrorCode::PermissionDenied,
            "Not this device's business",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::RefreshToken;
    use uuid::Uuid;

    #[test]
    fn a_refresh_token_says_whose_it_is_and_is_never_the_same_twice() {
        let (business, device) = (Uuid::now_v7(), Uuid::now_v7());
        let a = RefreshToken::new(business, device, 7);
        let back = RefreshToken::read(&a.text).unwrap();
        assert_eq!((back.business_id, back.device_id, back.n), (business, device, 7));
        assert_eq!(back.hash(), a.hash());
        assert_ne!(RefreshToken::new(business, device, 7).text, a.text);
        for bad in ["", "x", &a.text[1..], &format!("{}A", a.text)] {
            assert!(RefreshToken::read(bad).is_none(), "{bad}");
        }
    }
}
