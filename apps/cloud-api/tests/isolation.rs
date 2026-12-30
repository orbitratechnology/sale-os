//! E16-T05 / AT-12: one business can never read or change another's data. Each has a database
//! of its own, which knows its owner and its devices and refuses everyone else; and every
//! secured route in the OpenAPI contract is called with business A's token and B's ids.

mod common;

use axum::http::{Method, StatusCode};
use common::{audit_event, call, end_of_day, fact_appliers, push, tenant};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

fn state() -> cloud_api::local::Cloud {
    common::state_with(fact_appliers())
}

/// Everything in a business's database, as text, a table each.
fn contents(s: &cloud_api::local::Cloud, business: Uuid) -> BTreeMap<String, String> {
    let db = s.business(business).unwrap().db;
    db.query(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name <> 'migrations'",
        vec![],
    )
    .unwrap()
    .iter()
    .map(|r| {
        let table = r.text(0).unwrap();
        let rows = db.query(&format!("SELECT * FROM {table}"), vec![]).unwrap();
        let text = if rows.is_empty() {
            String::new()
        } else {
            format!("{rows:?}")
        };
        (table, text)
    })
    .collect()
}

#[tokio::test]
async fn at12_each_business_has_a_database_of_its_own() {
    let s = state();
    let (a, b) = (tenant(&s, "A").await, tenant(&s, "B").await);
    // B's register has pushed a whole day (sales, returns, stock, the drawer, a flag) and an
    // audit entry: rows in the inbox, the feed and every fact table.
    let mut day = end_of_day(&b);
    day.push(audit_event(&b, day.len() as u64 + 1, "auth.login_failed"));
    let category = Uuid::now_v7();
    day.push(pos_sync::EventEnvelope {
        event_id: Uuid::now_v7(),
        business_id: b.business,
        location_id: b.location,
        register_id: b.register,
        local_sequence: day.len() as u64 + 1,
        event_type: "category.upserted".into(),
        schema_version: 1,
        aggregate_type: "category".into(),
        aggregate_id: category.to_string(),
        base_version: Some(0),
        occurred_at: "2026-11-05T09:14:03.120Z".into(),
        payload: json!({"categoryId": category, "businessId": b.business, "parentId": null, "name": "Drinks",
                        "sortOrder": 0, "archived": false, "version": 1, "createdAt": 1, "updatedAt": 1}),
    });
    let scanned = common::product_payload(
        Uuid::now_v7(),
        Uuid::now_v7(),
        0,
        "Scanned",
        Some("B-1"),
        Some("4006381333931"),
        false,
    );
    day.push(common::product_event(&b, day.len() as u64 + 1, 0, scanned));
    let (code, body) = push(&s, &b, &day).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["ackSequence"], day.len(), "{body}");
    common::send_backup(&s, &b, BACKUP, "2026-11-17T18:30:00Z").await;
    let (of_a, of_b) = (contents(&s, a.business), contents(&s, b.business));
    let empty: Vec<&String> = of_b
        .iter()
        .filter(|(_, t)| t.is_empty())
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        empty,
        Vec::<&String>::new(),
        "the fixture should give B rows in every table"
    );
    for (mine, theirs) in [(&of_a, &b), (&of_b, &a)] {
        for (table, text) in mine {
            for id in [theirs.business, theirs.register, theirs.device, theirs.location] {
                assert!(
                    !text.contains(&id.to_string()),
                    "{table} holds another business's rows"
                );
            }
        }
    }
}

/// Even handed a request meant for another business, a business answers only its own people,
/// and one that was never created stays that way.
#[tokio::test]
async fn a_business_checks_the_caller_itself() {
    let s = state();
    let (a, b) = (tenant(&s, "A").await, tenant(&s, "B").await);
    let nowhere = Uuid::now_v7();
    for (business, uri, token) in [
        (b.business, "/v1/sync/ack", &a.device_token),
        (
            b.business,
            "/v1/reports/sales?from=2026-01-01&to=2026-01-02&groupBy=day",
            &a.device_token,
        ),
        (b.business, "/v1/businesses", &a.user_token),
        (b.business, "/v1/devices", &a.user_token),
        (nowhere, "/v1/sync/ack", &a.device_token),
        (nowhere, "/v1/businesses", &a.user_token),
    ] {
        let req = axum::http::Request::get(uri)
            .header("authorization", format!("Bearer {token}"))
            .body(axum::body::Body::empty())
            .unwrap();
        let there = s.business(business).unwrap();
        let res = tower::ServiceExt::oneshot(there.router(), req).await.unwrap();
        assert!(
            [StatusCode::UNAUTHORIZED, StatusCode::NOT_FOUND].contains(&res.status()),
            "{uri}: {}",
            res.status()
        );
    }
    let tables = s
        .business(nowhere)
        .unwrap()
        .db
        .query("SELECT name FROM sqlite_master", vec![])
        .unwrap();
    assert!(tables.is_empty(), "{tables:?}");
}

