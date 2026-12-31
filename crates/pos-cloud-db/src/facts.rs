//! Facts (E17-T05): what registers report as having happened. The event itself is the record,
//! in the inbox; here are the index of what has arrived, the stock balances, the daily figures
//! and the flags raised for an owner. The applier has already checked the payload
//! (`pos_sync::verify`).

use crate::sql::{DbError, Sql};
use pos_sync::Payload;
use pos_sync::events::{SaleCompletedV1, StockBucket, StockMovementV1};
use pos_sync::pull::StockOnHand;
use serde::Serialize;
use uuid::Uuid;

/// A kind of fact with an id of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Sale,
    Return,
    Document,
    DrawerOpened,
    DrawerMoved,
    DrawerClosed,
    PaymentCorrected,
    TaxInvoice,
    Audit,
}

impl Fact {
    fn name(self) -> &'static str {
        match self {
            Fact::Sale => "sale",
            Fact::Return => "return",
            Fact::Document => "document",
            Fact::DrawerOpened => "drawer_opened",
            Fact::DrawerMoved => "drawer_moved",
            Fact::DrawerClosed => "drawer_closed",
            Fact::PaymentCorrected => "payment_corrected",
            Fact::TaxInvoice => "tax_invoice",
            Fact::Audit => "audit",
        }
    }
}

/// The wire name of an enum value (`"card_external"`).
fn tag<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

/// Notes that a fact arrived in the register's event `sequence`. [`DbError::Taken`] when one
/// with this id already has.
pub fn arrived(db: &dyn Sql, fact: Fact, id: Uuid, register_id: Uuid, sequence: i64) -> Result<(), DbError> {
    note(db, fact.name(), &id.to_string(), register_id, sequence)
}

/// Notes a register's receipt number, which it may use once.
pub fn receipt_used(db: &dyn Sql, register_id: Uuid, receipt: u64, sequence: i64) -> Result<(), DbError> {
    note(
        db,
        "receipt",
        &format!("{register_id}:{receipt}"),
        register_id,
        sequence,
    )
}

fn note(db: &dyn Sql, kind: &str, id: &str, register_id: Uuid, sequence: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO facts (kind, id, register_id, local_sequence) VALUES (?, ?, ?, ?)",
        vec![kind.into(), id.into(), register_id.into(), sequence.into()],
    )
    .map(|_| ())
}

/// The register a fact came from, if it has arrived.
pub fn register_of(db: &dyn Sql, fact: Fact, id: Uuid) -> Result<Option<Uuid>, DbError> {
    db.query(
        "SELECT register_id FROM facts WHERE kind = ? AND id = ?",
        vec![fact.name().into(), id.into()],
    )?
    .first()
    .map(|r| r.uuid(0))
    .transpose()
}

/// A sale, as its register sent it, if it has arrived.
pub fn sale(db: &dyn Sql, sale_id: Uuid) -> Result<Option<SaleCompletedV1>, DbError> {
    let rows = db.query(
        "SELECT i.schema_version, i.payload FROM facts f JOIN inbox i USING (register_id, local_sequence)
          WHERE f.kind = 'sale' AND f.id = ?",
        vec![sale_id.into()],
    )?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let version = u32::try_from(r.int(0)?).unwrap_or(0);
    match pos_sync::parse_payload("sale.completed", version, &r.json(1)?) {
        Ok(Payload::SaleCompletedV1(s)) => Ok(Some(*s)),
        Ok(_) => Err(DbError::Failed(format!("{sale_id} is not a sale"))),
        Err(e) => Err(DbError::Failed(format!("sale {sale_id}: {e}"))),
    }
}

/// Adds to what has come back of a sale line; returns the total, over every register.
pub fn add_returned(db: &dyn Sql, sale_line_id: Uuid, quantity_milli: i64) -> Result<i64, DbError> {
    one(
        db,
        "INSERT INTO returned (sale_line_id, quantity_milli) VALUES (?, ?)
         ON CONFLICT (sale_line_id) DO UPDATE SET quantity_milli = quantity_milli + excluded.quantity_milli
         RETURNING quantity_milli",
        vec![sale_line_id.into(), quantity_milli.into()],
    )
}

fn one(db: &dyn Sql, sql: &str, params: Vec<crate::Value>) -> Result<i64, DbError> {
    db.query(sql, params)?
        .first()
        .map_or_else(|| Err(DbError::Failed("no row came back".into())), |r| r.int(0))
}

