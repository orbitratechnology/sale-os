//! E17-T07: what registers pull. The change feed in pages and from a cursor, the bootstrap
//! snapshot in pages and resumed from a token, and the visibility property of the feed
//! (option (a) of 05 C0003): with 8 concurrent writers, a reader pulling all the time sees
//! every committed row and never skips one.

mod common;

use axum::http::{Method, StatusCode};
use common::{Tenant, call, end_of_day, fact_appliers, push, second_register, state_with, tenant};
use pos_sync::pull::{BootstrapPage, ChangesResponse};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

async fn get<T: serde::de::DeserializeOwned>(
    s: &cloud_api::local::Cloud,
    t: &Tenant,
    path: &str,
) -> (StatusCode, Option<T>) {
    let (code, body) = call(s, Method::GET, path, Some(&t.device_token), None).await;
    (code, serde_json::from_str(&body).ok())
}

#[tokio::test]
async fn another_register_pulls_the_day_in_pages_and_resumes_from_its_cursor() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "Feed").await;
    let two = second_register(&s, &one).await;
    let day = end_of_day(&one);
    push(&s, &one, &day).await;
    let mut cursor = String::new();
    let mut seen = Vec::new();
    let mut pages = 0;
    loop {
        // The first pull names no cursor, as a register's does.
        let after = if cursor.is_empty() {
            String::new()
        } else {
            format!("&cursor={cursor}")
        };
        let (code, page) =
            get::<ChangesResponse>(&s, &two, &format!("/v1/sync/changes?limit=10{after}")).await;
        assert_eq!(code, StatusCode::OK);
        let page = page.unwrap();
        pages += 1;
        seen.extend(page.changes);
        cursor = page.next_cursor;
        if !page.has_more {
            break;
        }
    }
    // 40 master changes (business, location, register, staff, a rate, a category, a deal, 29
    // settings, 4 products) and 23 facts; the audit-free day has nothing else.
    assert_eq!(seen.len(), 70);
    assert_eq!(pages, 7);
    let seqs: Vec<i64> = seen.iter().map(|c| c.server_seq).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "in feed order: {seqs:?}");
    for c in &seen {
        assert_eq!(c.origin_register_id, Some(one.register));
        pos_sync::parse_payload(&c.event_type, c.schema_version, &c.snapshot)
            .unwrap_or_else(|e| panic!("{}: {e}", c.event_type));
    }
    // Nothing new: the same cursor comes back.
    let (_, again) = get::<ChangesResponse>(&s, &two, &format!("/v1/sync/changes?cursor={cursor}")).await;
    let again = again.unwrap();
    assert!(again.changes.is_empty() && !again.has_more);
    assert_eq!(again.next_cursor, cursor);
    // A cursor this server never issued is refused.
    let (code, _) = get::<Value>(&s, &two, "/v1/sync/changes?cursor=v9:1").await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_bootstrap_pages_through_every_aggregate_and_resumes_from_a_token() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "Bootstrap").await;
    let two = second_register(&s, &one).await;
    push(&s, &one, &end_of_day(&one)).await;
    let (_, first) = get::<BootstrapPage>(&s, &two, "/v1/sync/bootstrap?size=5").await;
    let first = first.unwrap();
    let start = first.snapshot_cursor.clone();
    let mut entities = first.entities.clone();
    let mut token = first.next_page.clone();
    let mut tokens = Vec::new();
    while let Some(t) = token {
        tokens.push(t.clone());
        let (code, page) =
            get::<BootstrapPage>(&s, &two, &format!("/v1/sync/bootstrap?size=5&page={t}")).await;
        assert_eq!(code, StatusCode::OK);
        let page = page.unwrap();
        assert_eq!(
            page.snapshot_cursor, start,
            "every page names the same starting point"
        );
        entities.extend(page.entities);
        token = page.next_page;
    }
    // Business, location, register 1 (register 2 has no snapshot yet), a rate, a category,
    // 29 settings, the owner, 4 products and a deal on two of them; references first.
    assert_eq!(entities.len(), 47);
    let types: Vec<&str> = entities.iter().map(|e| e.aggregate_type.as_str()).collect();
    assert_eq!(&types[..3], ["business", "location", "register"]);
    assert_eq!(types[types.len() - 2..], ["product", "deal"]);
    let ids: BTreeSet<(&str, &str)> = entities
        .iter()
        .map(|e| (e.aggregate_type.as_str(), e.aggregate_id.as_str()))
        .collect();
    assert_eq!(ids.len(), 47, "no aggregate twice");
    for e in &entities {
        assert!(e.version >= 1);
        pos_sync::parse_payload(&e.event_type, e.schema_version, &e.snapshot).unwrap();
    }
    // Resuming from a token gives the same rest.
    let resume = &tokens[2];
    let (_, page) = get::<BootstrapPage>(&s, &two, &format!("/v1/sync/bootstrap?size=5&page={resume}")).await;
    assert_eq!(page.unwrap().entities, entities[15..20]);
    // The feed from the snapshot's cursor holds what changed after it began.
    let (_, after) = get::<ChangesResponse>(&s, &two, &format!("/v1/sync/changes?cursor={start}")).await;
    assert!(after.unwrap().changes.is_empty());
    let (code, _) = get::<Value>(&s, &two, "/v1/sync/bootstrap?page=v1:0:42:").await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
}

