//! What registers pull (E17-T07, SYN-002/008): `GET /v1/sync/changes` (the change feed after
//! a cursor) and `GET /v1/sync/bootstrap` (every master aggregate's current snapshot, paged).
//!
//! The bootstrap is not one database snapshot: an aggregate edited while the pages are read
//! may appear at either version. That is safe because the register then pulls the feed from
//! the `snapshotCursor` taken before the first page, and applies a change only when it is
//! newer than what it holds.

use crate::Problem;
use crate::business::{Business, DevicePrincipal};
use crate::extract::ApiQuery;
use axum::Json;
use axum::extract::State;
use pos_cloud_db::business::record_unsent;
use pos_cloud_db::facts::stock;
use pos_cloud_db::master::{Kind, snapshot_page};
use pos_cloud_db::sync::{ack, changes_after, feed_position, own_events};
use pos_cloud_db::{DbError, now_ms, transaction};
use pos_sync::pull::{
    BootstrapEntity, BootstrapPage, Change, ChangeKind, ChangesResponse, ReplayPage, ReplayedEvent,
    StockTaken, cursor, parse_cursor,
};
use serde::Deserialize;

/// Changes per pull, by default and at most.
const CHANGES_DEFAULT: i64 = 500;
const CHANGES_MAX: i64 = 1000;
/// Aggregates per bootstrap page, by default and at most.
const PAGE_DEFAULT: i64 = 2000;
const PAGE_MAX: i64 = 5000;

#[derive(Deserialize)]
pub struct ChangesQuery {
    cursor: Option<String>,
    limit: Option<i64>,
    /// How many of its events the register still holds that the cloud has not accepted
    /// (E14-T05); recorded for the consolidated report's completeness.
    unsent: Option<i64>,
}

pub async fn changes(
    me: DevicePrincipal,
    State(b): State<Business>,
    ApiQuery(q): ApiQuery<ChangesQuery>,
) -> Result<Json<ChangesResponse>, Problem> {
    let after = match q.cursor.as_deref() {
        // From the start. An empty cursor is not one this server issued.
        None => 0,
        Some(c) => {
            parse_cursor(c).ok_or_else(|| Problem::validation("cursor is not one this server issued"))?
        }
    };
    let limit = q.limit.unwrap_or(CHANGES_DEFAULT);
    if !(1..=CHANGES_MAX).contains(&limit) {
        return Err(Problem::validation(format!("limit is 1 to {CHANGES_MAX}")));
    }
    if let Some(n) = q.unsent {
        if n < 0 {
            return Err(Problem::validation("unsent is negative"));
        }
        record_unsent(&*b.db, me.register_id, n, now_ms())?;
    }
    let mut rows = changes_after(&*b.db, after, limit + 1)?;
    let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let next = rows.last().map_or(after, |r| r.server_seq);
    let changes = rows
        .into_iter()
        .map(|r| Change {
            server_seq: r.server_seq,
            aggregate_type: r.aggregate_type,
            aggregate_id: r.aggregate_id,
            version: r.version.and_then(|v| u64::try_from(v).ok()),
            kind: match r.change_kind.as_str() {
                "archive" => ChangeKind::Archive,
                "fact" => ChangeKind::Fact,
                _ => ChangeKind::Upsert,
            },
            origin_register_id: r.origin_register,
            event_type: r.event_type,
            schema_version: u32::try_from(r.schema_version).unwrap_or(1),
            snapshot: r.snapshot,
        })
        .collect();
    Ok(Json(ChangesResponse {
        changes,
        next_cursor: cursor(next),
        has_more,
    }))
}

#[derive(Deserialize)]
pub struct BootstrapQuery {
    page: Option<String>,
    size: Option<i64>,
}

/// Where a bootstrap page starts: the snapshot's feed position, the aggregate kind (an index
/// into [`Kind::BOOTSTRAP_ORDER`]) and the last id already sent of that kind.
struct PageToken {
    snapshot: i64,
    kind: usize,
    after: String,
}

impl PageToken {
    fn encode(&self) -> String {
        format!("v1:{}:{}:{}", self.snapshot, self.kind, self.after)
    }

    fn decode(s: &str) -> Option<Self> {
        let mut parts = s.strip_prefix("v1:")?.splitn(3, ':');
        let snapshot = parts.next()?.parse().ok().filter(|n: &i64| *n >= 0)?;
        let kind = parts
            .next()?
            .parse()
            .ok()
            .filter(|k: &usize| *k < Kind::BOOTSTRAP_ORDER.len())?;
        let after = parts.next()?.to_owned();
        Some(Self {
            snapshot,
            kind,
            after,
        })
    }
}

