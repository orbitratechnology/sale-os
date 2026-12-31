//! Sync ingestion (E17-T04, ADR-010): each register's acknowledged sequence, the inbox that
//! makes sending an event twice harmless, and the feed the other registers pull.

use crate::sql::{DbError, Sql};
use serde_json::Value as Json;
use uuid::Uuid;

/// The register's acknowledged sequence (0 before its first push).
pub fn ack(db: &dyn Sql, register_id: Uuid) -> Result<i64, DbError> {
    db.query(
        "SELECT ack_sequence FROM registers WHERE register_id = ?",
        vec![register_id.into()],
    )?
    .first()
    .map_or(Ok(0), |r| r.int(0))
}

/// Moves the acknowledged sequence, only ever forwards.
pub fn set_ack(db: &dyn Sql, register_id: Uuid, sequence: i64, now: i64) -> Result<(), DbError> {
    let moved = db.query(
        "UPDATE registers SET ack_sequence = ?2, last_push_at = ?3
          WHERE register_id = ?1 AND ack_sequence < ?2 RETURNING 1",
        vec![register_id.into(), sequence.into(), now.into()],
    )?;
    if moved.is_empty() {
        return Err(DbError::Failed(format!(
            "the acknowledged sequence of {register_id} would not move forward to {sequence}"
        )));
    }
    Ok(())
}

/// What the inbox holds for an event already handled.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxEntry {
    pub register_id: Uuid,
    pub local_sequence: i64,
    pub payload_sha256: Vec<u8>,
    pub result: Json,
}

pub fn inbox_entry(db: &dyn Sql, event_id: Uuid) -> Result<Option<InboxEntry>, DbError> {
    db.query(
        "SELECT register_id, local_sequence, payload_sha256, result FROM inbox WHERE event_id = ?",
        vec![event_id.into()],
    )?
    .first()
    .map(|r| {
        Ok(InboxEntry {
            register_id: r.uuid(0)?,
            local_sequence: r.int(1)?,
            payload_sha256: r.blob(2)?,
            result: r.json(3)?,
        })
    })
    .transpose()
}

/// A handled event, recorded in the same transaction as its outcome.
pub struct NewInboxEntry<'a> {
    pub register_id: Uuid,
    pub local_sequence: i64,
    pub event_id: Uuid,
    pub event_type: &'a str,
    pub schema_version: u32,
    pub aggregate_type: &'a str,
    pub aggregate_id: &'a str,
    pub base_version: Option<i64>,
    pub occurred_at: i64,
    pub payload: &'a Json,
    pub payload_sha256: &'a [u8],
    /// `applied`, `conflict` or `rejected`.
    pub status: &'a str,
    pub result: &'a Json,
}

pub fn insert_inbox(db: &dyn Sql, e: &NewInboxEntry<'_>, now: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO inbox (register_id, local_sequence, event_id, event_type, schema_version, aggregate_type,
                            aggregate_id, base_version, occurred_at, received_at, payload_sha256, status, result,
                            payload)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        vec![
            e.register_id.into(),
            e.local_sequence.into(),
            e.event_id.into(),
            e.event_type.into(),
            i64::from(e.schema_version).into(),
            e.aggregate_type.into(),
            e.aggregate_id.into(),
            e.base_version.into(),
            e.occurred_at.into(),
            now.into(),
            e.payload_sha256.into(),
            e.status.into(),
            e.result.into(),
            e.payload.into(),
        ],
    )
    .map(|_| ())
}

/// Where a change came from.
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// A register's event, recorded in the inbox by the same transaction.
    Event { register_id: Uuid, local_sequence: i64 },
    /// The cloud itself, with the aggregate as it is now.
    Cloud(&'a Json),
}

/// One row of the change feed.
pub struct NewChange<'a> {
    /// The event type and schema version the snapshot follows.
    pub event_type: &'a str,
    pub schema_version: u32,
    pub aggregate_type: &'a str,
    pub aggregate_id: &'a str,
    pub version: Option<i64>,
    /// `upsert`, `archive` or `fact`.
    pub kind: &'a str,
    pub source: Source<'a>,
}

