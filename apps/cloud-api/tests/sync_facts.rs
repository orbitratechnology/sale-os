//! E17-T05: fact appliers. The end-of-day scenario's real outbox (from `pos-local-db`) is
//! replayed into the cloud and its books checked against the day's known totals; then the
//! cross-register cases of PRD §11.5.

mod common;

use axum::http::{Method, StatusCode};
use common::{
    Tenant, business_count, call, end_of_day, fact_appliers, product_event, product_payload, push,
    receipt_event, return_event, sale_event, second_register, state_with, tenant,
};
use pos_sync::EventEnvelope;
use serde_json::{Value, json};
use uuid::Uuid;

fn statuses(body: &Value) -> Vec<String> {
    body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap().to_owned())
        .collect()
}

/// The details of the business's flags of one kind.
fn flags(s: &cloud_api::local::Cloud, t: &Tenant, kind: &str) -> Vec<Value> {
    let db = s.business(t.business).unwrap().db;
    db.query("SELECT detail FROM flags WHERE kind = ?", vec![kind.into()])
        .unwrap()
        .iter()
        .map(|r| r.json(0).unwrap())
        .collect()
}

#[tokio::test]
async fn the_end_of_day_replays_into_the_cloud_books() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "EndOfDay").await;
    let day = end_of_day(&t);
    let (code, body) = push(&s, &t, &day).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let bad: Vec<&Value> = body["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["status"] != "applied")
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(body["ackSequence"], day.len());

    // The day's figures (see the table in pos-local-db/tests/end_of_day.rs).
    let q = |sql: &'static str| business_count(&s, &t, sql);
    assert_eq!(q("SELECT count(*) FROM sales WHERE mode = 'live'"), 12);
    assert_eq!(q("SELECT sum(total) FROM sales"), 3016);
    assert_eq!(q("SELECT sum(tax) FROM sales"), 504);
    assert_eq!(q("SELECT sum(discount) FROM sales"), 74);
    assert_eq!(q("SELECT sum(amount) FROM tenders WHERE kind = 'cash'"), 1986);
    assert_eq!(
        q("SELECT sum(amount) FROM tenders WHERE kind = 'card_external'"),
        780
    );
    assert_eq!(q("SELECT count(*) FROM facts WHERE kind = 'return'"), 2);
    assert_eq!(q("SELECT sum(amount) FROM refunds"), 370);
    assert_eq!(q("SELECT count(*) FROM facts WHERE kind = 'document'"), 3);
    // The rollup agrees with the facts.
    assert_eq!(q("SELECT sum(sales_count) FROM sales_by_day"), 12);
    assert_eq!(q("SELECT sum(sales_total) FROM sales_by_day"), 3016);
    assert_eq!(q("SELECT sum(tax) FROM sales_by_day"), 504);
    assert_eq!(q("SELECT sum(returns_count) FROM sales_by_day"), 2);
    assert_eq!(q("SELECT sum(refunds_total) FROM sales_by_day"), 370);
    // A payment corrected after its sale counts as what it was.
    assert_eq!(
        q("SELECT taken_count * 1000 + taken_total FROM tenders_by_day WHERE kind = 'qr_external'"),
        1250
    );
    assert_eq!(
        q(
            "SELECT taken_count * 1000 + taken_total FROM tenders_by_day WHERE kind = 'bank_transfer_external'"
        ),
        0
    );
    // The drawer: 0.36 short.
    assert_eq!(
        q("SELECT payload -> '$.session' ->> 'variance' FROM inbox WHERE event_type = 'cash_session.closed'"),
        -36
    );
    // Every stock movement of the day, and balances that are their sums.
    let movements: usize = day
        .iter()
        .map(|e| {
            e.payload
                .get("stockMovements")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum();
    assert_eq!(q("SELECT count(*) FROM movements"), movements as i64);
    assert_eq!(
        q("SELECT count(*) FROM balances b WHERE on_hand_milli <>
             (SELECT sum(delta_milli) FROM movements m
               WHERE m.location_id = b.location_id AND m.variant_id = b.variant_id AND m.bucket = b.bucket)"),
        0
    );
    // Gum was sold with none in stock: flagged, not refused.
    assert_eq!(q("SELECT count(*) FROM flags WHERE kind = 'negative_stock'"), 1);
    // Facts go to the other registers' feed: 12 sales, 2 returns, 3 documents, 5 drawer events.
    assert_eq!(q("SELECT count(*) FROM feed WHERE change_kind = 'fact'"), 23);

    // Sending the day again changes nothing.
    let (_, again) = push(&s, &t, &day).await;
    assert!(statuses(&again).iter().all(|st| st == "duplicate"));
    assert_eq!(q("SELECT count(*) FROM sales"), 12);
    assert_eq!(q("SELECT sum(sales_count) FROM sales_by_day"), 12);
}

#[tokio::test]
async fn a_tampered_total_is_rejected_as_a_snapshot_mismatch() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Tamper").await;
    let mut day = end_of_day(&t);
    let first_sale = day.iter().position(|e| e.event_type == "sale.completed").unwrap();
    day[first_sale].payload["total"] = json!(1);
    let (_, body) = push(&s, &t, &day).await;
    let r = &body["results"][first_sale];
    assert_eq!(
        (r["status"].as_str(), r["code"].as_str()),
        (Some("rejected"), Some("SNAPSHOT_MISMATCH"))
    );
    // The rest of the day still goes through; the books just lack that sale.
    assert_eq!(body["ackSequence"], day.len());
    assert_eq!(business_count(&s, &t, "SELECT count(*) FROM sales"), 11);
}

#[tokio::test]
async fn two_registers_selling_the_last_unit_both_apply_and_the_balance_is_flagged() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "LastUnit").await;
    let two = second_register(&s, &one).await;
    let cola = Uuid::now_v7();
    // Register 1 receives one and sells it; register 2, offline, sold one too.
    let (sale_one, ..) = sale_event(&one, 2, cola, 1000, 120, "live");
    let (_, b1) = push(&s, &one, &[receipt_event(&one, 1, cola, 1000), sale_one]).await;
    assert_eq!(statuses(&b1), ["applied", "applied"]);
    let (sale_two, ..) = sale_event(&two, 1, cola, 1000, 120, "live");
    let (_, b2) = push(&s, &two, &[sale_two]).await;
    assert_eq!(statuses(&b2), ["applied"]);
    let db = s.business(one.business).unwrap().db;
    assert_eq!(
        pos_cloud_db::facts::balance(&*db, one.location, cola, "sellable").unwrap(),
        -1000
    );
    let flags = flags(&s, &one, "negative_stock");
    assert_eq!(flags.len(), 1, "{flags:?}");
    assert_eq!(flags[0]["registerId"], json!(two.register));
    assert_eq!(flags[0]["onHandMilli"], -1000);

    // The owner sees it, also before the product has arrived, until somebody counts.
    let list = async || {
        let path = format!("/v1/stock/below-zero?businessId={}", one.business);
        let (status, body) = call(&s, Method::GET, &path, Some(&one.user_token), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut items = serde_json::from_str::<Value>(&body).unwrap();
        items["items"].take()
    };
    let items = list().await;
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["variantId"], json!(cola));
    assert_eq!(
        (&items[0]["onHandMilli"], &items[0]["registerCode"]),
        (&json!(-1000), &json!("R02"))
    );
    assert!(items[0]["since"].is_string() && items[0].get("product").is_none());
    let sold = product_payload(Uuid::now_v7(), cola, 0, "Cola", Some("CC-1"), None, false);
    let (_, b3) = push(&s, &one, &[product_event(&one, 3, 0, sold)]).await;
    assert_eq!(statuses(&b3), ["applied"], "{b3}");
    assert_eq!(list().await[0]["product"]["name"], "Cola");
    let (_, b4) = push(&s, &one, &[receipt_event(&one, 4, cola, 1000)]).await;
    assert_eq!(statuses(&b4), ["applied"]);
    assert_eq!(list().await, json!([]));
}

