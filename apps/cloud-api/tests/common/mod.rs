//! Shared fixtures for the cloud API tests: a
//! business with an owner and a linked register, HTTP calls through the router, and test
//! appliers for the sync ingestion framework (E17-T04).
#![allow(dead_code)]

pub mod browser;
pub mod contract;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use cloud_api::auth::sign_in::{Answer, Ask, SignIn};
use cloud_api::business::DevicePrincipal;
use cloud_api::front::Businesses;
use cloud_api::local::Cloud;
use cloud_api::sync::{Appliers, ApplyError, ApplyOutcome, EventApplier};
use cloud_api::{Config, Front};
use http_body_util::BodyExt;
use pos_cloud_db::sync::{NewChange, Source, append_change};
use pos_cloud_db::{DbError, Row, Shared, Sql};
use pos_sync::{EventEnvelope, Payload, codes};
use serde_json::{Value, json};
use std::ops::RangeInclusive;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

/// Everything the front relies on, and none of it there.
struct Down;

#[async_trait::async_trait]
impl Shared for Down {
    async fn query(&self, _: &str, _: Vec<pos_cloud_db::Value>) -> Result<Vec<Row>, DbError> {
        Err(DbError::Failed("no answer".into()))
    }
}

#[async_trait::async_trait]
impl SignIn for Down {
    async fn ask(&self, _: &str, _: Ask) -> Result<Answer, String> {
        Err("no answer".into())
    }
}

#[async_trait::async_trait]
impl Businesses for Down {
    async fn call(&self, _: uuid::Uuid, _: Request<Body>) -> Result<axum::response::Response, String> {
        Err("no answer".into())
    }
}

/// A front whose directory, sign-in and businesses all fail to answer.
pub fn down() -> Front {
    let config = Arc::new(Config::for_tests());
    Front::new(config, Arc::new(Down), Arc::new(Down), Arc::new(Down))
}

/// Settings under which each test call comes from an address of its own choosing.
pub fn config() -> Config {
    Config {
        address_header: Some("x-forwarded-for"),
        ..Config::for_tests()
    }
}

/// A cloud of its own for one test, with `appliers`.
pub fn state_with(appliers: Appliers) -> Cloud {
    Cloud::with(config(), appliers, None).unwrap()
}

pub async fn call(
    s: &Cloud,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut r = Request::builder().method(method).uri(path).header(
        "x-forwarded-for",
        format!(
            "10.12.{}.{}",
            Uuid::now_v7().as_bytes()[14],
            Uuid::now_v7().as_bytes()[15]
        ),
    );
    if let Some(t) = token {
        r = r.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(b) => r
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string())),
        None => r.body(Body::empty()),
    }
    .unwrap();
    let res = s.router().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

pub const PASSWORD: &str = "correct horse battery staple";

/// A business with an owner, a register and a linked device.
#[derive(Clone)]
pub struct Tenant {
    /// The owner's, with [`PASSWORD`].
    pub email: String,
    pub user_token: String,
    pub business: Uuid,
    pub name: String,
    pub register: Uuid,
    pub location: Uuid,
    pub device: Uuid,
    pub device_token: String,
    pub refresh_token: String,
}

