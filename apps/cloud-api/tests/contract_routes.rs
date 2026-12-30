//! E16-T06: every route against the contract. For each operation in
//! `contracts/openapi/pos-cloud.v1.yaml`, real requests (a success and typical errors) go
//! through the router, and each response must have a status the operation declares (or its
//! `default`), the declared content type, and a body matching that response's schema. A
//! route added to the contract without a case here fails the test. Every response example
//! must match its own schema too. The checks that need no
//! business are in `contract.rs`.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use cloud_api::local::Cloud;
use common::contract::{Answer, Contract, send};
use common::{end_of_day, fact_appliers, new_backup, product_payload, sha256, state_with, tenant};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

async fn ask(s: &Cloud, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Answer {
    let mut r = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        r = r.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let r = match body {
        // Bytes, which this test writes as text.
        Some(Value::String(b)) => r.body(b.into()),
        Some(b) => r
            .header(header::CONTENT_TYPE, "application/json")
            .body(b.to_string().into()),
        None => r.body(Body::empty()),
    };
    send(s, r.unwrap()).await
}

#[tokio::test]
async fn every_route_answers_as_the_contract_says() {
    let s = state_with(fact_appliers());
    let contract = Contract::load();
    let t = tenant(&s, "Contract").await;
    let other = tenant(&s, "Other").await;
    let day = end_of_day(&t);
    let product = Uuid::now_v7();
    let email = format!("contract-{}@example.com", Uuid::now_v7().simple());
    let creds = json!({"email": email, "password": "correct horse battery staple"});
    let biz = t.business;
    // E19-T10: a business of its own (the others are renamed by the cases' pushes).
    let gone = tenant(&s, "Gone").await;
    let gone_user = Some(gone.user_token.clone());
    let new_business = Uuid::now_v7();
    let backup = sha256(b"a till");

    // (operation, method, uri, token, body, expected status). Order matters where one call
    // sets up the next; revocation and refresh rotation come last.
    type Case<'a> = (&'a str, Method, String, Option<String>, Option<Value>, u16);
    let user = Some(t.user_token.clone());
    let device = Some(t.device_token.clone());
    let cases: Vec<Case> = vec![
        (
            "GET /v1/health",
            Method::GET,
            "/v1/health".into(),
            None,
            None,
            200,
        ),
        (
            "GET /v1/version-policy",
            Method::GET,
            "/v1/version-policy".into(),
            None,
            None,
            200,
        ),
        (
            "POST /v1/auth/signup",
            Method::POST,
            "/v1/auth/signup".into(),
            None,
            Some(creds.clone()),
            201,
        ),
        (
            "POST /v1/auth/signup",
            Method::POST,
            "/v1/auth/signup".into(),
            None,
            Some(json!({"email": "not-an-email", "password": "correct horse battery staple"})),
            422,
        ),
        (
            "POST /v1/auth/login",
            Method::POST,
            "/v1/auth/login".into(),
            None,
            Some(creds.clone()),
            200,
        ),
        (
            "POST /v1/auth/login",
            Method::POST,
            "/v1/auth/login".into(),
            None,
            Some(json!({"email": email, "password": "wrong horse battery staple"})),
            401,
        ),
        (
            "POST /v1/businesses",
            Method::POST,
            "/v1/businesses".into(),
            user.clone(),
            Some(
                json!({"businessId": new_business, "name": "Contract Two", "countryCode": "GB",
                     "timezone": "Europe/London", "currencyCode": "GBP", "currencyExponent": 2,
                     "pricesIncludeTax": true}),
            ),
            201,
        ),
        (
            "POST /v1/businesses",
            Method::POST,
            "/v1/businesses".into(),
            user.clone(),
            Some(
                json!({"businessId": other.business, "name": "Takeover", "countryCode": "GB",
                     "timezone": "Europe/London", "currencyCode": "GBP", "currencyExponent": 2,
                     "pricesIncludeTax": true}),
            ),
            409,
        ),
        (
            "GET /v1/businesses",
            Method::GET,
            "/v1/businesses".into(),
            user.clone(),
            None,
            200,
        ),
        (
            "POST /v1/devices/register",
            Method::POST,
            "/v1/devices/register".into(),
            user.clone(),
            Some(
                json!({"businessId": biz, "registerId": Uuid::now_v7(), "registerName": "Till 9",
                     "registerCode": "R09", "locationId": t.location, "locationName": "Main",
                     "installationId": Uuid::now_v7(), "appVersion": "0.1.0", "osInfo": null}),
            ),
            201,
        ),
        (
            "POST /v1/devices/register",
            Method::POST,
            "/v1/devices/register".into(),
            user.clone(),
            Some(
                json!({"businessId": biz, "registerId": t.register, "registerName": "Till 1",
                     "registerCode": "R01", "locationId": t.location, "locationName": "Main",
                     "installationId": Uuid::now_v7(), "appVersion": "0.1.0", "osInfo": null}),
            ),
            409,
        ),
        (
            "GET /v1/devices",
            Method::GET,
            "/v1/devices".into(),
            user.clone(),
            None,
            200,
        ),
        (
            "POST /v1/sync/events",
            Method::POST,
            "/v1/sync/events".into(),
            device.clone(),
            Some(json!({"registerId": t.register, "events": day})),
            200,
        ),
        (
            "POST /v1/sync/events",
            Method::POST,
            "/v1/sync/events".into(),
            device.clone(),
            Some(json!({"registerId": other.register, "events": []})),
            403,
        ),
        (
            "GET /v1/sync/ack",
            Method::GET,
            "/v1/sync/ack".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/sync/changes",
            Method::GET,
            "/v1/sync/changes?limit=5&unsent=0".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/sync/changes",
            Method::GET,
            "/v1/sync/changes?cursor=nonsense".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "GET /v1/sync/changes",
            Method::GET,
            "/v1/sync/changes?limit=5000".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "GET /v1/sync/changes",
            Method::GET,
            "/v1/sync/changes?limit=lots".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "GET /v1/sync/changes",
            Method::GET,
            "/v1/sync/changes?cursor=".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "POST /v1/businesses",
            Method::POST,
            "/v1/businesses".into(),
            user.clone(),
            Some(
                json!({"businessId": Uuid::now_v7(), "name": "Nowhere", "countryCode": "GB",
                        "timezone": "Not/A_Zone", "currencyCode": "GBP", "currencyExponent": 2,
                        "pricesIncludeTax": true}),
            ),
            422,
        ),
        // No body, so no content type: refused as a problem, not plain text.
        (
            "POST /v1/auth/login",
            Method::POST,
            "/v1/auth/login".into(),
            None,
            None,
            415,
        ),
        (
            "GET /v1/sync/replay",
            Method::GET,
            "/v1/sync/replay?after=0&limit=5".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/sync/replay",
            Method::GET,
            "/v1/sync/replay?after=-1".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "GET /v1/sync/bootstrap",
            Method::GET,
            "/v1/sync/bootstrap?size=50".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/sync/bootstrap",
            Method::GET,
            "/v1/sync/bootstrap?page=nonsense".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "POST /v1/catalog/products",
            Method::POST,
            "/v1/catalog/products".into(),
            user.clone(),
            Some(json!({"businessId": biz, "expectedVersion": 0,
                     "product": product_payload(product, Uuid::now_v7(), 0, "Contract cola", Some("CC-1"), None, false)})),
            200,
        ),
        (
            "POST /v1/catalog/products",
            Method::POST,
            "/v1/catalog/products".into(),
            user.clone(),
            Some(json!({"businessId": biz, "expectedVersion": 0,
                     "product": product_payload(product, Uuid::now_v7(), 0, "Contract cola again", None, None, false)})),
            409,
        ),
        (
            "GET /v1/catalog/products",
            Method::GET,
            format!("/v1/catalog/products?businessId={biz}&query=cola&pageSize=10"),
            user.clone(),
            None,
            200,
        ),
        (
            "GET /v1/catalog/products",
            Method::GET,
            format!("/v1/catalog/products?businessId={biz}&page=0"),
            user.clone(),
            None,
            422,
        ),
        (
            "GET /v1/catalog/products",
            Method::GET,
            format!("/v1/catalog/products?businessId={}", other.business),
            user.clone(),
            None,
            404,
        ),
        (
            "GET /v1/stock/below-zero",
            Method::GET,
            format!("/v1/stock/below-zero?businessId={biz}"),
            user.clone(),
            None,
            200,
        ),
        (
            "GET /v1/stock/below-zero",
            Method::GET,
            "/v1/stock/below-zero?businessId=none".into(),
            user.clone(),
            None,
            422,
        ),
        (
            "GET /v1/stock/below-zero",
            Method::GET,
            format!("/v1/stock/below-zero?businessId={}", other.business),
            user.clone(),
            None,
            404,
        ),
        (
            "GET /v1/reports/sales",
            Method::GET,
            "/v1/reports/sales?from=2026-01-01&to=2026-01-31&groupBy=tender".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/reports/sales",
            Method::GET,
            format!("/v1/reports/sales?from=2026-01-01&to=2026-01-31&groupBy=day&businessId={biz}"),
            user.clone(),
            None,
            200,
        ),
        (
            "GET /v1/reports/sales",
            Method::GET,
            "/v1/reports/sales?from=2026-02-01&to=2026-01-31&groupBy=day".into(),
            device.clone(),
            None,
            422,
        ),
        (
            "POST /v1/backups",
            Method::POST,
            "/v1/backups".into(),
            device.clone(),
            Some(new_backup(b"a till", "2026-11-17T18:30:00Z")),
            200,
        ),
        (
            "POST /v1/backups",
            Method::POST,
            "/v1/backups".into(),
            device.clone(),
            Some(new_backup(b"", "2026-11-17T18:30:00Z")),
            422,
        ),
        (
            "PUT /v1/backups/{backupId}/pieces/{n}",
            Method::PUT,
            format!("/v1/backups/{backup}/pieces/0"),
            device.clone(),
            Some("a cat!".into()),
            422,
        ),
        (
            "PUT /v1/backups/{backupId}/pieces/{n}",
            Method::PUT,
            format!("/v1/backups/{backup}/pieces/0"),
            device.clone(),
            Some("x".repeat(4 * 1024 * 1024 + 1).into()),
            413,
        ),
        (
            "PUT /v1/backups/{backupId}/pieces/{n}",
            Method::PUT,
            format!("/v1/backups/{backup}/pieces/0"),
            device.clone(),
            Some("a till".into()),
            200,
        ),
        (
            "GET /v1/backups",
            Method::GET,
            "/v1/backups".into(),
            device.clone(),
            None,
            200,
        ),
        (
            "GET /v1/backups",
            Method::GET,
            "/v1/backups".into(),
            user.clone(),
            None,
            422,
        ),
        (
            "GET /v1/backups/{backupId}/pieces/{n}",
            Method::GET,
            format!("/v1/backups/{backup}/pieces/0?businessId={biz}"),
            user.clone(),
            None,
            200,
        ),
        (
            "GET /v1/backups/{backupId}/pieces/{n}",
            Method::GET,
            format!("/v1/backups/{backup}/pieces/1"),
            device.clone(),
            None,
            404,
        ),
        (
            "POST /v1/auth/device/refresh",
            Method::POST,
            "/v1/auth/device/refresh".into(),
            None,
            Some(json!({"refreshToken": t.refresh_token})),
            200,
        ),
        (
            "POST /v1/auth/device/refresh",
            Method::POST,
            "/v1/auth/device/refresh".into(),
            None,
            Some(json!({"refreshToken": "not-a-token"})),
            401,
        ),
        (
            "POST /v1/devices/{deviceId}/revoke",
            Method::POST,
            format!("/v1/devices/{}/revoke", t.device),
            user.clone(),
            None,
            204,
        ),
        (
            "POST /v1/devices/{deviceId}/revoke",
            Method::POST,
            format!("/v1/devices/{}/revoke", other.device),
            user.clone(),
            None,
            404,
        ),
        // Revoked: refused on every device route.
        (
            "GET /v1/sync/ack",
            Method::GET,
            "/v1/sync/ack".into(),
            device.clone(),
            None,
            401,
        ),
        // E19-T10, last: a deletion request revokes the business's tills.
        (
            "POST /v1/businesses/{businessId}/deletion",
            Method::POST,
            format!("/v1/businesses/{}/deletion", gone.business),
            gone_user.clone(),
            Some(json!({"confirmName": "not the name"})),
            422,
        ),
        (
            "POST /v1/businesses/{businessId}/deletion",
            Method::POST,
            format!("/v1/businesses/{}/deletion", gone.business),
            gone_user.clone(),
            Some(json!({"confirmName": gone.name})),
            202,
        ),
        (
            "POST /v1/businesses/{businessId}/deletion",
            Method::POST,
            format!("/v1/businesses/{}/deletion", gone.business),
            gone_user.clone(),
            Some(json!({"confirmName": gone.name})),
            404,
        ),
        (
            "DELETE /v1/businesses/{businessId}/deletion",
            Method::DELETE,
            format!("/v1/businesses/{}/deletion", gone.business),
            gone_user.clone(),
            None,
            204,
        ),
        (
            "DELETE /v1/businesses/{businessId}/deletion",
            Method::DELETE,
            format!("/v1/businesses/{}/deletion", gone.business),
            gone_user.clone(),
            None,
            404,
        ),
    ];

    let mut failures = Vec::new();
    let mut succeeded = BTreeSet::new();
    for (op, method, uri, token, body, expected) in cases {
        let res = ask(&s, method, &uri, token.as_deref(), body).await;
        if res.status.as_u16() != expected {
            failures.push(format!(
                "{op} {uri}: expected {expected}, got {} {}",
                res.status, res.body
            ));
            continue;
        }
        if res.status.is_success() {
            succeeded.insert(op.to_owned());
        }
        for e in contract.faults(op, &res) {
            failures.push(format!("{op} {uri}: {e}"));
        }
    }
    // And every secured route without a token: 401, as a declared problem.
    for op in contract.operations().iter().filter(|op| contract.secured(op)) {
        let (method, path) = op.split_once(' ').unwrap();
        let uri = path
            .replace("{deviceId}", &Uuid::now_v7().to_string())
            .replace("{businessId}", &Uuid::now_v7().to_string())
            .replace("{backupId}", &backup)
            .replace("{n}", "0");
        let res = ask(&s, method.parse().unwrap(), &uri, None, None).await;
        if res.status != StatusCode::UNAUTHORIZED {
            failures.push(format!("{op} without a token: {} {}", res.status, res.body));
        }
        for e in contract.faults(op, &res) {
            failures.push(format!("{op} without a token: {e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} contract failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
    let mut missing = contract.operations();
    missing.retain(|op| !succeeded.contains(op));
    assert!(
        missing.is_empty(),
        "operations with no successful case: {missing:?}"
    );
}

/// Every response example in the contract matches its own schema, so the examples the
/// register's client is tested against (`pos-sync-http`) are ones the server may send.
#[test]
fn every_example_matches_its_schema() {
    let contract = Contract::load();
    let (mut checked, mut failures) = (0, Vec::new());
    for op in contract.operations() {
        for (status, r) in contract.operation(&op)["responses"].as_object().unwrap() {
            for (ct, media) in r.get("content").and_then(Value::as_object).into_iter().flatten() {
                let Some(example) = media.get("example") else {
                    continue;
                };
                checked += 1;
                for e in contract.response(&op, status, ct).iter_errors(example) {
                    failures.push(format!("{op} {status} {ct}: {e} at {}", e.instance_path()));
                }
            }
        }
    }
    assert!(checked >= 9, "only {checked} examples found");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
