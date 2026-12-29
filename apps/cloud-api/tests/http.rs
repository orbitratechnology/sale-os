//! E16-T01 acceptance: the API answers health, reuses `pos-domain`, and says so when what it
//! relies on does not answer.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use cloud_api::Config;
use cloud_api::auth::jwt::Claims;
use cloud_api::local::Cloud;
use common::down;
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn call(front: axum::Router, req: Request<Body>) -> (StatusCode, serde_json::Value, String) {
    let res = front.oneshot(req).await.unwrap();
    let status = res.status();
    let ctype = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        ctype,
    )
}

fn state(config: Config) -> axum::Router {
    Cloud::in_memory(config).unwrap().router()
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn health() {
    let (status, body, _) = call(state(Config::for_tests()), get("/v1/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["database"], "ok");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn health_reports_an_unavailable_database_as_503() {
    let (status, body, _) = call(down().router(), get("/v1/health")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["database"], "unavailable");
}

#[tokio::test]
async fn a_business_that_does_not_answer_is_asked_again_later() {
    let front = down();
    let now = pos_cloud_db::now_ms() / 1000;
    let id = || Some(uuid::Uuid::now_v7().to_string());
    let token = front.signer.sign(&Claims {
        sub: "a till".into(),
        kind: "device".into(),
        iss: front.signer.issuer().to_owned(),
        iat: now,
        exp: now + 60,
        business_id: id(),
        register_id: id(),
        device_id: id(),
    });
    let req = Request::get("/v1/sync/ack")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = front.router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "30");
}

#[tokio::test]
async fn nobody_signs_in_while_attempts_cannot_be_counted() {
    let req = post_json(
        "/v1/auth/login",
        serde_json::json!({"email": "a@example.com", "password": "correct horse battery"}),
    );
    let (status, body, _) = call(down().router(), req).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["code"], "INTERNAL");
}

#[tokio::test]
async fn version_policy() {
    let (status, body, _) = call(state(Config::for_tests()), get("/v1/version-policy")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["minSupported"], "0.1.0");
    assert!(body.get("updateUrl").is_none());
}

#[tokio::test]
async fn debug_route_uses_the_shared_domain_crate() {
    let req = post_json(
        "/v1/_debug/money-add",
        serde_json::json!({"aMinor": "1999", "bMinor": "1", "currency": "USD"}),
    );
    let (status, body, _) = call(state(Config::for_tests()), req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["sumMinor"], "2000");
    assert_eq!(body["formatted"], "20.00");
}

#[tokio::test]
async fn debug_route_errors_are_problem_json_with_code() {
    let req = post_json(
        "/v1/_debug/money-add",
        serde_json::json!({"aMinor": "1", "bMinor": "1", "currency": "usd"}),
    );
    let (status, body, ctype) = call(state(Config::for_tests()), req).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(ctype, "application/problem+json");
    assert_eq!(body["code"], "VALIDATION_FAILED");
    assert_eq!(body["type"], "https://errors.sale-os.dev/VALIDATION_FAILED");
}

#[tokio::test]
async fn debug_routes_absent_unless_enabled() {
    let mut cfg = Config::for_tests();
    cfg.debug_routes = false;
    let req = post_json(
        "/v1/_debug/money-add",
        serde_json::json!({"aMinor": "1", "bMinor": "1", "currency": "USD"}),
    );
    let (status, _, _) = call(state(cfg), req).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
