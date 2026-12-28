//! E19-T10: deleting a cloud business. The request stops it at once (tills revoked, owner
//! reports refused) and can be cancelled; after the grace period everything it stored goes,
//! and no other business loses anything.

mod common;

use axum::http::{Method, StatusCode};
use cloud_api::local::Cloud;
use common::{call, end_of_day, fact_appliers, push, tenant};
use serde_json::json;
use uuid::Uuid;

/// Rows in every table of a business's database.
fn rows_of(s: &Cloud, business: Uuid) -> Vec<(String, i64)> {
    let db = s.business(business).unwrap().db;
    db.query(
        "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        vec![],
    )
    .unwrap()
    .iter()
    .map(|r| {
        let table = r.text(0).unwrap();
        let n = db
            .query(&format!("SELECT count(*) FROM {table}"), vec![])
            .unwrap();
        (table, n[0].int(0).unwrap())
    })
    .collect()
}

#[tokio::test]
async fn a_deleted_business_stops_at_once_and_is_gone_after_the_grace_period() {
    let s = common::state_with(fact_appliers());
    let (a, b) = (tenant(&s, "A").await, tenant(&s, "B").await);
    for t in [&a, &b] {
        let (code, _) = push(&s, t, &end_of_day(t)).await;
        assert_eq!(code, StatusCode::OK);
    }
    let b_before = rows_of(&s, b.business);
    assert!(rows_of(&s, a.business).iter().filter(|(_, n)| *n > 0).count() > 10);

    // The day's push renamed the business: the owner types the name it has now.
    let a_name = s.business(a.business).unwrap().record().unwrap().unwrap().name;
    // The request needs the name typed again.
    let uri = format!("/v1/businesses/{}/deletion", a.business);
    let (code, _) = call(
        &s,
        Method::POST,
        &uri,
        Some(&a.user_token),
        Some(json!({"confirmName": "A"})),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    // Another owner cannot ask.
    let (code, _) = call(
        &s,
        Method::POST,
        &uri,
        Some(&b.user_token),
        Some(json!({"confirmName": a_name})),
    )
    .await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, body) = call(
        &s,
        Method::POST,
        &uri,
        Some(&a.user_token),
        Some(json!({"confirmName": a_name})),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED, "{body}");
    let due: serde_json::Value = serde_json::from_str(&body).unwrap();
    let due = chrono::DateTime::parse_from_rfc3339(due["deletionDueAt"].as_str().unwrap()).unwrap();
    let days = (due.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_days();
    assert!((29..=30).contains(&days), "default grace 30 days, got {days}");

    // Stopped at once: the till is revoked, owner reports refuse the business.
    let (code, body) = call(&s, Method::GET, "/v1/sync/ack", Some(&a.device_token), None).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body.contains("SYNC_DEVICE_REVOKED"));
    let (code, _) = call(
        &s,
        Method::GET,
        &format!(
            "/v1/reports/sales?from=2026-01-01&to=2026-12-31&groupBy=day&businessId={}",
            a.business
        ),
        Some(&a.user_token),
        None,
    )
    .await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    // Cancelled, then asked again.
    let (code, _) = call(&s, Method::DELETE, &uri, Some(&a.user_token), None).await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    let (code, _) = call(
        &s,
        Method::POST,
        &uri,
        Some(&a.user_token),
        Some(json!({"confirmName": a_name})),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED);

    // Not due yet: nothing is removed.
    let business = s.business(a.business).unwrap();
    assert_eq!(business.woken().await, Ok(false));
    assert!(rows_of(&s, a.business).iter().any(|(_, n)| *n > 0));

    // Due: A has nothing left, not even its tables; B keeps everything.
    business
        .db
        .query("UPDATE business SET deletion_due_at = 1", vec![])
        .unwrap();
    assert_eq!(business.woken().await, Ok(true));
    assert_eq!(rows_of(&s, a.business), []);
    assert_eq!(
        rows_of(&s, b.business),
        b_before,
        "the other business is untouched"
    );
    // Its till's token opens nothing, and trying leaves nothing behind.
    let (code, _) = call(&s, Method::GET, "/v1/sync/ack", Some(&a.device_token), None).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    assert_eq!(rows_of(&s, a.business), []);
    // The owner's account stays (account deletion is separate); the business is no longer listed.
    let (code, body) = call(&s, Method::GET, "/v1/businesses", Some(&a.user_token), None).await;
    assert_eq!(code, StatusCode::OK);
    assert!(!body.contains(&a.business.to_string()));
}

#[tokio::test]
async fn a_business_is_woken_for_its_own_deletion() {
    let s = Cloud::in_memory(cloud_api::Config {
        deletion_grace_days: 0,
        ..common::config()
    })
    .unwrap();
    let t = tenant(&s, "Gone").await;
    s.wake_due().await.unwrap();
    assert!(!rows_of(&s, t.business).is_empty(), "nothing asked for");
    let (code, _) = call(
        &s,
        Method::POST,
        &format!("/v1/businesses/{}/deletion", t.business),
        Some(&t.user_token),
        Some(json!({"confirmName": t.name})),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED);
    s.wake_due().await.unwrap();
    assert_eq!(rows_of(&s, t.business), []);
}
