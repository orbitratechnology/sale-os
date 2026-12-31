//! Fact appliers (E17-T05, SYN-009, PRD §11.1/§11.5, 07 §4): sales, returns, stock documents,
//! cash sessions and audit entries. Facts already happened, so they never conflict: a valid
//! fact is stored as sent, its stock movements update the balances (which may go negative, and
//! are then flagged), live sales and returns feed the daily rollup, and other registers see it
//! in the change feed. A fact that names another register or location, does not add up
//! (`SNAPSHOT_MISMATCH`) or is malformed is rejected; a return whose sale has not arrived yet
//! is transient (`ORIGINAL_SALE_PENDING`).

use super::{Appliers, ApplyError, ApplyOutcome, EventApplier};
use crate::business::DevicePrincipal;
use chrono::{DateTime, NaiveDate};
use pos_cloud_db::business::register_location;
use pos_cloud_db::facts::{self as db, DayDelta, Fact as Id, WentNegative};
use pos_cloud_db::sync::{NewChange, Source, append_change};
use pos_cloud_db::{Sql, now_ms};
use pos_sync::events::{Confirmation, SaleMode, StockMovementV1, TenderStatus, TenderV1};
use pos_sync::{EventEnvelope, Payload, codes, verify};
use serde_json::json;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;
use uuid::Uuid;

/// Adds every fact applier to `appliers`.
pub fn register(appliers: Appliers) -> Appliers {
    appliers
        .with(Arc::new(Fact("sale.completed")))
        .with(Arc::new(Fact("return.completed")))
        .with(Arc::new(Fact("inventory.document_posted")))
        .with(Arc::new(Fact("sale.payment_corrected")))
        .with(Arc::new(Fact("tax_invoice.issued")))
        .with(Arc::new(Fact("cash_session.opened")))
        .with(Arc::new(Fact("cash_session.movement")))
        .with(Arc::new(Fact("cash_session.closed")))
        .with(Arc::new(Fact("audit.recorded")))
}

fn invalid(detail: impl Into<String>) -> ApplyError {
    ApplyError::Rejected {
        code: codes::EVENT_INVALID,
        detail: detail.into(),
    }
}

fn refused(r: verify::Refusal) -> ApplyError {
    ApplyError::Rejected {
        code: r.code,
        detail: r.detail,
    }
}

/// The event's place in its register's order, which is where its payload is kept.
fn sequence(env: &EventEnvelope) -> i64 {
    i64::try_from(env.local_sequence).unwrap_or(i64::MAX)
}

/// The fact is this device's register's, at that register's location, and the envelope
/// describes it.
fn check_place(
    db: &dyn Sql,
    me: &DevicePrincipal,
    env: &EventEnvelope,
    register_id: Uuid,
    location_id: Option<Uuid>,
    fact_id: Uuid,
) -> Result<(), ApplyError> {
    if register_id != me.register_id {
        return Err(invalid("the fact is for another register"));
    }
    let at = register_location(db, register_id)?;
    let location = location_id.unwrap_or(env.location_id);
    if at != Some(location) || env.location_id != location {
        return Err(invalid("the fact is for another location"));
    }
    if env.aggregate_id != fact_id.to_string() {
        return Err(invalid("the envelope's aggregateId is not the fact's id"));
    }
    Ok(())
}

/// `YYYY-MM-DD` and nothing else: the figures are ordered and grouped by its text.
fn is_date(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d.to_string() == s)
}

fn check_times(times: &[i64], dates: &[&str]) -> Result<(), ApplyError> {
    if times
        .iter()
        .any(|t| DateTime::from_timestamp_millis(*t).is_none())
    {
        return Err(invalid("a time is out of range"));
    }
    if dates.iter().any(|d| !is_date(d)) {
        return Err(invalid("a business date is not YYYY-MM-DD"));
    }
    Ok(())
}

fn movement_times(ms: &[StockMovementV1]) -> (Vec<i64>, Vec<&str>) {
    (
        ms.iter().map(|m| m.occurred_at).collect(),
        ms.iter().map(|m| m.business_date.as_str()).collect(),
    )
}

/// Moves stock and flags balances that went negative.
fn move_stock(
    db: &dyn Sql,
    ms: &[StockMovementV1],
    register_id: Uuid,
    event_id: Uuid,
) -> Result<(), ApplyError> {
    let negative = db::move_stock(db, ms)?;
    for WentNegative {
        location_id,
        variant_id,
        on_hand_milli,
    } in negative
    {
        db::insert_flag(
            db,
            "negative_stock",
            variant_id,
            &json!({"locationId": location_id, "variantId": variant_id, "onHandMilli": on_hand_milli,
                    "registerId": register_id}),
            event_id,
            now_ms(),
        )?;
    }
    Ok(())
}

