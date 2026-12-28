use super::identity::{IdentityError, desk_for};
use super::jwt::{Claims, TokenSigner};
use super::sign_in::{Answer, Ask};
use super::{USER_TOKEN_SECS, now_secs};
use crate::extract::ApiJson;
use crate::{Front, Problem};
use axum::extract::{FromRef, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use pos_domain::ErrorCode;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub fn routes() -> Router<Front> {
    Router::new()
        .route("/auth/signup", post(signup))
        .route("/auth/login", post(login))
}

#[derive(Deserialize)]
struct Credentials {
    email: String,
    password: String,
}

// Never derive Debug for anything holding a password or token: it could reach a log.

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SignupResponse {
    pub account_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub user_access_token: String,
    pub expires_in: i64,
}

/// The client's address: the connection's, or what the platform says it is.
struct ClientIp(String);

impl FromRequestParts<Front> for ClientIp {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, state: &Front) -> Result<Self, Self::Rejection> {
        let forwarded = state
            .config
            .address_header
            .and_then(|name| parts.headers.get(name))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().to_owned());
        Ok(ClientIp(
            forwarded
                .or_else(|| connected(parts))
                .unwrap_or_else(|| "unknown".into()),
        ))
    }
}

/// Who opened the connection, where this process has one: a Worker does not.
#[cfg(feature = "local")]
fn connected(parts: &Parts) -> Option<String> {
    use axum::extract::ConnectInfo;
    let from = parts.extensions.get::<ConnectInfo<std::net::SocketAddr>>()?;
    Some(from.0.ip().to_string())
}

#[cfg(not(feature = "local"))]
fn connected(_: &Parts) -> Option<String> {
    None
}

fn limited(wait_ms: i64) -> Response {
    let secs = (wait_ms / 1000).max(1);
    let mut res = Problem::new(
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::AuthRateLimited,
        "Too many attempts",
        Some(format!("try again in {} seconds", secs)),
    )
    .into_response();
    if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// Counts an attempt at `desk`; what to answer when it may not go on.
async fn counted(state: &Front, desk: &str, key: String) -> Result<(), Response> {
    match state.sign_in.ask(desk, Ask::Attempt { key }).await {
        Ok(Answer::Attempt { wait_ms: None }) => Ok(()),
        Ok(Answer::Attempt { wait_ms: Some(ms) }) => Err(limited(ms)),
        // Not counted: let no one in rather than let anyone try for ever.
        Ok(_) => Err(identity_error(IdentityError::Store("no count came back".into()))),
        Err(e) => Err(identity_error(IdentityError::Store(e))),
    }
}

fn identity_error(e: IdentityError) -> Response {
    match e {
        IdentityError::InvalidCredentials => Problem::new(
            StatusCode::UNAUTHORIZED,
            ErrorCode::AuthCredentialsInvalid,
            "Sign-in failed",
            Some("the email or the password is wrong".into()),
        )
        .into_response(),
        IdentityError::EmailTaken => Problem::new(
            StatusCode::CONFLICT,
            ErrorCode::AuthEmailTaken,
            "Email already registered",
            None,
        )
        .into_response(),
        IdentityError::Invalid(why) => Problem::validation(why).into_response(),
        IdentityError::Store(e) => {
            tracing::error!(error = %e, "identity store failed");
            Problem::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                "Internal error",
                None,
            )
            .into_response()
        }
    }
}

async fn signup(State(state): State<Front>, ip: ClientIp, ApiJson(c): ApiJson<Credentials>) -> Response {
    let desk = format!("ip:{}", ip.0);
    if let Err(refused) = counted(&state, &desk, format!("signup-ip:{}", ip.0)).await {
        return refused;
    }
    match state.identity.signup(&c.email, &c.password).await {
        Ok(id) => {
            tracing::info!(account_id = %id, "account created");
            (
                StatusCode::CREATED,
                Json(SignupResponse {
                    account_id: id.to_string(),
                }),
            )
                .into_response()
        }
        Err(e) => identity_error(e),
    }
}

async fn login(State(state): State<Front>, ip: ClientIp, ApiJson(c): ApiJson<Credentials>) -> Response {
    // The address first: one that is blocked cannot use up an owner's own attempts.
    let desk = format!("ip:{}", ip.0);
    if let Err(refused) = counted(&state, &desk, format!("login-ip:{}", ip.0)).await {
        return refused;
    }
    let desk = desk_for(&c.email);
    if let Err(refused) = counted(&state, &desk, format!("login-{desk}")).await {
        return refused;
    }
    match state.identity.login(&c.email, &c.password).await {
        Ok(id) => {
            let now = now_secs();
            let token = state.signer.sign(&Claims {
                sub: id.to_string(),
                kind: "user".into(),
                iss: state.signer.issuer().to_owned(),
                iat: now,
                exp: now + USER_TOKEN_SECS,
                business_id: None,
                register_id: None,
                device_id: None,
            });
            tracing::info!(account_id = %id, "owner signed in");
            Json(LoginResponse {
                user_access_token: token,
                expires_in: USER_TOKEN_SECS,
            })
            .into_response()
        }
        Err(e) => identity_error(e),
    }
}

/// An owner signed in to the cloud (`Authorization: Bearer <user token>`).
#[derive(Clone, Debug)]
pub struct UserPrincipal {
    pub account_id: uuid::Uuid,
}

/// The bearer token of a request.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

impl<S> FromRequestParts<S> for UserPrincipal
where
    S: Send + Sync,
    Arc<TokenSigner>: FromRef<S>,
{
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let signer = Arc::<TokenSigner>::from_ref(state);
        bearer(&parts.headers)
            .and_then(|token| signer.verify(token, "user", now_secs()).ok())
            .and_then(|claims| claims.sub.parse().ok())
            .map(|account_id| UserPrincipal { account_id })
            .ok_or_else(|| {
                Problem::new(
                    StatusCode::UNAUTHORIZED,
                    ErrorCode::AuthRequired,
                    "Sign in required",
                    None,
                )
            })
    }
}
