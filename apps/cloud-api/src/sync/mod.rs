//! Sync ingestion (E17-T04, SYN-005/006, ADR-010): `POST /v1/sync/events` and
//! `GET /v1/sync/ack`.
//!
//! A register's events are applied in its `localSequence` order, each in its own transaction.
//! A business answers one request step at a time and nothing here waits, so two pushes never
//! interleave within an event. Per event:
//!
//! 1. Already in the inbox: the same envelope gets `duplicate` with the first outcome; a
//!    different envelope under that id is refused (`EVENT_ID_REUSED`, an integrity alert).
//! 2. Not `ack + 1`: `out_of_order` with the expected sequence; the batch stops.
//! 3. An unknown type or a newer schema version: `rejected: EVENT_VERSION_UNSUPPORTED`, not
//!    recorded and not acknowledged, so the client keeps the event and sends it again once
//!    the server supports it; the batch stops.
//! 4. Otherwise the applier runs. What it wrote, the outcome in the inbox and the ack moving to
//!    this event are one transaction. A conflict or a rejection first undoes that transaction,
//!    and is then recorded, with the ack, in one of its own. A transient failure undoes
//!    everything and stops the batch.
//!
//! The response's `ackSequence` is read after the loop: everything up to it is committed.

use crate::Problem;
use crate::business::{Business, DevicePrincipal};
use crate::devices::same_tenant;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use pos_cloud_db::sync::{self as db, NewInboxEntry};
use pos_cloud_db::{DbError, Sql, now_ms, transaction};
use pos_domain::ErrorCode;
use pos_sync::envelope::{MAX_PUSH_BYTES, MAX_PUSH_EVENTS};
use pos_sync::{
    AckResponse, EventEnvelope, EventResult, Payload, PayloadError, PushRequest, PushResponse, ResultStatus,
    codes,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

pub mod facts;
pub mod master;
pub mod pull;

pub(crate) fn routes() -> Router<Business> {
    Router::new()
        // Room above the 2 MB contract limit, so an oversized push gets a problem, not a reset.
        .route(
            "/sync/events",
            post(push).layer(DefaultBodyLimit::max(MAX_PUSH_BYTES + 64 * 1024)),
        )
        .route("/sync/ack", get(ack))
        .route("/sync/changes", get(pull::changes))
        .route("/sync/bootstrap", get(pull::bootstrap))
        .route("/sync/replay", get(pull::replay))
}

// ---------- appliers ----------

/// What applying an event did.
#[derive(Clone, Debug, PartialEq)]
pub enum ApplyOutcome {
    Applied {
        /// The change-feed row written for it, if any.
        server_seq: Option<i64>,
        /// Master data: the aggregate's version now.
        new_version: Option<u64>,
    },
    /// Master data edited from an old version (or a uniqueness clash): nothing changed.
    Conflict {
        server_version: u64,
        server_snapshot: Value,
        /// One of the conflict codes in [`pos_sync::codes`].
        reason: &'static str,
    },
}

#[derive(Debug)]
pub enum ApplyError {
    /// Permanent: recorded, acknowledged, and shown in the client's repair queue.
    Rejected { code: &'static str, detail: String },
    /// Try again later: nothing is recorded and the batch stops here.
    Transient { code: &'static str, detail: String },
}

impl From<DbError> for ApplyError {
    fn from(e: DbError) -> Self {
        // A key that is taken, a broken rule or a number out of range is the event's fault.
        if e.is_final() {
            return ApplyError::Rejected {
                code: codes::EVENT_INVALID,
                detail: match e {
                    DbError::Taken(_) => "something with this id or number was already recorded".into(),
                    e => format!("the event breaks a rule of the cloud data: {e}"),
                },
            };
        }
        tracing::error!(error = %e, "applier database error");
        ApplyError::Transient {
            code: codes::SERVER_BUSY,
            detail: "database error".into(),
        }
    }
}

/// Applies one event type to the cloud tables (E17-T05 facts, E17-T06 master data).
pub trait EventApplier: Send + Sync {
    fn event_type(&self) -> &'static str;
    /// The (upcast) schema versions it handles.
    fn supported_versions(&self) -> RangeInclusive<u32>;
    /// Runs inside the event's transaction.
    fn apply(
        &self,
        db: &dyn Sql,
        me: &DevicePrincipal,
        env: &EventEnvelope,
        payload: &Payload,
    ) -> Result<ApplyOutcome, ApplyError>;
}

/// The appliers by event type.
#[derive(Clone, Default)]
pub struct Appliers(HashMap<&'static str, Arc<dyn EventApplier>>);

impl Appliers {
    /// The production set: facts (E17-T05) and master data (E17-T06), every type in the
    /// catalogue. A type without an applier (one added to the catalogue before its applier
    /// is deployed) gets `transient: APPLIER_UNAVAILABLE`, so clients keep it and retry.
    pub fn standard() -> Self {
        master::register(facts::register(Self::default()))
    }

    pub fn with(mut self, a: Arc<dyn EventApplier>) -> Self {
        self.0.insert(a.event_type(), a);
        self
    }

    fn get(&self, event_type: &str) -> Option<&Arc<dyn EventApplier>> {
        self.0.get(event_type)
    }
}

// ---------- the push ----------

/// The longest payload one event may have: a row of a Durable Object holds 2 MB.
const MAX_PAYLOAD_BYTES: usize = 1_800_000;

fn too_large(what: String) -> Problem {
    Problem::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        ErrorCode::ValidationFailed,
        "Push too large",
        Some(what),
    )
}

async fn push(
    me: DevicePrincipal,
    State(b): State<Business>,
    body: Bytes,
) -> Result<Json<PushResponse>, Problem> {
    if body.len() > MAX_PUSH_BYTES {
        return Err(too_large(format!("at most {MAX_PUSH_BYTES} bytes per push")));
    }
    let req: PushRequest = serde_json::from_slice(&body).map_err(|e| Problem::validation(e.to_string()))?;
    if req.events.len() > MAX_PUSH_EVENTS {
        return Err(too_large(format!("at most {MAX_PUSH_EVENTS} events per push")));
    }
    same_tenant(&me, None, Some(req.register_id))?;
    for e in &req.events {
        same_tenant(&me, Some(e.business_id), Some(e.register_id))?;
    }
    // Most pushes are far below it as a whole; only then is each payload measured.
    if body.len() > MAX_PAYLOAD_BYTES
        && req
            .events
            .iter()
            .any(|e| e.payload.to_string().len() > MAX_PAYLOAD_BYTES)
    {
        return Err(too_large(format!("at most {MAX_PAYLOAD_BYTES} bytes per event")));
    }
    let mut results = Vec::with_capacity(req.events.len());
    for env in &req.events {
        let (result, stop) = match ingest_one(&*b.db, &me, &b.appliers, env) {
            Ok(step) => step,
            Err(e) => {
                tracing::error!(error = %e, event_id = %env.event_id, "sync ingestion failed");
                let r = EventResult::new(env.event_id, env.local_sequence, ResultStatus::Transient)
                    .with_code(codes::SERVER_BUSY, None);
                (r, true)
            }
        };
        results.push(result);
        if stop {
            break;
        }
    }
    let ack = db::ack(&*b.db, me.register_id)?;
    Ok(Json(PushResponse {
        ack_sequence: u64::try_from(ack).unwrap_or(0),
        server_time: now_rfc3339(),
        results,
    }))
}

/// Why an event's transaction was undone.
enum Undone {
    Apply(ApplyError),
    /// Nothing changed; recorded afterwards.
    Conflict(ApplyOutcome),
    /// Recording it failed.
    Database(DbError),
}

impl From<ApplyError> for Undone {
    fn from(e: ApplyError) -> Self {
        Undone::Apply(e)
    }
}

impl From<DbError> for Undone {
    fn from(e: DbError) -> Self {
        Undone::Database(e)
    }
}

/// One event. Returns its result and whether the batch stops.
fn ingest_one(
    db: &dyn Sql,
    me: &DevicePrincipal,
    appliers: &Appliers,
    env: &EventEnvelope,
) -> Result<(EventResult, bool), DbError> {
    let hash = envelope_hash(env);
    let seq = i64::try_from(env.local_sequence).unwrap_or(i64::MAX);
    let result = |status| EventResult::new(env.event_id, env.local_sequence, status);

    if let Some(entry) = db::inbox_entry(db, env.event_id)? {
        let same = entry.payload_sha256 == hash
            && entry.register_id == env.register_id
            && entry.local_sequence == seq;
        if !same {
            tracing::error!(
                alert = "sync.event_id_reused",
                event_id = %env.event_id,
                register_id = %me.register_id,
                device_id = %me.device_id,
                "an event id was reused for a different event"
            );
            let r = result(ResultStatus::Rejected).with_code(
                codes::EVENT_ID_REUSED,
                Some("This event id was already used for a different event".into()),
            );
            return Ok((r, true));
        }
        let mut r: EventResult =
            serde_json::from_value(entry.result).map_err(|e| DbError::Failed(e.to_string()))?;
        r.original_status = Some(r.status);
        r.status = ResultStatus::Duplicate;
        return Ok((r, false));
    }
    let ack = db::ack(db, me.register_id)?;
    if seq != ack + 1 {
        let mut r = result(ResultStatus::OutOfOrder);
        r.expected_sequence = Some(u64::try_from(ack + 1).unwrap_or(1));
        return Ok((r, true));
    }

    let clean = without_nul(env).map_err(|e| DbError::Failed(e.to_string()))?;
    // Recorded outcomes need a valid timestamp to store; an envelope without one is invalid.
    let occurred_at = chrono::DateTime::parse_from_rfc3339(&env.occurred_at).map(|t| t.timestamp_millis());
    let invalid = |detail: String| ApplyError::Rejected {
        code: codes::EVENT_INVALID,
        detail,
    };
    let checked = match (
        &occurred_at,
        pos_sync::parse_payload(&env.event_type, env.schema_version, &env.payload),
    ) {
        (_, Err(PayloadError::UnknownType(_) | PayloadError::UnsupportedVersion { .. })) => {
            let r = result(ResultStatus::Rejected).with_code(
                codes::EVENT_VERSION_UNSUPPORTED,
                Some(format!(
                    "{} v{} is not supported by this server yet",
                    env.event_type, env.schema_version
                )),
            );
            return Ok((r, true));
        }
        // Now or later, it could not be stored as it is.
        _ if clean.is_some() => Err(invalid("text cannot hold the NUL character".into())),
        (Err(_), _) => Err(invalid("occurredAt is not an RFC 3339 time".into())),
        (_, Err(e @ PayloadError::Invalid { .. })) => Err(invalid(e.to_string())),
        (Ok(_), Ok(payload)) => envelope_consistent(env).map(|()| payload),
    };

    let now = now_ms();
    let entry = clean.as_ref().unwrap_or(env);
    let record = |r: &EventResult, status: &str| -> Result<(), DbError> {
        let stored = serde_json::to_value(r).map_err(|e| DbError::Failed(e.to_string()))?;
        db::insert_inbox(
            db,
            &NewInboxEntry {
                register_id: entry.register_id,
                local_sequence: seq,
                event_id: entry.event_id,
                event_type: &entry.event_type,
                schema_version: entry.schema_version,
                aggregate_type: &entry.aggregate_type,
                aggregate_id: &entry.aggregate_id,
                base_version: entry.base_version.and_then(|v| i64::try_from(v).ok()),
                // Rejected for a bad time: stored with the receipt time instead.
                occurred_at: *occurred_at.as_ref().unwrap_or(&now),
                payload: &entry.payload,
                payload_sha256: &hash,
                status,
                result: &stored,
            },
            now,
        )?;
        db::set_ack(db, me.register_id, seq, now)
    };

    let applied = checked.map_err(Undone::Apply).and_then(|payload| {
        let version = pos_sync::events::current_version(&env.event_type).unwrap_or(env.schema_version);
        let applier = appliers
            .get(&env.event_type)
            .filter(|a| a.supported_versions().contains(&version))
            .ok_or_else(|| ApplyError::Transient {
                code: codes::APPLIER_UNAVAILABLE,
                detail: format!("{} cannot be applied by this server yet", env.event_type),
            })?;
        transaction(db, || {
            match applier.apply(db, me, env, &payload)? {
                ApplyOutcome::Applied {
                    server_seq,
                    new_version,
                } => {
                    let mut r = result(ResultStatus::Applied);
                    r.server_seq = server_seq;
                    r.server_version = new_version;
                    record(&r, "applied")?;
                    Ok(r)
                }
                // A conflict changes nothing: undo whatever the applier wrote.
                conflict @ ApplyOutcome::Conflict { .. } => Err(Undone::Conflict(conflict)),
            }
        })
    });
    let (r, status) = match applied {
        Ok(r) => return Ok((r, false)),
        Err(Undone::Database(e)) => return Err(e),
        Err(Undone::Apply(ApplyError::Transient { code, detail })) => {
            let r = result(ResultStatus::Transient).with_code(code, Some(detail));
            return Ok((r, true));
        }
        Err(Undone::Apply(ApplyError::Rejected { code, detail })) => (
            result(ResultStatus::Rejected).with_code(code, Some(detail)),
            "rejected",
        ),
        Err(Undone::Conflict(ApplyOutcome::Conflict {
            server_version,
            server_snapshot,
            reason,
        })) => {
            let mut r = result(ResultStatus::Conflict).with_code(reason, None);
            r.server_version = Some(server_version);
            r.server_snapshot = Some(server_snapshot);
            (r, "conflict")
        }
        Err(Undone::Conflict(ApplyOutcome::Applied { .. })) => {
            return Err(DbError::Failed("an applied event was undone".into()));
        }
    };
    transaction(db, || record(&r, status))?;
    Ok((r, false))
}

/// The event as the inbox can record it, when it holds a NUL character somewhere.
fn without_nul(env: &EventEnvelope) -> serde_json::Result<Option<EventEnvelope>> {
    let text = serde_json::to_string(env)?;
    if !crate::nul_text::in_json(&text) {
        return Ok(None);
    }
    serde_json::from_str(&crate::nul_text::replaced(&text)).map(Some)
}

/// Envelope rules the payload schema cannot see: master events carry `baseVersion`, facts
/// never do (ADR-011).
fn envelope_consistent(env: &EventEnvelope) -> Result<(), ApplyError> {
    let master = pos_sync::events::is_master(&env.event_type);
    if master == env.base_version.is_some() {
        Ok(())
    } else {
        Err(ApplyError::Rejected {
            code: codes::EVENT_INVALID,
            detail: if master {
                "a master-data event needs baseVersion".into()
            } else {
                "a fact event has no baseVersion".into()
            },
        })
    }
}

/// SHA-256 of the envelope as canonical JSON (keys sorted at every level), so the same event
/// hashes the same however its JSON was laid out.
pub fn envelope_hash(env: &EventEnvelope) -> Vec<u8> {
    fn canonical(v: &Value, out: &mut String) {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                out.push('{');
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String(k.clone()).to_string());
                    out.push(':');
                    canonical(&m[k], out);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    canonical(x, out);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut s = String::new();
    canonical(&serde_json::to_value(env).unwrap_or(Value::Null), &mut s);
    Sha256::digest(s.as_bytes()).to_vec()
}

fn now_rfc3339() -> String {
    crate::devices::rfc3339(now_ms())
}

// ---------- the ack ----------

async fn ack(me: DevicePrincipal, State(b): State<Business>) -> Result<Json<AckResponse>, Problem> {
    let ack = db::ack(&*b.db, me.register_id)?;
    Ok(Json(AckResponse {
        register_id: me.register_id,
        ack_sequence: u64::try_from(ack).unwrap_or(0),
        server_time: now_rfc3339(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env(payload: Value) -> EventEnvelope {
        EventEnvelope {
            event_id: uuid::Uuid::nil(),
            business_id: uuid::Uuid::nil(),
            location_id: uuid::Uuid::nil(),
            register_id: uuid::Uuid::nil(),
            local_sequence: 1,
            event_type: "audit.recorded".into(),
            schema_version: 1,
            aggregate_type: "audit".into(),
            aggregate_id: "x".into(),
            base_version: None,
            occurred_at: "2026-11-05T09:14:03.120Z".into(),
            payload,
        }
    }

    #[test]
    fn the_hash_ignores_key_order_but_not_content() {
        let a = env(serde_json::from_str(r#"{"a":1,"b":{"c":2,"d":[1,2]}}"#).unwrap());
        let b = env(serde_json::from_str(r#"{"b":{"d":[1,2],"c":2},"a":1}"#).unwrap());
        let c = env(json!({"a": 1, "b": {"c": 2, "d": [2, 1]}}));
        assert_eq!(envelope_hash(&a), envelope_hash(&b));
        assert_ne!(envelope_hash(&a), envelope_hash(&c));
        let mut d = a.clone();
        d.local_sequence = 2;
        assert_ne!(envelope_hash(&a), envelope_hash(&d));
    }

    #[test]
    fn master_events_need_a_base_version_and_facts_refuse_one() {
        let mut e = env(json!({}));
        assert!(envelope_consistent(&e).is_ok());
        e.base_version = Some(0);
        assert!(envelope_consistent(&e).is_err());
        e.event_type = "product.upserted".into();
        assert!(envelope_consistent(&e).is_ok());
        e.base_version = None;
        assert!(envelope_consistent(&e).is_err());
    }
}