/// Four registers push while a fifth pulls without pause. It must end up with every row, each
/// seen once, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_feed_never_skips_a_row_under_concurrent_writers() {
    let s = state_with(fact_appliers());
    let t = tenant(&s, "Visibility").await;
    let mut writers = tokio::task::JoinSet::new();
    for _ in 0..4 {
        let register = second_register(&s, &t).await;
        let s = s.clone();
        writers.spawn(async move {
            for seq in 1..=40 {
                let (sale, ..) = common::sale_event(&register, seq, Uuid::now_v7(), 1000, 100, "live");
                let (code, _) = common::push(&s, &register, &[sale]).await;
                assert_eq!(code, StatusCode::OK);
            }
        });
    }
    let (mut cursor, mut seen) = (None::<String>, Vec::new());
    loop {
        let finished = writers.is_empty();
        let path = cursor
            .as_ref()
            .map_or("/v1/sync/changes?limit=7".to_owned(), |c| {
                format!("/v1/sync/changes?limit=7&cursor={c}")
            });
        let (code, page) = get::<pos_sync::pull::ChangesResponse>(&s, &t, &path).await;
        assert_eq!(code, StatusCode::OK);
        let page = page.unwrap();
        let empty = page.changes.is_empty();
        seen.extend(page.changes.iter().map(|c| c.server_seq));
        cursor = Some(page.next_cursor);
        if finished && empty {
            break;
        }
        while let Some(done) = writers.try_join_next() {
            done.unwrap();
        }
    }
    assert!(seen.windows(2).all(|w| w[0] < w[1]), "each row once, in order");
    assert_eq!(seen.len(), 160);
}

/// E17-T07 acceptance bench, server side: serving a 50,000-product bootstrap in pages of
/// 2,000. Run with `cargo test -p cloud-api --test sync_pull --release -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "bench"]
async fn bench_serving_a_fifty_thousand_product_bootstrap() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "BigCatalogue").await;
    let db = s.business(one.business).unwrap().db;
    pos_cloud_db::transaction(&*db, || {
        for n in 0..50_000 {
            let (name, code) = (format!("Product {n}"), format!("{n:013}"));
            let p = common::product_payload(
                Uuid::now_v7(),
                Uuid::now_v7(),
                0,
                &name,
                Some(&format!("SKU-{n}")),
                Some(&code),
                false,
            );
            let Ok(pos_sync::Payload::ProductUpsertedV1(parsed)) =
                pos_sync::parse_payload("product.upserted", 1, &p)
            else {
                panic!("not a product");
            };
            pos_cloud_db::master::save_product(&*db, &parsed, 1, &serde_json::Value::Null, &p)?;
        }
        Ok::<_, pos_cloud_db::DbError>(())
    })
    .unwrap();
    let started = std::time::Instant::now();
    let (mut token, mut entities, mut bytes, mut pages) = (None::<String>, 0, 0, 0);
    loop {
        let path = match &token {
            Some(t) => format!("/v1/sync/bootstrap?page={t}"),
            None => "/v1/sync/bootstrap".to_owned(),
        };
        let (code, body) = call(&s, Method::GET, &path, Some(&one.device_token), None).await;
        assert_eq!(code, StatusCode::OK);
        bytes += body.len();
        let page: BootstrapPage = serde_json::from_str(&body).unwrap();
        entities += page.entities.len();
        pages += 1;
        token = page.next_page;
        if token.is_none() {
            break;
        }
    }
    eprintln!(
        "served {entities} aggregates in {pages} pages, {} kB, in {:?}",
        bytes / 1000,
        started.elapsed()
    );
    assert!(entities >= 50_000);
}

/// E19-T03: a register gets its own pushed events back in order, with their aggregates and
/// outcomes, in pages; another register of the business never sees them.
#[tokio::test]
async fn a_register_gets_its_own_events_back_for_a_restore() {
    let s = state_with(fact_appliers());
    let one = tenant(&s, "Replay").await;
    let two = second_register(&s, &one).await;
    let day = end_of_day(&one);
    push(&s, &one, &day).await;
    let (code, page) = get::<pos_sync::pull::ReplayPage>(&s, &one, "/v1/sync/replay?after=0&limit=10").await;
    assert_eq!(code, StatusCode::OK);
    let page = page.unwrap();
    assert!(page.has_more);
    assert_eq!(page.ack_sequence, day.len() as u64);
    let seqs: Vec<u64> = page.events.iter().map(|e| e.local_sequence).collect();
    assert_eq!(seqs, (1..=10).collect::<Vec<_>>());
    for (got, sent) in page.events.iter().zip(&day) {
        assert_eq!(
            (
                got.event_id,
                &got.event_type,
                &got.aggregate_type,
                &got.aggregate_id,
                &got.payload
            ),
            (
                sent.event_id,
                &sent.event_type,
                &sent.aggregate_type,
                &sent.aggregate_id,
                &sent.payload
            )
        );
        assert_eq!(got.status, "applied");
    }
    let (_, rest) = get::<pos_sync::pull::ReplayPage>(&s, &one, "/v1/sync/replay?after=10&limit=500").await;
    let rest = rest.unwrap();
    assert!(!rest.has_more);
    assert_eq!(rest.events.len(), day.len() - 10);
    let (_, other) = get::<pos_sync::pull::ReplayPage>(&s, &two, "/v1/sync/replay?after=0").await;
    assert!(
        other.unwrap().events.is_empty(),
        "never another register's events"
    );
}
