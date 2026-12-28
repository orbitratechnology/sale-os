//! Sign-in rate limiting (E16-T03): per key (an address or an email), 5 attempts a minute;
//! beyond that the key is blocked for a minute, then 2, 4, 8… (at most an hour) while it keeps
//! going. An attempt while blocked writes nothing, so hammering costs no database rows.

use crate::sql::{DbError, Sql, transaction};

pub const PER_WINDOW: i64 = 5;
pub const WINDOW_MS: i64 = 60_000;
pub const MAX_BLOCK_MS: i64 = 3_600_000;

/// Counts an attempt for `key`. `Some(ms)`: it must wait that long first.
pub fn attempt(db: &dyn Sql, key: &str, now: i64) -> Result<Option<i64>, DbError> {
    transaction(db, || {
        let rows = db.query(
            "SELECT window_start, count, blocked_until, strikes FROM attempts WHERE key = ?",
            vec![key.into()],
        )?;
        let (mut start, mut count, blocked, mut strikes) = match rows.first() {
            Some(r) => (r.int(0)?, r.int(1)?, r.opt_int(2)?, r.int(3)?),
            None => (now, 0, None, 0),
        };
        if let Some(until) = blocked.filter(|u| *u > now) {
            return Ok(Some(until - now));
        }
        if now - start >= WINDOW_MS {
            // A full window without too many attempts forgives earlier strikes.
            strikes = 0;
            start = now;
            count = 0;
        }
        count += 1;
        let mut wait = None;
        let mut until = None;
        if count > PER_WINDOW {
            strikes += 1;
            let block = WINDOW_MS
                .saturating_mul(1 << (strikes - 1).min(10))
                .min(MAX_BLOCK_MS);
            wait = Some(block);
            until = Some(now + block);
            start = now + block;
            count = 0;
        }
        db.query(
            "INSERT INTO attempts (key, window_start, count, blocked_until, strikes) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (key) DO UPDATE SET window_start = ?2, count = ?3, blocked_until = ?4, strikes = ?5",
            vec![key.into(), start.into(), count.into(), until.into(), strikes.into()],
        )?;
        Ok(wait)
    })
}

/// Whether nothing counted here matters any more, so that it can all be removed.
pub fn forgettable(db: &dyn Sql, now: i64) -> Result<bool, DbError> {
    let made = db.query(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'attempts'",
        vec![],
    )?;
    if made.is_empty() {
        return Ok(true);
    }
    // While a key is blocked its window starts when the block ends.
    let open = db.query(
        "SELECT 1 FROM attempts WHERE window_start > ? LIMIT 1",
        vec![(now - WINDOW_MS).into()],
    )?;
    Ok(open.is_empty())
}