pub async fn bootstrap(
    me: DevicePrincipal,
    State(b): State<Business>,
    ApiQuery(q): ApiQuery<BootstrapQuery>,
) -> Result<Json<BootstrapPage>, Problem> {
    let size = q.size.unwrap_or(PAGE_DEFAULT);
    if !(1..=PAGE_MAX).contains(&size) {
        return Err(Problem::validation(format!("size is 1 to {PAGE_MAX}")));
    }
    let (stock, mut at) = match q.page.as_deref() {
        None | Some("") => {
            // Of one moment: whatever moves after it is in the feed after this position.
            let (stock, snapshot) = transaction(&*b.db, || {
                let stock = StockTaken {
                    ack_sequence: u64::try_from(ack(&*b.db, me.register_id)?).unwrap_or(0),
                    items: stock(&*b.db)?,
                };
                Ok::<_, DbError>((stock, feed_position(&*b.db)?))
            })?;
            let start = PageToken {
                snapshot,
                kind: 0,
                after: String::new(),
            };
            (Some(stock), start)
        }
        Some(p) => {
            let at = PageToken::decode(p)
                .ok_or_else(|| Problem::validation("page is not one this server issued"))?;
            (None, at)
        }
    };
    let mut entities = Vec::new();
    let mut next_page = None;
    while at.kind < Kind::BOOTSTRAP_ORDER.len() {
        let kind = Kind::BOOTSTRAP_ORDER[at.kind];
        let room = size - i64::try_from(entities.len()).unwrap_or(i64::MAX);
        let rows = snapshot_page(&*b.db, kind, &at.after, room)?;
        let full = i64::try_from(rows.len()).unwrap_or(i64::MAX) == room;
        if let Some((last, ..)) = rows.last() {
            at.after = last.clone();
        }
        entities.extend(rows.into_iter().map(|(id, version, snapshot)| BootstrapEntity {
            aggregate_type: kind.aggregate_type().into(),
            aggregate_id: id,
            event_type: kind.event_type().into(),
            schema_version: 1,
            version: u64::try_from(version).unwrap_or(0),
            snapshot,
        }));
        if full {
            // The page is full: there may be more of this kind.
            next_page = Some(at.encode());
            break;
        }
        at.kind += 1;
        at.after.clear();
    }
    Ok(Json(BootstrapPage {
        snapshot_cursor: cursor(at.snapshot),
        entities,
        next_page,
        stock,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_tokens_round_trip_and_reject_anything_else() {
        let t = PageToken {
            snapshot: 9,
            kind: 3,
            after: "0190f0c2-aaaa:with:colons".into(),
        };
        let back = PageToken::decode(&t.encode()).unwrap();
        assert_eq!(
            (back.snapshot, back.kind, back.after.as_str()),
            (9, 3, "0190f0c2-aaaa:with:colons")
        );
        for bad in ["", "v1:9", "v1:9:99:", "v2:9:1:", "v1:-1:0:"] {
            assert!(PageToken::decode(bad).is_none(), "{bad}");
        }
    }
}

const REPLAY_DEFAULT: i64 = 200;
const REPLAY_MAX: i64 = 500;

#[derive(Deserialize)]
pub struct ReplayQuery {
    after: i64,
    limit: Option<i64>,
}

/// `GET /v1/sync/replay` (E19-T03): the calling register's own events after `after`, as it
/// pushed them, with what the cloud did with each. Only ever the token's own register.
pub async fn replay(
    me: DevicePrincipal,
    State(b): State<Business>,
    ApiQuery(q): ApiQuery<ReplayQuery>,
) -> Result<Json<ReplayPage>, Problem> {
    if q.after < 0 {
        return Err(Problem::validation("after is 0 or more"));
    }
    let limit = q.limit.unwrap_or(REPLAY_DEFAULT);
    if !(1..=REPLAY_MAX).contains(&limit) {
        return Err(Problem::validation(format!("limit is 1 to {REPLAY_MAX}")));
    }
    let mut rows = own_events(&*b.db, me.register_id, q.after, limit + 1)?;
    let ack = ack(&*b.db, me.register_id)?;
    let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let mut events = Vec::with_capacity(rows.len());
    for r in rows {
        events.push(ReplayedEvent {
            event_id: r.event_id,
            local_sequence: u64::try_from(r.local_sequence).unwrap_or(0),
            event_type: r.event_type,
            schema_version: u32::try_from(r.schema_version).unwrap_or(1),
            occurred_at: crate::devices::rfc3339(r.occurred_at),
            aggregate_type: r.aggregate_type,
            aggregate_id: r.aggregate_id,
            base_version: r.base_version.and_then(|v| u64::try_from(v).ok()),
            payload: r.payload,
            status: r.status,
        });
    }
    Ok(Json(ReplayPage {
        events,
        ack_sequence: u64::try_from(ack).unwrap_or(0),
        has_more,
    }))
}