/// The change-feed row other registers pull.
fn feed(
    db: &dyn Sql,
    me: &DevicePrincipal,
    env: &EventEnvelope,
    aggregate_type: &str,
) -> Result<i64, ApplyError> {
    Ok(append_change(
        db,
        &NewChange {
            event_type: &env.event_type,
            schema_version: env.schema_version,
            aggregate_type,
            aggregate_id: &env.aggregate_id,
            version: None,
            kind: "fact",
            source: Source::Event {
                register_id: me.register_id,
                local_sequence: sequence(env),
            },
        },
    )?)
}

/// The tenders that count: money that changed hands.
fn confirmed(tenders: &[TenderV1]) -> impl Iterator<Item = &TenderV1> {
    tenders.iter().filter(|t| t.status == TenderStatus::Confirmed)
}

fn applied(server_seq: Option<i64>) -> Result<ApplyOutcome, ApplyError> {
    Ok(ApplyOutcome::Applied {
        server_seq,
        new_version: None,
    })
}

/// One applier per fact type; the payload decides what it does.
struct Fact(&'static str);

impl EventApplier for Fact {
    fn event_type(&self) -> &'static str {
        self.0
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
        let arrived = |fact, id| db::arrived(db, fact, id, me.register_id, sequence(env));
        match payload {
            Payload::SaleCompletedV1(s) => {
                check_place(db, me, env, s.register_id, Some(s.location_id), s.id)?;
                let (mut times, mut dates) = movement_times(&s.stock_movements);
                times.push(s.occurred_at);
                dates.push(&s.business_date);
                check_times(&times, &dates)?;
                verify::sale(s).map_err(refused)?;
                arrived(Id::Sale, s.id)?;
                db::receipt_used(db, s.register_id, s.receipt_seq, sequence(env))?;
                move_stock(db, &s.stock_movements, s.register_id, env.event_id)?;
                if s.mode == SaleMode::Sandbox {
                    // Practice sales are kept, but count nowhere and go to no other register.
                    return applied(None);
                }
                let delta = DayDelta {
                    sales_count: 1,
                    sales_total: s.total,
                    tax: s.tax_total,
                    discount: s.line_discount_total + s.order_discount_total,
                    ..DayDelta::default()
                };
                db::add_to_day(db, &s.business_date, s.register_id, delta)?;
                for t in confirmed(&s.tenders) {
                    db::add_to_tenders(db, &s.business_date, &t.kind, t.amount, false)?;
                }
                applied(Some(feed(db, me, env, "sale")?))
            }
            Payload::ReturnCompletedV1(r) => {
                check_place(db, me, env, r.register_id, Some(r.location_id), r.id)?;
                let (mut times, mut dates) = movement_times(&r.stock_movements);
                times.push(r.occurred_at);
                dates.push(&r.business_date);
                check_times(&times, &dates)?;
                verify::return_(r).map_err(refused)?;
                let Some(sale) = db::sale(db, r.original_sale)? else {
                    // Sold on another register that has not synced yet: try again later.
                    return Err(ApplyError::Transient {
                        code: codes::ORIGINAL_SALE_PENDING,
                        detail: format!("sale {} has not arrived yet", r.original_receipt_number),
                    });
                };
                let sold: BTreeMap<Uuid, i64> = sale.lines.iter().map(|l| (l.id, l.quantity)).collect();
                let mut back: BTreeMap<Uuid, i64> = BTreeMap::new();
                for l in &r.lines {
                    if !sold.contains_key(&l.sale_line_id) {
                        return Err(invalid("a return line names a line of another sale"));
                    }
                    *back.entry(l.sale_line_id).or_default() += l.quantity;
                }
                arrived(Id::Return, r.id)?;
                move_stock(db, &r.stock_movements, r.register_id, env.event_id)?;
                for (line, quantity) in back {
                    let returned = db::add_returned(db, line, quantity)?;
                    if returned > sold[&line] {
                        // On two registers offline, more came back than was sold: it happened;
                        // flag it.
                        db::insert_flag(
                            db,
                            "over_return",
                            line,
                            &json!({"saleId": r.original_sale, "saleLineId": line, "soldMilli": sold[&line],
                                    "returnedMilli": returned, "returnId": r.id}),
                            env.event_id,
                            now_ms(),
                        )?;
                    }
                }
                let delta = DayDelta {
                    returns_count: 1,
                    refunds_total: r.total,
                    ..DayDelta::default()
                };
                db::add_to_day(db, &r.business_date, r.register_id, delta)?;
                if sale.mode != SaleMode::Sandbox {
                    for t in confirmed(&r.refunds) {
                        db::add_to_tenders(db, &r.business_date, &t.kind, t.amount, true)?;
                    }
                }
                applied(Some(feed(db, me, env, "return")?))
            }
            Payload::DocumentPostedV1(d) => {
                check_place(db, me, env, d.register_id, Some(d.location_id), d.id)?;
                let (mut times, mut dates) = movement_times(&d.stock_movements);
                times.push(d.occurred_at);
                dates.push(&d.business_date);
                check_times(&times, &dates)?;
                verify::document(d).map_err(refused)?;
                arrived(Id::Document, d.id)?;
                move_stock(db, &d.stock_movements, d.register_id, env.event_id)?;
                applied(Some(feed(db, me, env, "inventory_document")?))
            }
            Payload::CashSessionOpenedV1(c) => {
                check_place(db, me, env, c.register_id, Some(c.location_id), c.session.id)?;
                check_times(&[c.session.opened_at], &[&c.session.business_date])?;
                if c.session.opening_float < 0 {
                    return Err(invalid("the opening float is negative"));
                }
                arrived(Id::DrawerOpened, c.session.id)?;
                applied(Some(feed(db, me, env, "cash_session")?))
            }
            Payload::CashSessionMovementV1(c) => {
                let m = &c.movement;
                check_place(db, me, env, c.register_id, None, m.session_id)?;
                check_times(&[m.made_at], &[])?;
                if m.amount <= 0 {
                    return Err(invalid("a cash movement needs an amount"));
                }
                match db::register_of(db, Id::DrawerOpened, m.session_id)? {
                    Some(r) if r == c.register_id => {}
                    Some(_) => return Err(invalid("the session was opened on another register")),
                    None => return Err(invalid("cash moved in a session that was never opened")),
                }
                if db::register_of(db, Id::DrawerClosed, m.session_id)?.is_some() {
                    return Err(invalid("cash moved in a session that was closed"));
                }
                arrived(Id::DrawerMoved, m.id)?;
                applied(Some(feed(db, me, env, "cash_session")?))
            }
            Payload::SalePaymentCorrectedV1(c) => {
                let correction = &c.correction;
                check_place(db, me, env, c.register_id, None, correction.sale_id)?;
                check_times(&[correction.made_at], &[])?;
                // A register sends its events in order: the sale is here.
                let Some(sale) = db::sale(db, correction.sale_id)? else {
                    return Err(invalid("a payment of a sale that never happened"));
                };
                let paid = sale.tenders.iter().find(|t| t.id == correction.tender_id);
                if sale.register_id != c.register_id
                    || correction.from == correction.to
                    || !paid.is_some_and(|t| {
                        t.status == TenderStatus::Confirmed
                            && t.confirmation == Confirmation::Operator
                            && t.amount == correction.amount
                    })
                {
                    return Err(invalid("a correction of a payment that is not like that"));
                }
                arrived(Id::PaymentCorrected, correction.id)?;
                if sale.mode == SaleMode::Sandbox {
                    return applied(None);
                }
                db::correct_tender(
                    db,
                    &sale.business_date,
                    (&correction.from, &correction.to),
                    correction.amount,
                )?;
                applied(Some(feed(db, me, env, "sale")?))
            }
            Payload::TaxInvoiceIssuedV1(t) => {
                let invoice = &t.invoice;
                check_place(db, me, env, t.register_id, None, invoice.sale_id)?;
                check_times(&[invoice.issued_at], &[])?;
                let Some(sale) = db::sale(db, invoice.sale_id)? else {
                    return Err(invalid("a tax invoice of a sale that never happened"));
                };
                if sale.register_id != t.register_id {
                    return Err(invalid("a tax invoice of another register's sale"));
                }
                if t.value_of_supply + t.vat != t.total || t.vat <= 0 || t.vat != sale.tax_total {
                    return Err(ApplyError::Rejected {
                        code: codes::SNAPSHOT_MISMATCH,
                        detail: "the tax invoice does not add up to its sale".into(),
                    });
                }
                arrived(Id::TaxInvoice, invoice.id)?;
                // It is of no use to the other tills.
                applied(None)
            }
            Payload::CashSessionClosedV1(c) => {
                check_place(db, me, env, c.register_id, None, c.session.id)?;
                check_times(&[c.session.closed_at], &[])?;
                if c.session.counted - c.session.expected != c.session.variance {
                    return Err(ApplyError::Rejected {
                        code: codes::SNAPSHOT_MISMATCH,
                        detail: "variance is not counted less expected".into(),
                    });
                }
                match db::register_of(db, Id::DrawerOpened, c.session.id)? {
                    Some(r) if r == c.register_id => {}
                    Some(_) => return Err(invalid("the session was opened on another register")),
                    None => return Err(invalid("closing a session that was never opened")),
                }
                arrived(Id::DrawerClosed, c.session.id)?;
                applied(Some(feed(db, me, env, "cash_session")?))
            }
            Payload::AuditRecordedV1(a) => {
                if env.aggregate_id != a.audit_id.to_string() {
                    return Err(invalid("the envelope's aggregateId is not the audit id"));
                }
                arrived(Id::Audit, a.audit_id)?;
                // The local log of one register: kept for the owner, not sent to the others.
                applied(None)
            }
            _ => Err(invalid(format!("{} is not a fact", env.event_type))),
        }
    }
}