pub async fn tenant(s: &Cloud, name: &str) -> Tenant {
    let email = format!("owner-{}@example.com", Uuid::now_v7().simple());
    let creds = json!({"email": &email, "password": PASSWORD});
    call(s, Method::POST, "/v1/auth/signup", None, Some(creds.clone())).await;
    let (_, login) = call(s, Method::POST, "/v1/auth/login", None, Some(creds)).await;
    let user_token = serde_json::from_str::<Value>(&login).unwrap()["userAccessToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let (business, register, location) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let name = format!("{name} {}", Uuid::now_v7().simple());
    let (code, _) = call(
        s,
        Method::POST,
        "/v1/businesses",
        Some(&user_token),
        Some(
            json!({"businessId": business, "name": name, "countryCode": "GB", "timezone": "Europe/London",
                    "currencyCode": "GBP", "currencyExponent": 2, "pricesIncludeTax": true}),
        ),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED);
    let (code, creds) = call(
        s,
        Method::POST,
        "/v1/devices/register",
        Some(&user_token),
        Some(json!({"businessId": business, "registerId": register, "registerName": "Till 1", "registerCode": "R01",
                    "locationId": location, "locationName": "Main", "installationId": Uuid::now_v7(),
                    "appVersion": "0.1.0", "osInfo": null})),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED);
    let creds: Value = serde_json::from_str(&creds).unwrap();
    Tenant {
        email,
        user_token,
        business,
        name,
        register,
        location,
        device: creds["deviceId"].as_str().unwrap().parse().unwrap(),
        device_token: creds["accessToken"].as_str().unwrap().to_owned(),
        refresh_token: creds["refreshToken"].as_str().unwrap().to_owned(),
    }
}

// ---------- backups ----------

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let sum = Sha256::digest(bytes);
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// The announcement of `file` as a backup made at `made_at`.
pub fn new_backup(file: &[u8], made_at: &str) -> Value {
    let piece = usize::try_from(pos_sync::backups::PIECE_BYTES).unwrap();
    json!({"backupId": sha256(file), "sizeBytes": file.len(),
           "pieces": file.chunks(piece).map(sha256).collect::<Vec<_>>(),
           "about": {"fileName": "backup.db", "kind": "daily", "createdAt": made_at, "schemaVersion": 1,
                     "outboxSequence": 12, "sales": 3, "appVersion": "0.1.0"}})
}

/// Asks with a body of bytes, and answers with bytes.
pub async fn bytes(
    s: &Cloud,
    method: Method,
    path: &str,
    token: &str,
    body: &[u8],
) -> (StatusCode, axum::body::Bytes) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_vec()))
        .unwrap();
    let res = s.router().oneshot(req).await.unwrap();
    let status = res.status();
    (status, res.into_body().collect().await.unwrap().to_bytes())
}

/// Sends a whole backup from `t`'s till; its id.
pub async fn send_backup(s: &Cloud, t: &Tenant, file: &[u8], made_at: &str) -> String {
    let token = &t.device_token;
    let new = new_backup(file, made_at);
    let (code, text) = call(s, Method::POST, "/v1/backups", Some(token), Some(new)).await;
    assert_eq!(code, StatusCode::OK, "{text}");
    let id = sha256(file);
    let piece = usize::try_from(pos_sync::backups::PIECE_BYTES).unwrap();
    for (n, part) in file.chunks(piece).enumerate() {
        let path = format!("/v1/backups/{id}/pieces/{n}");
        let (code, text) = bytes(s, Method::PUT, &path, token, part).await;
        assert_eq!(code, StatusCode::OK, "{text:?}");
    }
    id
}

// ---------- sync ----------

/// An `audit.recorded` event at `seq`. `action` steers [`TestFacts`]: `ok`, `transient`
/// (writes, then fails transiently) or `reject` (writes, then rejects).
pub fn audit_event(t: &Tenant, seq: u64, action: &str) -> EventEnvelope {
    let audit_id = Uuid::now_v7();
    EventEnvelope {
        event_id: Uuid::now_v7(),
        business_id: t.business,
        location_id: t.location,
        register_id: t.register,
        local_sequence: seq,
        event_type: "audit.recorded".into(),
        schema_version: 1,
        aggregate_type: "audit".into(),
        aggregate_id: audit_id.to_string(),
        base_version: None,
        occurred_at: "2026-11-05T09:14:03.120Z".into(),
        payload: json!({"auditId": audit_id, "action": action, "entityType": "test", "entityId": "x",
                        "metadata": {"n": seq}}),
    }
}

/// A `setting.updated` event based on `base`; [`TestSettings`] accepts only base 0.
pub fn setting_event(t: &Tenant, seq: u64, base: u64) -> EventEnvelope {
    EventEnvelope {
        event_id: Uuid::now_v7(),
        business_id: t.business,
        location_id: t.location,
        register_id: t.register,
        local_sequence: seq,
        event_type: "setting.updated".into(),
        schema_version: 1,
        aggregate_type: "setting".into(),
        aggregate_id: "receipt.footer".into(),
        base_version: Some(base),
        occurred_at: "2026-11-05T09:14:03.120Z".into(),
        payload: json!({"businessId": t.business, "key": "receipt.footer", "value": "Thanks",
                        "version": base + 1, "updatedAt": 1_793_000_000_000_i64}),
    }
}