const BACKUP: &[u8] = b"everything B's till holds";

/// Every operation in the contract that needs a token, as `METHOD path`.
fn secured_operations() -> Vec<String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/openapi/pos-cloud.v1.yaml"
    );
    let spec: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut out = Vec::new();
    for (p, ops) in spec["paths"].as_object().unwrap() {
        for (m, op) in ops.as_object().unwrap() {
            let open = op
                .get("security")
                .and_then(Value::as_array)
                .is_some_and(|s| s.is_empty());
            if !open {
                out.push(format!("{} {p}", m.to_uppercase()));
            }
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn at12_http_every_secured_route_refuses_another_business() {
    let s = state();
    let (a, b) = (tenant(&s, "A").await, tenant(&s, "B").await);
    // B has data in the feed and snapshots that A's pulls must never show.
    let (code, _) = push(&s, &b, &end_of_day(&b)).await;
    assert_eq!(code, StatusCode::OK);
    let backup = common::send_backup(&s, &b, BACKUP, "2026-11-17T18:30:00Z").await;
    let another = common::send_backup(&s, &b, b"the day before", "2026-11-16T18:30:00Z").await;
    // For each secured operation: A's call aimed at B. Adding a secured route to the
    // contract without a case here fails the test.
    let cases: BTreeMap<&str, (Method, String, Option<Value>)> = BTreeMap::from([
        (
            "POST /v1/businesses",
            (
                Method::POST,
                "/v1/businesses".into(),
                Some(
                    json!({"businessId": b.business, "name": "Takeover", "countryCode": "GB", "timezone": "Europe/London",
                            "currencyCode": "GBP", "currencyExponent": 2, "pricesIncludeTax": true}),
                ),
            ),
        ),
        ("GET /v1/businesses", (Method::GET, "/v1/businesses".into(), None)),
        (
            "POST /v1/devices/register",
            (
                Method::POST,
                "/v1/devices/register".into(),
                Some(
                    json!({"businessId": b.business, "registerId": b.register, "registerName": "Till 1",
                            "registerCode": "R01", "locationId": b.location, "locationName": "Main",
                            "installationId": Uuid::now_v7(), "appVersion": "0.1.0", "replaceExisting": true}),
                ),
            ),
        ),
        ("GET /v1/devices", (Method::GET, "/v1/devices".into(), None)),
        (
            "POST /v1/businesses/{businessId}/deletion",
            (
                Method::POST,
                format!("/v1/businesses/{}/deletion", b.business),
                Some(json!({"confirmName": b.name})),
            ),
        ),
        (
            "DELETE /v1/businesses/{businessId}/deletion",
            (
                Method::DELETE,
                format!("/v1/businesses/{}/deletion", b.business),
                None,
            ),
        ),
        (
            "POST /v1/devices/{deviceId}/revoke",
            (Method::POST, format!("/v1/devices/{}/revoke", b.device), None),
        ),
        // Device routes (called with A's device token): push into B's register...
        (
            "POST /v1/sync/events",
            (
                Method::POST,
                "/v1/sync/events".into(),
                Some(json!({"registerId": b.register, "events": [audit_event(&b, 1, "ok")]})),
            ),
        ),
        // ...and the ack, which only ever describes the token's own register.
        ("GET /v1/sync/ack", (Method::GET, "/v1/sync/ack".into(), None)),
        // Pulls: only ever the token's own business.
        (
            "GET /v1/sync/changes",
            (Method::GET, "/v1/sync/changes".into(), None),
        ),
        (
            "GET /v1/sync/bootstrap",
            (Method::GET, "/v1/sync/bootstrap".into(), None),
        ),
        // A's own events only, never B's.
        (
            "GET /v1/sync/replay",
            (Method::GET, "/v1/sync/replay?after=0".into(), None),
        ),
        // B's products, listed by A's owner.
        (
            "GET /v1/catalog/products",
            (
                Method::GET,
                format!("/v1/catalog/products?businessId={}", b.business),
                None,
            ),
        ),
        // B's stock below zero.
        (
            "GET /v1/stock/below-zero",
            (
                Method::GET,
                format!("/v1/stock/below-zero?businessId={}", b.business),
                None,
            ),
        ),
        // A product edit aimed at B's business.
        (
            "POST /v1/catalog/products",
            (
                Method::POST,
                "/v1/catalog/products".into(),
                Some(json!({"businessId": b.business, "expectedVersion": 0,
                            "product": common::product_payload(Uuid::now_v7(), Uuid::now_v7(), 0, "Takeover", None, None, false)})),
            ),
        ),
        // B's consolidated report, asked for by A's owner (A's register is tried below).
        (
            "GET /v1/reports/sales",
            (
                Method::GET,
                format!(
                    "/v1/reports/sales?from=2026-01-01&to=2026-01-31&groupBy=register&businessId={}",
                    b.business
                ),
                None,
            ),
        ),
        // B's till sent a backup: A's owner lists and reads it, and A's till adds to it.
        (
            "GET /v1/backups",
            (
                Method::GET,
                format!("/v1/backups?businessId={}", b.business),
                None,
            ),
        ),
        (
            "GET /v1/backups/{backupId}/pieces/{n}",
            (
                Method::GET,
                format!("/v1/backups/{backup}/pieces/0?businessId={}", b.business),
                None,
            ),
        ),
        (
            "PUT /v1/backups/{backupId}/pieces/{n}",
            (Method::PUT, format!("/v1/backups/{another}/pieces/0"), None),
        ),
        // The same file announced by A is A's own: the answer says nothing of B's.
        (
            "POST /v1/backups",
            (
                Method::POST,
                "/v1/backups".into(),
                Some(common::new_backup(BACKUP, "2026-11-17T18:30:00Z")),
            ),
        ),
    ]);
    let secured = secured_operations();
    let covered: Vec<String> = cases.keys().map(|k| (*k).to_owned()).collect();
    assert_eq!(secured, covered, "every secured route needs an AT-12 case");

    let b_secrets = [
        b.business.to_string(),
        b.name.clone(),
        b.register.to_string(),
        b.device.to_string(),
    ];
    for (op, (method, path, body)) in cases {
        let of_a_device = path.starts_with("/v1/sync/")
            || method == Method::PUT
            || (method == Method::POST && path == "/v1/backups");
        let token = if of_a_device {
            &a.device_token
        } else {
            &a.user_token
        };
        let (code, text) = call(&s, method, &path, Some(token), body).await;
        assert!(
            [
                StatusCode::NOT_FOUND,
                StatusCode::FORBIDDEN,
                StatusCode::CONFLICT,
                StatusCode::OK
            ]
            .contains(&code),
            "{op}: {code} {text}"
        );
        for secret in &b_secrets {
            assert!(
                !text.contains(secret.as_str()),
                "{op} returned B's {secret}: {text}"
            );
        }
        // A's own listings still work and show A.
        if code == StatusCode::OK {
            // A's own listings show A (A has pushed nothing, so its pulls are empty).
            let pull = op.starts_with("GET /v1/sync/changes")
                || op.starts_with("GET /v1/sync/bootstrap")
                || op.starts_with("GET /v1/sync/replay")
                || (op == "POST /v1/backups" && text.contains("\"have\":0"));
            assert!(
                pull || text.contains(&a.business.to_string()) || text.contains(&a.register.to_string()),
                "{op}: {text}"
            );
        }
    }
    // A's register asking for B's report: not found either; for its own, none of B's figures.
    let q = |biz: Option<Uuid>| {
        let mut p = "/v1/reports/sales?from=2026-01-01&to=2026-01-31&groupBy=register".to_owned();
        if let Some(b) = biz {
            p.push_str(&format!("&businessId={b}"));
        }
        p
    };
    let (code, text) = call(&s, Method::GET, &q(Some(b.business)), Some(&a.device_token), None).await;
    assert_eq!(code, StatusCode::NOT_FOUND, "{text}");
    let (code, text) = call(&s, Method::GET, &q(None), Some(&a.device_token), None).await;
    assert_eq!(code, StatusCode::OK, "{text}");
    assert!(text.contains("\"rows\":[]"), "{text}");
    assert!(b_secrets.iter().all(|x| !text.contains(x.as_str())), "{text}");
    // B's device and tokens are untouched by all of that.
    let (code, devices) = call(&s, Method::GET, "/v1/devices", Some(&b.user_token), None).await;
    assert_eq!(code, StatusCode::OK);
    assert!(devices.contains("\"status\":\"active\""), "{devices}");
    let (code, _) = call(
        &s,
        Method::POST,
        "/v1/auth/device/refresh",
        None,
        Some(json!({"refreshToken": b.refresh_token})),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    // A device token is never accepted where an owner is needed.
    let (code, _) = call(&s, Method::GET, "/v1/businesses", Some(&a.device_token), None).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
}

#[test]
fn a_body_naming_another_business_or_register_is_forbidden() {
    use cloud_api::business::DevicePrincipal;
    use cloud_api::devices::same_tenant;
    let me = DevicePrincipal {
        business_id: Uuid::now_v7(),
        register_id: Uuid::now_v7(),
        device_id: Uuid::now_v7(),
    };
    assert!(same_tenant(&me, Some(me.business_id), Some(me.register_id)).is_ok());
    assert!(same_tenant(&me, None, None).is_ok());
    let p = same_tenant(&me, Some(Uuid::now_v7()), Some(me.register_id)).unwrap_err();
    assert_eq!((p.status, p.code.as_str()), (403, "PERMISSION_DENIED"));
    assert!(same_tenant(&me, Some(me.business_id), Some(Uuid::now_v7())).is_err());
}