#[tokio::test]
async fn a_return_before_its_sale_waits_and_an_over_return_is_flagged() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "Returns").await;
    let two = second_register(&s, &one).await;
    let cola = Uuid::now_v7();
    let (sale, sale_id, line_id) = sale_event(&one, 1, cola, 1000, 120, "live");
    // Register 2 takes the item back before register 1's sale has reached the cloud.
    let early = return_event(&two, 1, sale_id, line_id, cola, 1000, 120);
    let (_, b) = push(&s, &two, std::slice::from_ref(&early)).await;
    assert_eq!(statuses(&b), ["transient"]);
    assert_eq!(b["results"][0]["code"], "ORIGINAL_SALE_PENDING");
    assert_eq!(b["ackSequence"], 0);
    // Register 1 syncs its sale and, offline, also took the item back.
    let late = return_event(&one, 2, sale_id, line_id, cola, 1000, 120);
    let (_, b) = push(&s, &one, &[sale, late]).await;
    assert_eq!(
        statuses(&b),
        ["applied", "applied"],
        "a sale and its return in one push"
    );
    // Register 2's return now goes through: two returns of one unit sold, flagged.
    let (_, b) = push(&s, &two, &[early]).await;
    assert_eq!(statuses(&b), ["applied"]);
    let over = flags(&s, &one, "over_return");
    assert_eq!(over.len(), 1, "{over:?}");
    assert_eq!(
        (over[0]["soldMilli"].as_i64(), over[0]["returnedMilli"].as_i64()),
        (Some(1000), Some(2000))
    );
}