// ---------- stock ----------

/// A sellable balance that these movements took below zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WentNegative {
    pub location_id: Uuid,
    pub variant_id: Uuid,
    pub on_hand_milli: i64,
}

/// Moves the balances; returns the sellable ones that went from zero or more to below zero.
pub fn move_stock(db: &dyn Sql, movements: &[StockMovementV1]) -> Result<Vec<WentNegative>, DbError> {
    let mut negative = Vec::new();
    for m in movements {
        let bucket = tag(&m.bucket);
        let on_hand = one(
            db,
            "INSERT INTO balances (location_id, variant_id, bucket, on_hand_milli) VALUES (?, ?, ?, ?)
             ON CONFLICT (location_id, variant_id, bucket)
             DO UPDATE SET on_hand_milli = on_hand_milli + excluded.on_hand_milli RETURNING on_hand_milli",
            vec![
                m.location_id.into(),
                m.variant_id.into(),
                bucket.as_str().into(),
                m.delta.into(),
            ],
        )?;
        if bucket == "sellable" && on_hand < 0 && on_hand - m.delta >= 0 {
            negative.push(WentNegative {
                location_id: m.location_id,
                variant_id: m.variant_id,
                on_hand_milli: on_hand,
            });
        }
    }
    Ok(negative)
}

/// All there is in stock now.
pub fn stock(db: &dyn Sql) -> Result<Vec<StockOnHand>, DbError> {
    db.query(
        "SELECT location_id, variant_id, bucket, on_hand_milli FROM balances WHERE on_hand_milli <> 0",
        vec![],
    )?
    .iter()
    .map(|r| {
        Ok(StockOnHand {
            location_id: r.uuid(0)?,
            variant_id: r.uuid(1)?,
            bucket: match r.text(2)?.as_str() {
                "damaged" => StockBucket::Damaged,
                _ => StockBucket::Sellable,
            },
            on_hand: r.int(3)?,
        })
    })
    .collect()
}

/// An item with less than nothing in stock: something was sold, or counted, wrong.
#[derive(Debug, Clone, PartialEq)]
pub struct BelowZero {
    pub location_id: Uuid,
    pub variant_id: Uuid,
    pub on_hand_milli: i64,
    /// The product's snapshot, as the registers have it; `None`: it has not arrived.
    pub product: Option<serde_json::Value>,
    /// When it last went below zero, in milliseconds, and at which register.
    pub since: Option<i64>,
    pub register_code: Option<String>,
}

/// What is below zero now, the furthest first.
pub fn below_zero(db: &dyn Sql, limit: i64) -> Result<Vec<BelowZero>, DbError> {
    let mut all = db
        .query(
            "SELECT b.location_id, b.variant_id, b.on_hand_milli,
               (SELECT max(f.created_at) FROM flags f
                 WHERE f.kind = 'negative_stock' AND f.subject_id = b.variant_id),
               (SELECT r.code FROM flags f JOIN registers r ON r.register_id = f.detail ->> 'registerId'
                 WHERE f.kind = 'negative_stock' AND f.subject_id = b.variant_id
                 ORDER BY f.flag_id DESC LIMIT 1)
             FROM balances b WHERE b.bucket = 'sellable' AND b.on_hand_milli < 0
             ORDER BY b.on_hand_milli, b.variant_id LIMIT ?1",
            vec![limit.into()],
        )?
        .iter()
        .map(|r| {
            Ok(BelowZero {
                location_id: r.uuid(0)?,
                variant_id: r.uuid(1)?,
                on_hand_milli: r.int(2)?,
                product: None,
                since: r.opt_int(3)?,
                register_code: r.opt_text(4)?,
            })
        })
        .collect::<Result<Vec<_>, DbError>>()?;
    if all.is_empty() {
        return Ok(all);
    }
    // Variants are inside their product's snapshot: one look through the catalogue finds them all.
    let ids: Vec<String> = all.iter().map(|b| b.variant_id.to_string()).collect();
    let ids = serde_json::to_string(&ids).unwrap_or_default();
    for r in db.query(
        "SELECT v.value ->> 'id', m.snapshot FROM master m, json_each(m.snapshot, '$.variants') v
          WHERE m.kind = 'product' AND m.snapshot IS NOT NULL
            AND v.value ->> 'id' IN (SELECT value FROM json_each(?1))",
        vec![ids.into()],
    )? {
        let (id, product) = (r.uuid(0)?, r.json::<serde_json::Value>(1)?);
        for b in all.iter_mut().filter(|b| b.variant_id == id) {
            b.product = Some(product.clone());
        }
    }
    Ok(all)
}

