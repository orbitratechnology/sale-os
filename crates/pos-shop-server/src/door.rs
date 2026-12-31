//! The main till's door to the shop's network: TLS with its own certificate, a few connections at a time,
//! and only what a till that joined may ask.

use crate::{Inner, Refused, ShopError, Shown, ports};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use cloud_api::Problem;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use pos_domain::ErrorCode;
use pos_sync::shop::{Hello, JoinRequest, PORT};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tower::ServiceExt;

/// Connections at a time: more than any shop has tills.
const MOST: usize = 64;
/// How long someone may take to say who they are, and then what they want.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a till that joined may ask, as the cloud's API names it.
const TILLS: [(&str, &str); 6] = [
    ("POST", "/v1/sync/events"),
    ("GET", "/v1/sync/ack"),
    ("GET", "/v1/sync/changes"),
    ("GET", "/v1/sync/bootstrap"),
    ("GET", "/v1/sync/replay"),
    ("GET", "/v1/reports/sales"),
];

fn problem(status: StatusCode, code: ErrorCode, title: &str) -> Response {
    Problem::new(status, code, title, None).into_response()
}

fn wrong(e: &ShopError) -> Response {
    tracing::error!(error = %e, "the main till could not answer");
    problem(
        StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::Internal,
        "Internal error",
    )
}

async fn hello() -> Json<Hello> {
    Json(Hello { sale_os: 1 })
}

async fn join(State(me): State<Arc<Inner>>, body: Bytes) -> Response {
    let Ok(asked) = serde_json::from_slice::<JoinRequest>(&body) else {
        return Problem::validation("not a request to join").into_response();
    };
    match me.join(&asked) {
        Ok(joined) => (StatusCode::CREATED, Json(joined)).into_response(),
        // Not which of the two: whoever guesses learns nothing.
        Err(Refused::Code) => problem(
            StatusCode::FORBIDDEN,
            ErrorCode::AuthCredentialsInvalid,
            "The code is wrong, was used, or is too old",
        ),
        Err(Refused::Itself) => problem(
            StatusCode::CONFLICT,
            ErrorCode::SyncRegisterInUse,
            "This is a copy of the main till",
        ),
        Err(Refused::Failed(e)) => wrong(&e),
    }
}

/// Answers as the cloud's `POST /v1/auth/device/refresh` does. The pass stays the same: a main till that
/// comes back from a backup must still know it.
async fn token(State(me): State<Arc<Inner>>, body: Bytes) -> Response {
    let asked: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(pass) = asked["refreshToken"].as_str() else {
        return Problem::validation("refreshToken is required").into_response();
    };
    match me.show(pass) {
        Ok(Shown::Token(token, epoch)) => Json(serde_json::json!({
            "accessToken": token,
            "refreshToken": pass,
            "expiresIn": crate::TOKEN_SECS,
            "epoch": epoch,
        }))
        .into_response(),
        Ok(Shown::Away) => problem(
            StatusCode::UNAUTHORIZED,
            ErrorCode::SyncDeviceRevoked,
            "This till is no longer of the shop",
        ),
        Ok(Shown::Unknown) => problem(StatusCode::UNAUTHORIZED, ErrorCode::AuthRequired, "Join again"),
        Err(e) => wrong(&e),
    }
}

/// A till gives its place back: who shows its pass is that till.
async fn leave(State(me): State<Arc<Inner>>, body: Bytes) -> Response {
    let asked: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    match me.gives_back(asked["refreshToken"].as_str().unwrap_or_default()) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => wrong(&e),
    }
}

/// The cloud's API, for what a till may ask; it checks the till's token itself.
async fn ask(State(me): State<Arc<Inner>>, req: Request) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path());
    let may = TILLS
        .iter()
        .any(|(m, p)| *p == path && (method.as_str() == *m || *m == "GET" && method == Method::HEAD));
    if !may {
        return problem(StatusCode::NOT_FOUND, ErrorCode::NotFound, "Not found");
    }
    match me.cloud.router().oneshot(req).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    }
}

fn router(me: Arc<Inner>) -> Router {
    Router::new()
        .route("/shop/hello", get(hello))
        .route("/shop/join", post(join).layer(DefaultBodyLimit::max(16 * 1024)))
        .route("/shop/leave", post(leave).layer(DefaultBodyLimit::max(16 * 1024)))
        .route(
            "/v1/auth/device/refresh",
            post(token).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .fallback(ask)
        .with_state(me)
}

/// Listens on the network, and serves until the task is stopped. Answers with the port.
pub async fn open(
    me: Arc<Inner>,
    alone: bool,
    before: Option<u16>,
) -> Result<(u16, tokio::task::AbortHandle), ShopError> {
    let failed = |e: String| ShopError::Failed(e);
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let key = PrivateKeyDer::try_from(me.identity.private_key.clone()).map_err(|e| failed(e.to_owned()))?;
    let mut tls = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| failed(e.to_string()))?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(me.identity.certificate.clone())], key)
        .map_err(|e| failed(e.to_string()))?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tls = TlsAcceptor::from(Arc::new(tls));

    let listener = if alone {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(ShopError::Network)?
    } else {
        let first = before.filter(|p| ports().any(|q| q == *p)).unwrap_or(PORT);
        let mut last = None;
        let mut found = None;
        for port in std::iter::once(first).chain(ports().filter(|p| *p != first)) {
            // An app that starts itself again holds its door a moment longer.
            let mut tries = if port == first { 20 } else { 1 };
            while found.is_none() && tries > 0 {
                match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
                    Ok(l) => found = Some(l),
                    Err(e) => {
                        last = Some(e);
                        tries -= 1;
                        if tries > 0 {
                            tokio::time::sleep(Duration::from_millis(150)).await;
                        }
                    }
                }
            }
            if found.is_some() {
                break;
            }
        }
        match (found, last) {
            (Some(l), _) => l,
            (None, Some(e)) => return Err(ShopError::Network(e)),
            (None, None) => return Err(failed("no port".into())),
        }
    };
    let port = listener.local_addr().map_err(ShopError::Network)?.port();
    let app = router(me);
    let room = Arc::new(Semaphore::new(MOST));
    let serving = tokio::spawn(async move {
        // They end with this task: a till that kept its connection would go on writing into files that
        // the main till has opened anew.
        let mut connections = tokio::task::JoinSet::new();
        loop {
            while connections.try_join_next().is_some() {}
            // Someone who keeps connections open and says nothing takes no more than their share.
            let Ok(place) = room.clone().acquire_owned().await else {
                return;
            };
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(e) => {
                    tracing::debug!(error = %e, "a connection failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let (tls, app) = (tls.clone(), app.clone());
            connections.spawn(async move {
                let _place = place;
                let _ = stream.set_nodelay(true);
                let Ok(Ok(stream)) = tokio::time::timeout(PATIENCE, tls.accept(stream)).await else {
                    return;
                };
                let done = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(PATIENCE * 9)
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(app))
                    .await;
                if let Err(e) = done {
                    tracing::debug!(error = %e, "a connection ended");
                }
            });
        }
    });
    Ok((port, serving.abort_handle()))
}
