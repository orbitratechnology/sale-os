//! Events and receipts are kept packed (ADR-045): everything reads as before, those from before are
//! packed without a change, and what earlier versions stored is still understood.

mod common;

use pos_application::cart::CartService;
use pos_application::catalog::CatalogService;
use pos_application::checkout::{CheckoutService, CompleteSale};
use pos_application::queries::{PrintQueries, ReceiptQueries};
use pos_application::scan::ScanSource;
use pos_domain::catalog::{ProductInput, ProductType, Unit, VariantInput};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::{Money, ScanEventId, UuidV7Generator};
use pos_local_db::{SqliteStore, packed};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;

async fn sell(shop: &common::Shop, sales: usize) {
    let s = Arc::new(shop.store.clone());
    let carts = Arc::new(CartService::new(s.clone(), s.clone(), s.clone()));
    let checkout = CheckoutService {
        carts: carts.clone(),
        store: s.clone(),
        setup: s.clone(),
        stock: s.clone(),
        receipts: s,
    };
    for _ in 0..sales {
        let id = ScanEventId::generate(&UuidV7Generator);
        carts
            .scan(&shop.owner, "TEA", id, ScanSource::Manual)
            .await
            .unwrap();
        let cart = carts.current(&shop.owner).await.unwrap().cart;
        checkout
            .complete_sale(
                &shop.owner,
                CompleteSale {
                    cart_id: cart.id,
                    revision: cart.revision,
                    tenders: vec![TenderInput {
                        kind: TenderKind::Cash,
                        amount: Money::from_minor(1_000),
                        external_reference: None,
                    }],
                },
            )
            .await
            .unwrap();
    }
}

async fn with_tea() -> common::Shop {
    let shop = common::shop().await;
    let s = Arc::new(shop.store.clone());
    let catalog = CatalogService {
        store: s.clone(),
        catalog: s,
    };
    let mut variant = VariantInput::simple(Money::from_minor(250));
    variant.sku = Some("TEA".into());
    let tea = ProductInput {
        name: "Ceylon tea".into(),
        other_name: Some("තේ".into()),
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: shop.tax_category,
        quick_select: false,
        icon: None,
        colour: None,
        variants: vec![variant],
    };
    catalog.create(&shop.owner, tea).await.unwrap();
    shop
}

async fn count(store: &SqliteStore, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(store.db().readers())
        .await
        .unwrap()
}

/// The database as a version before 0034 left it: every text in its own column.
async fn as_before(store: &SqliteStore) {
    let w = store.db().writer();
    let triggers: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, sql FROM sqlite_master WHERE name IN ('outbox_payload_immutable', 'receipts_no_update')",
    )
    .fetch_all(w)
    .await
    .unwrap();
    assert_eq!(triggers.len(), 2);
    for (name, _) in &triggers {
        sqlx::raw_sql(&format!("DROP TRIGGER {name}"))
            .execute(w)
            .await
            .unwrap();
    }
    for (table, column) in [("outbox_events", "payload_json"), ("receipts", "document_json")] {
        let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(&format!(
            "SELECT rowid, packed FROM {table} WHERE packed IS NOT NULL"
        ))
        .fetch_all(w)
        .await
        .unwrap();
        for (at, bytes) in rows {
            sqlx::query(&format!(
                "UPDATE {table} SET {column} = ?, packed = NULL WHERE rowid = ?"
            ))
            .bind(packed::unpack(&bytes).unwrap())
            .bind(at)
            .execute(w)
            .await
            .unwrap();
        }
        sqlx::query(&format!(
            "UPDATE packing SET done = 0, last = (SELECT max(rowid) FROM {table}) WHERE table_name = ?"
        ))
        .bind(table)
        .execute(w)
        .await
        .unwrap();
    }
    for (_, sql) in &triggers {
        sqlx::raw_sql(sql).execute(w).await.unwrap();
    }
}

const PACKED: &str = "SELECT (SELECT count(*) FROM outbox_events WHERE packed IS NOT NULL)
                           + (SELECT count(*) FROM receipts WHERE packed IS NOT NULL)";

#[tokio::test]
async fn what_was_there_before_is_packed_without_a_change() {
    let shop = with_tea().await;
    sell(&shop, 12).await;
    let store = &shop.store;
    assert!(count(store, PACKED).await > 12 * 2, "new ones are packed at once");
    let read = async || {
        let mut all = common::events(store, "true").await;
        all.extend(common::documents(store, "true").await);
        all
    };
    let texts = read().await;
    as_before(store).await;
    assert_eq!(count(store, PACKED).await, 0);
    assert_eq!(read().await, texts);

    // A few at a time, with sales in between; each step leaves everything readable.
    let mut steps = 0;
    while store.pack_older(7).await.unwrap() {
        steps += 1;
        assert!(read().await.starts_with(&texts[..1]));
        if steps == 2 {
            sell(&shop, 1).await;
        }
    }
    assert!(steps > 4, "{steps}");
    let (events, documents) = (
        common::events(store, "true").await,
        common::documents(store, "true").await,
    );
    assert!(texts.iter().all(|t| events.contains(t) || documents.contains(t)));
    assert!(count(store, PACKED).await > 13 * 2);
    // Done is done: nothing is looked at again.
    assert!(!store.pack_older(7).await.unwrap());

    // What the till reads of them: the receipt, by its sale and by itself, and the event.
    let sale = store
        .last_sale(shop.owner.register.register_id)
        .await
        .unwrap()
        .unwrap();
    let (id, receipt) = store.sale_receipt(sale).await.unwrap().unwrap();
    assert!(receipt.contains("Ceylon tea"));
    assert_eq!(store.receipt_document(id).await.unwrap(), Some(receipt));
}