/// Appends to the feed; returns its `server_seq`. A business's database runs one transaction
/// at a time, so rows appear in order and a register that has read row `n` misses none below it.
pub fn append_change(db: &dyn Sql, c: &NewChange<'_>) -> Result<i64, DbError> {
    let (register, sequence, snapshot) = match c.source {
        Source::Event {
            register_id,
            local_sequence,
        } => (Some(register_id), Some(local_sequence), None),
        Source::Cloud(s) => (None, None, Some(s)),
    };
    db.query(
        "INSERT INTO feed (event_type, schema_version, aggregate_type, aggregate_id, version, change_kind,
                           register_id, local_sequence, snapshot)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING server_seq",
        vec![
            c.event_type.into(),
            i64::from(c.schema_version).into(),
            c.aggregate_type.into(),
            c.aggregate_id.into(),
            c.version.into(),
            c.kind.into(),
            register.into(),
            sequence.into(),
            snapshot.into(),
        ],
    )?
    .first()
    .map_or(Err(DbError::Failed("no feed row".into())), |r| r.int(0))
}

/// Leaves a gap in the feed's numbers: after a backup took the database's place, registers have seen
/// numbers that would otherwise be given out again for something else. The row in between says
/// nothing new: the business as it is.
pub fn skip_ahead(db: &dyn Sql) -> Result<(), DbError> {
    /// More than any shop writes between two backups.
    const GAP: i64 = 100_000_000;
    db.query(
        "INSERT INTO feed (server_seq, event_type, schema_version, aggregate_type, aggregate_id, version, change_kind,
                           snapshot)
         SELECT (SELECT max(server_seq) FROM feed) + ?, 'business.updated', 1, kind, id, version, 'upsert', snapshot
           FROM master WHERE kind = 'business' AND snapshot IS NOT NULL AND EXISTS (SELECT 1 FROM feed) LIMIT 1",
        vec![GAP.into()],
    )
    .map(drop)
}

/// One row of the feed, as a register pulls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub server_seq: i64,
    pub event_type: String,
    pub schema_version: i64,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub version: Option<i64>,
    pub change_kind: String,
    pub origin_register: Option<Uuid>,
    pub snapshot: Json,
}

/// Up to `limit` rows after `after`, in order.
pub fn changes_after(db: &dyn Sql, after: i64, limit: i64) -> Result<Vec<Change>, DbError> {
    db.query(
        "SELECT f.server_seq, f.event_type, f.schema_version, f.aggregate_type, f.aggregate_id, f.version,
                f.change_kind, f.register_id, coalesce(f.snapshot, i.payload)
           FROM feed f
           LEFT JOIN inbox i ON i.register_id = f.register_id AND i.local_sequence = f.local_sequence
          WHERE f.server_seq > ? ORDER BY f.server_seq LIMIT ?",
        vec![after.into(), limit.into()],
    )?
    .iter()
    .map(|r| {
        Ok(Change {
            server_seq: r.int(0)?,
            event_type: r.text(1)?,
            schema_version: r.int(2)?,
            aggregate_type: r.text(3)?,
            aggregate_id: r.text(4)?,
            version: r.opt_int(5)?,
            change_kind: r.text(6)?,
            origin_register: r.opt_uuid(7)?,
            snapshot: r.json(8)?,
        })
    })
    .collect()
}

/// The feed's current end (0 when empty).
pub fn feed_position(db: &dyn Sql) -> Result<i64, DbError> {
    db.query("SELECT coalesce(max(server_seq), 0) FROM feed", vec![])?
        .first()
        .map_or(Ok(0), |r| r.int(0))
}

/// One of a register's own events, as the inbox holds it (E19-T03).
#[derive(Clone, Debug, PartialEq)]
pub struct OwnEvent {
    pub event_id: Uuid,
    pub local_sequence: i64,
    pub event_type: String,
    pub schema_version: i64,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub base_version: Option<i64>,
    pub occurred_at: i64,
    pub status: String,
    pub payload: Json,
}

/// A register's own events after `after`, in sequence order (at most `limit`).
pub fn own_events(db: &dyn Sql, register_id: Uuid, after: i64, limit: i64) -> Result<Vec<OwnEvent>, DbError> {
    db.query(
        "SELECT event_id, local_sequence, event_type, schema_version, aggregate_type, aggregate_id, base_version,
                occurred_at, status, payload
           FROM inbox WHERE register_id = ? AND local_sequence > ? ORDER BY local_sequence LIMIT ?",
        vec![register_id.into(), after.into(), limit.into()],
    )?
    .iter()
    .map(|r| {
        Ok(OwnEvent {
            event_id: r.uuid(0)?,
            local_sequence: r.int(1)?,
            event_type: r.text(2)?,
            schema_version: r.int(3)?,
            aggregate_type: r.text(4)?,
            aggregate_id: r.text(5)?,
            base_version: r.opt_int(6)?,
            occurred_at: r.int(7)?,
            status: r.text(8)?,
            payload: r.json(9)?,
        })
    })
    .collect()
}