/// Pushes `events` as `t`'s device; returns the status and the parsed body.
pub async fn push(s: &Cloud, t: &Tenant, events: &[EventEnvelope]) -> (StatusCode, Value) {
    let body = json!({"registerId": t.register, "events": events});
    let (code, text) = call(
        s,
        Method::POST,
        "/v1/sync/events",
        Some(&t.device_token),
        Some(body),
    )
    .await;
    (code, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Facts for tests: one change-feed row per event, steered by the payload's `action`.
pub struct TestFacts;

impl EventApplier for TestFacts {
    fn event_type(&self) -> &'static str {
        "audit.recorded"
    }
    fn supported_versions(&self) -> RangeInclusive<u32> {
        1..=1
    }
    fn apply(
        &self,
        db: &dyn Sql,
        me: &DevicePrincipal,
        env: &EventEnvelope,
        payload: &Payload,
    ) -> Result<ApplyOutcome, ApplyError> {
        let Payload::AuditRecordedV1(a) = payload else {
            unreachable!("registered for audit.recorded")
        };
        let seq = append_change(
            db,
            &NewChange {
                event_type: "audit.recorded",
                schema_version: 1,
                aggregate_type: "audit",
                aggregate_id: &env.aggregate_id,
                version: None,
                kind: "fact",
                source: Source::Event {
                    register_id: me.register_id,
                    local_sequence: i64::try_from(env.local_sequence).unwrap(),
                },
            },
        )?;
        match a.action.as_str() {
            "transient" => Err(ApplyError::Transient {
                code: codes::SERVER_BUSY,
                detail: "simulated failure after writing".into(),
            }),
            "reject" => Err(ApplyError::Rejected {
                code: codes::EVENT_INVALID,
                detail: "simulated rejection after writing".into(),
            }),
            _ => Ok(ApplyOutcome::Applied {
                server_seq: Some(seq),
                new_version: None,
            }),
        }
    }
}

/// Master data for tests: a setting the server holds at version 0.
pub struct TestSettings;

impl EventApplier for TestSettings {
    fn event_type(&self) -> &'static str {
        "setting.updated"
    }
    fn supported_versions(&self) -> RangeInclusive<u32> {
        1..=1
    }
    fn apply(
        &self,
        _db: &dyn Sql,
        _me: &DevicePrincipal,
        env: &EventEnvelope,
        _payload: &Payload,
    ) -> Result<ApplyOutcome, ApplyError> {
        if env.base_version == Some(0) {
            Ok(ApplyOutcome::Applied {
                server_seq: None,
                new_version: Some(1),
            })
        } else {
            Ok(ApplyOutcome::Conflict {
                server_version: 0,
                server_snapshot: json!({"key": "receipt.footer", "value": "Server text", "version": 0}),
                reason: codes::VERSION,
            })
        }
    }
}

pub fn test_appliers() -> Appliers {
    Appliers::default()
        .with(Arc::new(TestFacts))
        .with(Arc::new(TestSettings))
}

/// A number from `t`'s business's own database; `sql` may take one `?`, an id.
pub fn count(s: &Cloud, t: &Tenant, sql: &str, id: Uuid) -> i64 {
    number(s, t, sql, vec![id.into()])
}

fn number(s: &Cloud, t: &Tenant, sql: &str, params: Vec<pos_cloud_db::Value>) -> i64 {
    s.business(t.business).unwrap().db.query(sql, params).unwrap()[0]
        .int(0)
        .unwrap()
}

/// Asserts `instance` matches `#/components/schemas/<name>` of the OpenAPI contract.
pub fn assert_matches_spec(name: &str, instance: &Value) {
    let validator = contract::Contract::load().validator(&format!("/components/schemas/{name}"));
    let errors: Vec<String> = validator
        .iter_errors(instance)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "does not match {name}: {errors:?}\n{instance}");
}

// ---------- facts (E17-T05) ----------

/// The production appliers (facts and master data).
pub fn fact_appliers() -> Appliers {
    Appliers::standard()
}

/// The end-of-day scenario's outbox (`tests/fixtures/sync/end_of_day.json`, written by
/// `pos-local-db/tests/end_of_day.rs`), moved to `t`'s business, register and location.
pub fn end_of_day(t: &Tenant) -> Vec<EventEnvelope> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/sync/end_of_day.json"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let original: Vec<EventEnvelope> = serde_json::from_str(&text).unwrap();
    let first = &original[0];
    let text = text
        .replace(&first.business_id.to_string(), &t.business.to_string())
        .replace(&first.register_id.to_string(), &t.register.to_string())
        .replace(&first.location_id.to_string(), &t.location.to_string());
    serde_json::from_str(&text).unwrap()
}