/// What is packed and damaged is an error, never an empty receipt.
#[tokio::test]
async fn a_damaged_one_is_not_read_as_nothing() {
    let shop = with_tea().await;
    sell(&shop, 1).await;
    let store = &shop.store;
    sqlx::raw_sql(
        "DROP TRIGGER receipts_no_update;
         UPDATE receipts SET packed = CAST(substr(packed, 1, 60) || x'21' || substr(packed, 62) AS BLOB)",
    )
    .execute(store.db().writer())
    .await
    .unwrap();
    let sale = store
        .last_sale(shop.owner.register.register_id)
        .await
        .unwrap()
        .unwrap();
    assert!(store.sale_receipt(sale).await.is_err());
}

fn reads<T: DeserializeOwned>(value: &Value) -> Result<(), String> {
    serde_json::from_value::<T>(value.clone())
        .map(drop)
        .map_err(|e| e.to_string())
}

/// `stored_forms.json` holds one of every form that JSON in the database ever had: the table, the
/// column, the schema it was written at, and the value. **Nothing is ever taken out of it or changed.**
/// If this fails, a shop that updates could not read its own records: give the new field a default.
#[test]
fn what_earlier_versions_stored_is_still_understood() {
    use pos_domain::cart::RecordedPayment;
    use pos_domain::cash::{CheckedTotal, SessionTotals};
    use pos_domain::pricing::{Discount, TaxLine};
    let all: Vec<(String, String, u32, Value)> =
        serde_json::from_str(include_str!("stored_forms.json")).unwrap();
    assert!(all.len() >= 33, "{}", all.len());
    for (table, column, schema, value) in &all {
        let read = match (table.as_str(), column.as_str()) {
            ("receipts", _) => reads::<pos_receipts::ReceiptDocument>(value),
            ("carts", "order_json") => reads::<pos_domain::order::Order>(value),
            ("carts", "payments_json") => reads::<Vec<RecordedPayment>>(value),
            (_, "order_discount_json" | "line_discount_json" | "discount_json") => reads::<Discount>(value),
            (_, "tax_lines_json" | "tax_breakdown_json") => reads::<Vec<TaxLine>>(value),
            ("cash_sessions", "totals_json") => reads::<SessionTotals>(value),
            ("cash_sessions", "checked_json") => reads::<Vec<CheckedTotal>>(value),
            ("deals", "offer_json") => reads::<pos_domain::deals::Offer>(value),
            ("deals", "items_json") => reads::<Vec<pos_domain::deals::DealItem>>(value),
            ("devices", _) => reads::<pos_device_hw::config::PrinterConfig>(value),
            ("kitchen_tickets", _) => reads::<pos_receipts::kitchen::KitchenTicket>(value),
            ("product_variants", _) => reads::<std::collections::BTreeMap<String, String>>(value),
            other => Err(format!("say what {other:?} is read as")),
        };
        assert_eq!(read, Ok(()), "{table}.{column} of schema {schema}: {value}");
    }
    // An old receipt prints, too.
    for (_, _, _, value) in all.iter().filter(|f| f.0 == "receipts") {
        let receipt = serde_json::from_value(value.clone()).unwrap();
        let text = pos_receipts::text::to_plain_text(&pos_receipts::text::render(&receipt, 48));
        assert!(text.contains("R01"), "{text}");
    }
}

/// A till whose data broke before the update has no packed texts yet: what it did since its last backup
/// is read all the same, and so is what it did after the update.
#[tokio::test]
async fn a_till_that_broke_before_the_update_is_read_too() {
    let shop = with_tea().await;
    sell(&shop, 2).await;
    let (store, path) = (&shop.store, shop._dir.path().join("pos.db"));
    let work = tempfile::tempdir().unwrap();
    let after = pos_local_db::backup::later_than(&path, None, 0, work.path())
        .await
        .unwrap();
    assert!(after.whole && after.events.iter().any(|e| e.event_type == "sale.completed"));
    as_before(store).await;
    sqlx::raw_sql(
        "DROP TRIGGER outbox_payload_immutable; DROP TRIGGER receipts_no_update; DROP TABLE packing;
         ALTER TABLE outbox_events DROP COLUMN packed; ALTER TABLE receipts DROP COLUMN packed;",
    )
    .execute(store.db().writer())
    .await
    .unwrap();
    let before = pos_local_db::backup::later_than(&path, None, 0, work.path())
        .await
        .unwrap();
    assert!(before.whole);
    let payloads = |l: &pos_local_db::backup::Later| -> Vec<Value> {
        l.events.iter().map(|e| e.payload.clone()).collect()
    };
    assert_eq!(payloads(&before), payloads(&after));
}