#[tokio::test]
async fn sandbox_sales_are_kept_but_not_counted_or_shared() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Sandbox").await;
    let (practice, ..) = sale_event(&t, 1, Uuid::now_v7(), 1000, 500, "sandbox");
    let (_, b) = push(&s, &t, &[practice]).await;
    assert_eq!(statuses(&b), ["applied"]);
    assert!(b["results"][0].get("serverSeq").is_none());
    let q = |sql: &'static str| business_count(&s, &t, sql);
    assert_eq!(q("SELECT count(*) FROM sales"), 1);
    assert_eq!(q("SELECT count(*) FROM sales_by_day"), 0);
    assert_eq!(q("SELECT count(*) FROM feed"), 0);
}

#[tokio::test]
async fn a_fact_for_another_register_or_location_is_rejected() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Place").await;
    let other = Tenant {
        location: Uuid::now_v7(),
        ..t.clone()
    };
    // Envelope and payload agree on a location this register is not at.
    let (mut elsewhere, ..) = sale_event(&other, 1, Uuid::now_v7(), 1000, 100, "live");
    elsewhere.location_id = other.location;
    let (mut foreign, ..) = sale_event(&t, 2, Uuid::now_v7(), 1000, 100, "live");
    foreign.payload["registerId"] = json!(Uuid::now_v7());
    let events: Vec<EventEnvelope> = vec![elsewhere, foreign];
    let (_, b) = push(&s, &t, &events).await;
    assert_eq!(statuses(&b), ["rejected", "rejected"]);
    assert!(
        b["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["code"] == "EVENT_INVALID")
    );
    assert_eq!(business_count(&s, &t, "SELECT count(*) FROM sales"), 0);
}

#[tokio::test]
async fn audit_entries_are_kept_with_their_register() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Audit").await;
    let (_, b) = push(&s, &t, &[common::audit_event(&t, 1, "auth.login_failed")]).await;
    assert_eq!(statuses(&b), ["applied"]);
    let db = s.business(t.business).unwrap().db;
    let rows = db
        .query(
            "SELECT register_id, payload ->> 'action' FROM inbox WHERE event_type = 'audit.recorded'",
            vec![],
        )
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].uuid(0).unwrap(), rows[0].text(1).unwrap().as_str()),
        (t.register, "auth.login_failed")
    );
}

/// Cloudflare counts every row written, so this number decides how many sales a day fit in the
/// free plan (ADR-028).
#[tokio::test]
async fn a_cash_sale_of_three_items_writes_eleven_rows() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Rows").await;
    let (mut sale, ..) = sale_event(&t, 1, Uuid::now_v7(), 1000, 300, "live");
    let line = sale.payload["lines"][0].clone();
    let movement = sale.payload["stockMovements"][0].clone();
    let (mut lines, mut movements) = (Vec::new(), Vec::new());
    for i in 1..=3 {
        let (id, variant) = (Uuid::now_v7(), Uuid::now_v7());
        let mut l = line.clone();
        l["id"] = json!(id);
        l["lineNo"] = json!(i);
        l["variantId"] = json!(variant);
        for k in ["unitPrice", "gross", "total"] {
            l[k] = json!(100);
        }
        let mut m = movement.clone();
        m["id"] = json!(Uuid::now_v7());
        m["variantId"] = json!(variant);
        m["source"]["line_id"] = json!(id);
        lines.push(l);
        movements.push(m);
    }
    sale.payload["lines"] = json!(lines);
    sale.payload["stockMovements"] = json!(movements);
    let (_, b) = push(&s, &t, &[sale]).await;
    assert_eq!(statuses(&b), ["applied"], "{b}");
    // One a table, and one more for each index; stock below zero is flagged once an item, which
    // a sale of what is in stock does not do.
    let q = |sql: &str| business_count(&s, &t, sql);
    let rows = q("SELECT count(*) * 2 FROM inbox")
        + q("SELECT count(*) FROM feed")
        + q("SELECT count(*) FROM facts")
        + q("SELECT count(*) FROM balances")
        + q("SELECT count(*) FROM sales_by_day")
        + q("SELECT count(*) FROM tenders_by_day")
        + q("SELECT count(*) FROM registers WHERE ack_sequence = 1");
    assert_eq!(rows, 11);
}