/// Another register (and device) of `t`'s business, at the same location.
pub async fn second_register(s: &Cloud, t: &Tenant) -> Tenant {
    let register = Uuid::now_v7();
    let (code, creds) = call(
        s,
        Method::POST,
        "/v1/devices/register",
        Some(&t.user_token),
        Some(json!({"businessId": t.business, "registerId": register, "registerName": "Till 2", "registerCode": "R02",
                    "locationId": t.location, "locationName": "Main", "installationId": Uuid::now_v7(),
                    "appVersion": "0.1.0", "osInfo": null})),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{creds}");
    let creds: Value = serde_json::from_str(&creds).unwrap();
    Tenant {
        register,
        device: creds["deviceId"].as_str().unwrap().parse().unwrap(),
        device_token: creds["accessToken"].as_str().unwrap().to_owned(),
        refresh_token: creds["refreshToken"].as_str().unwrap().to_owned(),
        ..t.clone()
    }
}

fn fact(
    t: &Tenant,
    seq: u64,
    event_type: &str,
    aggregate_type: &str,
    id: Uuid,
    payload: Value,
) -> EventEnvelope {
    EventEnvelope {
        event_id: Uuid::now_v7(),
        business_id: t.business,
        location_id: t.location,
        register_id: t.register,
        local_sequence: seq,
        event_type: event_type.into(),
        schema_version: 1,
        aggregate_type: aggregate_type.into(),
        aggregate_id: id.to_string(),
        base_version: None,
        occurred_at: "2026-11-05T09:14:03.120Z".into(),
        payload,
    }
}

fn movement(t: &Tenant, variant: Uuid, kind: &str, delta: i64, source: Value) -> Value {
    json!({"id": Uuid::now_v7(), "variantId": variant, "locationId": t.location, "bucket": "sellable",
           "movementType": kind, "delta": delta, "unitCost": null, "source": source, "actor": Uuid::now_v7(),
           "occurredAt": 1_793_000_000_000_i64, "businessDate": "2026-11-05"})
}

fn cash(amount: i64) -> Value {
    json!({"id": Uuid::now_v7(), "seq": 1, "kind": "cash", "amount": amount, "received": amount, "change": 0,
           "external_reference": null, "status": "confirmed", "confirmation": "operator"})
}

/// A one-line sale (no tax) of `qty_milli` of `variant` at `total`, paid in cash. Returns the
/// event, the sale id and its line id.
pub fn sale_event(
    t: &Tenant,
    seq: u64,
    variant: Uuid,
    qty_milli: i64,
    total: i64,
    mode: &str,
) -> (EventEnvelope, Uuid, Uuid) {
    let (sale, line) = (Uuid::now_v7(), Uuid::now_v7());
    let line_json = json!({"id": line, "lineNo": 1, "productId": Uuid::now_v7(), "variantId": variant, "name": "Cola",
        "variantLabel": "", "sku": null, "productType": "stock", "unit": "ea", "trackStock": true,
        "quantity": qty_milli, "unitPrice": total, "unitCost": null, "priceOverridden": false, "gross": total,
        "discount": null, "lineDiscount": 0, "orderDiscountAlloc": 0, "tax": 0, "taxLines": [], "total": total});
    let mut p = json!({"id": sale, "cartId": Uuid::now_v7(), "registerId": t.register, "locationId": t.location,
        "cashier": Uuid::now_v7(), "approver": null, "mode": mode, "receiptSeq": seq,
        "receiptNumber": format!("R-{seq}"), "occurredAt": 1_793_000_000_000_i64, "businessDate": "2026-11-05",
        "timezone": "Europe/London", "currency": {"code": "GBP", "exponent": 2}, "pricesIncludeTax": true,
        "orderDiscount": null, "subtotal": total, "lineDiscountTotal": 0, "orderDiscountTotal": 0, "taxTotal": 0,
        "taxBreakdown": [], "rounding": 0, "total": total, "tenderedTotal": total, "change": 0});
    p["lines"] = json!([line_json]);
    p["tenders"] = json!([cash(total)]);
    let source = json!({"type": "sale", "sale_id": sale, "line_id": line});
    p["stockMovements"] = json!([movement(t, variant, "sale", -qty_milli, source)]);
    (fact(t, seq, "sale.completed", "sale", sale, p), sale, line)
}

/// A return of `qty_milli` from a sale line, restocked, refunded in cash.
pub fn return_event(
    t: &Tenant,
    seq: u64,
    sale: Uuid,
    line: Uuid,
    variant: Uuid,
    qty_milli: i64,
    refund: i64,
) -> EventEnvelope {
    let (ret, ret_line) = (Uuid::now_v7(), Uuid::now_v7());
    let line_json = json!({"id": ret_line, "saleLineId": line, "productId": Uuid::now_v7(), "variantId": variant,
        "name": "Cola", "variantLabel": "", "unit": "ea", "trackStock": true, "quantity": qty_milli,
        "disposition": "restock", "refund": refund, "tax": 0, "unitCost": null});
    let mut p = json!({"id": ret, "originalSale": sale, "originalReceiptNumber": "R-1", "registerId": t.register,
        "locationId": t.location, "actor": Uuid::now_v7(), "approver": null, "receiptSeq": seq,
        "receiptNumber": format!("RT-{seq}"), "reason": "changed_mind", "note": null,
        "occurredAt": 1_793_000_000_000_i64, "businessDate": "2026-11-05", "timezone": "Europe/London",
        "currency": {"code": "GBP", "exponent": 2}, "subtotal": refund, "tax": 0, "total": refund});
    p["lines"] = json!([line_json]);
    p["refunds"] = json!([cash(refund)]);
    let source = json!({"type": "return", "return_id": ret, "line_id": ret_line});
    p["stockMovements"] = json!([movement(t, variant, "return_restock", qty_milli, source)]);
    fact(t, seq, "return.completed", "return", ret, p)
}

/// A goods receipt adding `qty_milli` of `variant`.
pub fn receipt_event(t: &Tenant, seq: u64, variant: Uuid, qty_milli: i64) -> EventEnvelope {
    let doc = Uuid::now_v7();
    let mut p = json!({"id": doc, "docType": "receipt", "documentSeq": seq, "documentNo": format!("GR-{seq}"),
        "registerId": t.register, "locationId": t.location, "actor": Uuid::now_v7(), "reason": null,
        "supplierName": null, "reference": null, "note": null, "occurredAt": 1_793_000_000_000_i64,
        "businessDate": "2026-11-05"});
    p["movements"] = json!([{"variantId": variant, "bucket": "sellable", "movementType": "receipt",
                             "delta": qty_milli, "unitCost": null}]);
    let source = json!({"type": "inventory_document", "document_id": doc});
    p["stockMovements"] = json!([movement(t, variant, "receipt", qty_milli, source)]);
    fact(t, seq, "inventory.document_posted", "inventory_document", doc, p)
}

/// A number from `t`'s business's own database.
pub fn business_count(s: &Cloud, t: &Tenant, sql: &str) -> i64 {
    number(s, t, sql, vec![])
}

// ---------- master data (E17-T06) ----------

/// A product payload (`product.upserted` v1) at `base + 1`: one variant, optionally with a
/// SKU and a barcode.
pub fn product_payload(
    id: Uuid,
    variant: Uuid,
    base: u64,
    name: &str,
    sku: Option<&str>,
    barcode: Option<&str>,
    archived: bool,
) -> Value {
    let barcodes: Vec<Value> = barcode
        .map(|b| {
            json!({"id": Uuid::now_v7(), "value": b, "raw": b, "symbology": "ean13", "qualifier": "primary",
                   "packQty": 1000})
        })
        .into_iter()
        .collect();
    let v = json!({"id": variant, "isDefault": true, "sku": sku, "options": {}, "price": 120, "cost": null,
                   "trackStock": true, "lowStockThreshold": null, "scanQty": 1000, "barcodes": barcodes,
                   "archived": false});
    let mut p = json!({"id": id, "name": name, "description": null, "categoryId": null, "productType": "stock",
                       "unit": "ea", "taxCategoryId": Uuid::nil(), "quickSelect": false, "archived": archived,
                       "version": base + 1});
    p["variants"] = json!([v]);
    p
}

/// `t`'s register edits a product from `base`.
pub fn product_event(t: &Tenant, seq: u64, base: u64, payload: Value) -> EventEnvelope {
    let id = payload["id"].as_str().unwrap().to_owned();
    EventEnvelope {
        event_id: Uuid::now_v7(),
        business_id: t.business,
        location_id: t.location,
        register_id: t.register,
        local_sequence: seq,
        event_type: "product.upserted".into(),
        schema_version: 1,
        aggregate_type: "product".into(),
        aggregate_id: id,
        base_version: Some(base),
        occurred_at: "2026-11-05T09:14:03.120Z".into(),
        payload,
    }
}
