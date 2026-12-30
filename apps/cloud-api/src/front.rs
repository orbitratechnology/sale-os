//! The edge of the API: health, the version policy, sign-in, and handing every other request
//! to the business it is about. A token's signature is checked here, before any business is
//! opened; what the caller may do there is the business's own decision.

use crate::auth::UserPrincipal;
use crate::auth::identity::{IdentityProvider, PasswordIdentity};
use crate::auth::jwt::TokenSigner;
use crate::auth::sign_in::SignIn;
use crate::business::{DeviceToken, not_found, problem};
use crate::devices::{BusinessDto, DeviceDto, NewBusinessRequest, RefreshRequest, RegisterRequest};
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::{Config, Problem};
use axum::body::{Body, Bytes};
use axum::extract::{FromRef, FromRequest, FromRequestParts, OriginalUri, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pos_cloud_db::{Shared, directory, now_ms};
use pos_domain::{Currency, ErrorCode, Money, NumberFormat};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

/// Reaches a business: the same id is always the same database.
#[async_trait::async_trait]
pub trait Businesses: Send + Sync {
    async fn call(&self, business_id: Uuid, req: Request) -> Result<Response, String>;
}

/// What the host put on a request for itself; [`Businesses::call`] finds it there again.
#[derive(Clone)]
pub struct HostNote(pub Arc<dyn std::any::Any + Send + Sync>);

/// Shared request state.
#[derive(Clone)]
pub struct Front {
    pub config: Arc<Config>,
    pub signer: Arc<TokenSigner>,
    pub directory: Arc<dyn Shared>,
    pub identity: Arc<dyn IdentityProvider>,
    pub(crate) sign_in: Arc<dyn SignIn>,
    businesses: Arc<dyn Businesses>,
}

impl FromRef<Front> for Arc<TokenSigner> {
    fn from_ref(f: &Front) -> Self {
        f.signer.clone()
    }
}

impl Front {
    pub fn new(
        config: Arc<Config>,
        directory: Arc<dyn Shared>,
        sign_in: Arc<dyn SignIn>,
        businesses: Arc<dyn Businesses>,
    ) -> Self {
        Self {
            signer: Arc::new(TokenSigner::from_seed(
                &config.jwt_signing_key,
                &config.jwt_issuer,
            )),
            identity: Arc::new(PasswordIdentity {
                directory: directory.clone(),
                sign_in: sign_in.clone(),
            }),
            config,
            directory,
            sign_in,
            businesses,
        }
    }

    /// The API. Debug-only routes are mounted only when enabled in config.
    pub fn router(&self) -> Router {
        let mut v1 = Router::new()
            .route("/health", get(health))
            .route("/version-policy", get(version_policy));
        if self.config.debug_routes {
            v1 = v1.route("/_debug/money-add", post(debug_money_add));
        }
        // E19-T09: every route but health and the version policy itself refuses an app below
        // the minimum.
        let gated = Router::new()
            .merge(crate::auth::routes())
            .route("/auth/device/refresh", post(refresh))
            .route("/businesses", post(create_business).get(list_businesses))
            .route(
                "/businesses/{business_id}/deletion",
                post(by_path).delete(by_path),
            )
            .route("/devices/register", post(register_device))
            .route("/devices", get(list_devices))
            .route("/devices/{device_id}/revoke", post(revoke))
            .route("/sync/events", post(by_device))
            .route("/sync/ack", get(by_device))
            .route("/sync/changes", get(by_device))
            .route("/sync/bootstrap", get(by_device))
            .route("/sync/replay", get(by_device))
            .route("/catalog/products", post(save_product).get(by_query))
            .route("/stock/below-zero", get(by_query))
            .route("/reports/sales", get(by_either))
            .route("/backups", post(by_device).get(by_either))
            .route("/backups/{backup_id}/pieces/{n}", get(by_either).put(by_device))
            .route_layer(axum::middleware::from_fn_with_state(self.clone(), version_gate));
        Router::new()
            .nest("/v1", v1.merge(gated))
            .with_state(self.clone())
    }

    /// The business's answer to `req`.
    async fn hand_to(&self, business_id: Uuid, req: Request) -> Response {
        // As it arrived: routing has taken `/v1` off the address and left notes of its own.
        let (mut parts, body) = req.into_parts();
        if let Some(OriginalUri(uri)) = parts.extensions.remove() {
            parts.uri = uri;
        }
        let note = parts.extensions.remove::<HostNote>();
        parts.extensions.clear();
        if let Some(note) = note {
            parts.extensions.insert(note);
        }
        let req = Request::from_parts(parts, body);
        match self.businesses.call(business_id, req).await {
            Ok(answer) => answer,
            Err(e) => {
                tracing::error!(error = %e, %business_id, "a business did not answer");
                let mut res = problem(StatusCode::SERVICE_UNAVAILABLE, ErrorCode::Internal, "Try again")
                    .into_response();
                res.headers_mut()
                    .insert(header::RETRY_AFTER, header::HeaderValue::from_static("30"));
                res
            }
        }
    }

    /// Every business of an owner's answer to the same request, as one list.
    async fn gather<T: DeserializeOwned>(&self, owner: Uuid, req: Request) -> Result<Vec<T>, Response> {
        let (parts, _) = req.into_parts();
        let mine = directory::businesses_of(&*self.directory, owner)
            .await
            .map_err(|e| Problem::from(e).into_response())?;
        let mut all = Vec::new();
        for id in mine {
            let res = self
                .hand_to(id, Request::from_parts(parts.clone(), Body::empty()))
                .await;
            match res.status() {
                StatusCode::OK => {
                    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await;
                    let some: Vec<T> = bytes
                        .map_err(|e| e.to_string())
                        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
                        .map_err(|e| {
                            tracing::error!(error = %e, business_id = %id, "an unreadable answer");
                            problem(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                ErrorCode::Internal,
                                "Internal error",
                            )
                            .into_response()
                        })?;
                    all.extend(some);
                }
                // Claimed, but never created: its owner has not tried again yet.
                StatusCode::NOT_FOUND => {}
                _ => return Err(res),
            }
        }
        Ok(all)
    }
}

/// The body as `T`, refused as the business itself would refuse it, and the request with its
/// body still in it.
async fn peek<T: DeserializeOwned>(req: Request) -> Result<(T, Request), Problem> {
    let (parts, body) = req.into_parts();
    let bytes = Bytes::from_request(Request::from_parts(parts.clone(), body), &())
        .await
        .map_err(|e| Problem::new(e.status(), ErrorCode::ValidationFailed, "Request too large", None))?;
    let whole = || Request::from_parts(parts.clone(), Body::from(bytes.clone()));
    let ApiJson(value) = ApiJson::<T>::from_request(whole(), &()).await?;
    Ok((value, whole()))
}

// ---------- to one business ----------

/// A linked register: its token names the business.
async fn by_device(State(front): State<Front>, token: DeviceToken, req: Request) -> Response {
    front.hand_to(token.business_id, req).await
}

/// An owner, about the business in the path.
async fn by_path(
    State(front): State<Front>,
    _: UserPrincipal,
    ApiPath(business_id): ApiPath<Uuid>,
    req: Request,
) -> Response {
    front.hand_to(business_id, req).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    business_id: Uuid,
}

/// An owner, about the business in the query.
async fn by_query(
    State(front): State<Front>,
    _: UserPrincipal,
    ApiQuery(named): ApiQuery<Named>,
    req: Request,
) -> Response {
    front.hand_to(named.business_id, req).await
}

async fn save_product(
    State(front): State<Front>,
    _: UserPrincipal,
    req: Request,
) -> Result<Response, Problem> {
    let (named, req) = peek::<crate::catalog::SaveProduct>(req).await?;
    Ok(front.hand_to(named.business_id, req).await)
}

async fn register_device(
    State(front): State<Front>,
    _: UserPrincipal,
    req: Request,
) -> Result<Response, Problem> {
    let (named, req) = peek::<RegisterRequest>(req).await?;
    Ok(front.hand_to(named.business_id, req).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MayName {
    business_id: Option<Uuid>,
}

/// A linked register about its own business, or an owner about the one in the query.
async fn by_either(State(front): State<Front>, req: Request) -> Result<Response, Problem> {
    let (mut parts, body) = req.into_parts();
    let business_id = match DeviceToken::from_request_parts(&mut parts, &front).await {
        Ok(token) => token.business_id,
        Err(required) => {
            if UserPrincipal::from_request_parts(&mut parts, &front)
                .await
                .is_err()
            {
                return Err(required);
            }
            let ApiQuery(named) = ApiQuery::<MayName>::from_request_parts(&mut parts, &front).await?;
            named
                .business_id
                .ok_or_else(|| Problem::validation("businessId is required"))?
        }
    };
    Ok(front.hand_to(business_id, Request::from_parts(parts, body)).await)
}

/// A device's refresh token names its business, which alone can tell whether it is real. An id
/// that is no business's opens an empty database, and leaves it empty.
async fn refresh(State(front): State<Front>, req: Request) -> Result<Response, Problem> {
    let (asked, req) = peek::<RefreshRequest>(req).await?;
    match crate::devices::RefreshToken::read(&asked.refresh_token) {
        Some(token) => Ok(front.hand_to(token.business_id, req).await),
        None => Err(crate::devices::link_again()),
    }
}

// ---------- to every business of an owner ----------

/// Creates the cloud business for a till's workspace (its id is the till's own, ADR-005).
/// The same owner sending the same id again gets it back (200); another account's id: 409.
///
/// The id is claimed in the directory first. If the business then does not answer, sending the
/// request again finishes it.
async fn create_business(
    State(front): State<Front>,
    user: UserPrincipal,
    req: Request,
) -> Result<Response, Problem> {
    let (asked, req) = peek::<NewBusinessRequest>(req).await?;
    asked.check()?;
    if !directory::claim_business(&*front.directory, asked.business_id, user.account_id, now_ms()).await? {
        return Err(problem(
            StatusCode::CONFLICT,
            ErrorCode::SyncBusinessIdTaken,
            "Business ID taken",
        ));
    }
    Ok(front.hand_to(asked.business_id, req).await)
}

/// The businesses the owner has (the "join existing" path, D-10).
async fn list_businesses(State(front): State<Front>, user: UserPrincipal, req: Request) -> Response {
    match front.gather::<BusinessDto>(user.account_id, req).await {
        Ok(mut all) => {
            all.sort_by(|a, b| a.name.cmp(&b.name));
            Json(all).into_response()
        }
        Err(refused) => refused,
    }
}

async fn list_devices(State(front): State<Front>, user: UserPrincipal, req: Request) -> Response {
    match front.gather::<DeviceDto>(user.account_id, req).await {
        Ok(mut all) => {
            all.sort_by(|a, b| a.registered_at.cmp(&b.registered_at));
            Json(all).into_response()
        }
        Err(refused) => refused,
    }
}

/// The owner disconnects a device, of whichever business. Another owner's: 404, as if it did
/// not exist.
async fn revoke(
    State(front): State<Front>,
    user: UserPrincipal,
    ApiPath(_): ApiPath<Uuid>,
    req: Request,
) -> Result<Response, Problem> {
    let (parts, _) = req.into_parts();
    for id in directory::businesses_of(&*front.directory, user.account_id).await? {
        let res = front
            .hand_to(id, Request::from_parts(parts.clone(), Body::empty()))
            .await;
        if res.status() != StatusCode::NOT_FOUND {
            return Ok(res);
        }
    }
    Err(not_found())
}

/// `major.minor.patch` (a pre-release or build suffix is ignored), or `None`.
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// PRD §10.1: a desktop that sends `x-app-version` below `POS_MIN_APP_VERSION` (or one that
/// cannot be read) gets `426 SYNC_UPGRADE_REQUIRED` with `details.minVersion`. It keeps
/// selling locally and pushes after its update. Requests without the header (the owner's
/// tools) are not desktop builds and pass.
async fn version_gate(
    axum::extract::State(state): axum::extract::State<Front>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Some(sent) = req.headers().get("x-app-version") else {
        return next.run(req).await;
    };
    let min = &state.config.min_app_version;
    let ok = match (sent.to_str().ok().and_then(version), version(min)) {
        (Some(have), Some(need)) => have >= need,
        // A minimum that cannot be read is a deployment error: do not lock every till out.
        (_, None) => true,
        (None, Some(_)) => false,
    };
    if ok {
        return next.run(req).await;
    }
    let mut p = crate::problem::Problem::new(
        axum::http::StatusCode::UPGRADE_REQUIRED,
        pos_domain::ErrorCode::SyncUpgradeRequired,
        "Update required",
        Some(format!(
            "this app is older than the oldest the cloud accepts ({min})"
        )),
    );
    p.details = Some(serde_json::json!({ "minVersion": min }));
    p.into_response()
}

#[cfg(test)]
mod version_tests {
    use super::version;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(version("0.10.2"), Some((0, 10, 2)));
        assert_eq!(version("1.2.3-pilot.4"), Some((1, 2, 3)));
        assert!(version("0.9.9") < version("0.10.0"));
        assert_eq!(version("1.2"), None);
        assert_eq!(version("1.2.x"), None);
        assert_eq!(version("1.2.3.4"), None);
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    /// `ok` | `unavailable`
    pub database: String,
}

async fn health(State(front): State<Front>) -> impl IntoResponse {
    let up = directory::ping(&*front.directory)
        .await
        .inspect_err(|e| tracing::warn!(error = %e, "the directory does not answer"))
        .is_ok();
    let (code, status, database) = if up {
        (StatusCode::OK, "ok", "ok")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "degraded", "unavailable")
    };
    (
        code,
        Json(HealthResponse {
            status: status.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            database: database.to_owned(),
        }),
    )
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionPolicy {
    pub min_supported: String,
    pub latest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_url: Option<String>,
}

async fn version_policy(State(front): State<Front>) -> Json<VersionPolicy> {
    Json(VersionPolicy {
        min_supported: front.config.min_app_version.clone(),
        latest: front.config.latest_app_version.clone(),
        update_url: front.config.update_url.clone(),
    })
}

/// Stage 0 proof that the cloud reuses the exact domain crate the desktop uses (E16-T01).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoneyAddRequest {
    a_minor: String,
    b_minor: String,
    currency: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoneyAddResponse {
    pub sum_minor: String,
    pub formatted: String,
}

async fn debug_money_add(ApiJson(req): ApiJson<MoneyAddRequest>) -> Result<Json<MoneyAddResponse>, Problem> {
    let currency = Currency::from_iso(&req.currency).map_err(|e| Problem::validation(e.to_string()))?;
    let parse = |s: &str| {
        s.parse::<i64>()
            .map(Money::from_minor)
            .map_err(|_| Problem::validation(format!("not minor units: {s:?}")))
    };
    let sum = parse(&req.a_minor)?
        .checked_add(parse(&req.b_minor)?)
        .map_err(|e| Problem::validation(e.to_string()))?;
    Ok(Json(MoneyAddResponse {
        sum_minor: sum.minor().to_string(),
        formatted: currency.format(sum, NumberFormat::EN_US),
    }))
}