/// A balance, in milli-units (0 when never moved).
pub fn balance(db: &dyn Sql, location_id: Uuid, variant_id: Uuid, bucket: &str) -> Result<i64, DbError> {
    db.query(
        "SELECT on_hand_milli FROM balances WHERE location_id = ? AND variant_id = ? AND bucket = ?",
        vec![location_id.into(), variant_id.into(), bucket.into()],
    )?
    .first()
    .map_or(Ok(0), |r| r.int(0))
}

// ---------- flags and daily figures ----------

pub fn insert_flag(
    db: &dyn Sql,
    kind: &str,
    subject_id: Uuid,
    detail: &serde_json::Value,
    event_id: Uuid,
    now: i64,
) -> Result<(), DbError> {
    db.query(
        "INSERT INTO flags (kind, subject_id, detail, event_id, created_at) VALUES (?, ?, ?, ?, ?)",
        vec![
            kind.into(),
            subject_id.into(),
            detail.into(),
            event_id.into(),
            now.into(),
        ],
    )
    .map(|_| ())
}

/// What one fact adds to a day's figures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayDelta {
    pub sales_count: i64,
    pub sales_total: i64,
    pub tax: i64,
    pub discount: i64,
    pub returns_count: i64,
    pub refunds_total: i64,
}

pub fn add_to_day(db: &dyn Sql, business_date: &str, register_id: Uuid, d: DayDelta) -> Result<(), DbError> {
    db.query(
        "INSERT INTO sales_by_day (business_date, register_id, sales_count, sales_total, tax, discount,
                                   returns_count, refunds_total)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (business_date, register_id) DO UPDATE SET
           sales_count = sales_count + excluded.sales_count, sales_total = sales_total + excluded.sales_total,
           tax = tax + excluded.tax, discount = discount + excluded.discount,
           returns_count = returns_count + excluded.returns_count,
           refunds_total = refunds_total + excluded.refunds_total",
        vec![
            business_date.into(),
            register_id.into(),
            d.sales_count.into(),
            d.sales_total.into(),
            d.tax.into(),
            d.discount.into(),
            d.returns_count.into(),
            d.refunds_total.into(),
        ],
    )
    .map(|_| ())
}

/// Adds one confirmed tender of a sale, or one confirmed refund, to a day's figures.
pub fn add_to_tenders<K: Serialize>(
    db: &dyn Sql,
    business_date: &str,
    kind: &K,
    amount: i64,
    refund: bool,
) -> Result<(), DbError> {
    let (taken, refunded) = if refund { (0, 1) } else { (1, 0) };
    db.query(
        "INSERT INTO tenders_by_day (business_date, kind, taken_count, taken_total, refunded_count, refunded_total)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (business_date, kind) DO UPDATE SET
           taken_count = taken_count + excluded.taken_count, taken_total = taken_total + excluded.taken_total,
           refunded_count = refunded_count + excluded.refunded_count,
           refunded_total = refunded_total + excluded.refunded_total",
        vec![
            business_date.into(),
            tag(kind).into(),
            taken.into(),
            (taken * amount).into(),
            refunded.into(),
            (refunded * amount).into(),
        ],
    )
    .map(|_| ())
}

/// Counts one payment of a day as another kind than it was recorded.
pub fn correct_tender<K: Serialize>(
    db: &dyn Sql,
    business_date: &str,
    (from, to): (&K, &K),
    amount: i64,
) -> Result<(), DbError> {
    for (kind, count) in [(from, -1), (to, 1)] {
        db.query(
            "INSERT INTO tenders_by_day (business_date, kind, taken_count, taken_total, refunded_count, refunded_total)
             VALUES (?, ?, ?, ?, 0, 0)
             ON CONFLICT (business_date, kind) DO UPDATE SET
               taken_count = taken_count + excluded.taken_count, taken_total = taken_total + excluded.taken_total",
            vec![
                business_date.into(),
                tag(kind).into(),
                count.into(),
                (count * amount).into(),
            ],
        )?;
    }
    Ok(())
}
