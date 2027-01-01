//! The shop's clock. Days and times on screen are the shop's, as in its records and on its
//! receipts, wherever the computer thinks it is.

use chrono::{DateTime, NaiveDate, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use pos_domain::time::{Timestamp, parse_time_zone};
use std::cell::Cell;

thread_local! {
    /// The window's thread is the only one that shows times.
    static ZONE: Cell<Option<Tz>> = const { Cell::new(None) };
}

/// Goes by the zone of this name from now on. An unknown one leaves the computer's.
pub fn keep_to(zone: &str) {
    ZONE.set(parse_time_zone(zone).ok());
}

pub fn today() -> NaiveDate {
    day(now())
}

/// The engine's clock: a browser has no other.
fn now() -> DateTime<Utc> {
    let elapsed = std::time::Duration::from_secs_f64(nsh_core::time::unix_ms() / 1000.0);
    DateTime::UNIX_EPOCH + elapsed
}

/// The time of day it is.
pub fn time_now() -> String {
    written(now(), "%H:%M")
}

fn day(at: DateTime<Utc>) -> NaiveDate {
    local(at, |at| at.date_naive(), |at| at.date_naive())
}

fn local<R>(
    at: DateTime<Utc>,
    shop: impl FnOnce(DateTime<Tz>) -> R,
    computer: impl FnOnce(DateTime<chrono::Local>) -> R,
) -> R {
    match ZONE.get() {
        Some(zone) => shop(zone.from_utc_datetime(&at.naive_utc())),
        None => computer(at.with_timezone(&chrono::Local)),
    }
}

/// How far a zone is from Greenwich just now: "UTC+5:30".
pub fn offset_of(zone: &str) -> Option<String> {
    let minutes = parse_time_zone(zone)
        .ok()?
        .offset_from_utc_datetime(&now().naive_utc())
        .fix()
        .local_minus_utc()
        / 60;
    let (sign, size) = (if minutes < 0 { '−' } else { '+' }, minutes.unsigned_abs());
    Some(match size % 60 {
        0 => format!("UTC{sign}{}", size / 60),
        part => format!("UTC{sign}{}:{part:02}", size / 60),
    })
}

/// `at` as chrono's `pattern` writes it.
fn written(at: DateTime<Utc>, pattern: &str) -> String {
    local(
        at,
        |at| at.format(pattern).to_string(),
        |at| at.format(pattern).to_string(),
    )
}

/// How long ago it was, in whole minutes.
pub fn minutes_since(iso: &str) -> Option<u64> {
    let minutes = (now() - parsed(iso)?).num_minutes();
    Some(u64::try_from(minutes).unwrap_or_default())
}

fn parsed(iso: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso).ok().map(|at| at.to_utc())
}

/// The time of day of a moment the runtime wrote down.
pub fn time(iso: &str) -> Option<String> {
    parsed(iso).map(|at| written(at, "%H:%M"))
}

/// The time, with its date unless it was today.
pub fn moment(iso: &str) -> String {
    match parsed(iso) {
        Some(at) if day(at) == today() => written(at, "%H:%M"),
        Some(at) => written(at, "%Y-%m-%d %H:%M"),
        None => iso.to_owned(),
    }
}

/// A moment as its day and time.
pub fn when(at: Timestamp) -> String {
    at.to_datetime()
        .map(|at| written(at, "%Y-%m-%d %H:%M"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_days_are_the_shops() {
        keep_to("Asia/Colombo");
        // 19:00 UTC is half past midnight of the next day in Sri Lanka.
        assert_eq!(
            when(Timestamp::from_millis(1_766_862_000_000)),
            "2025-12-28 00:30"
        );
        assert_eq!(time("2025-12-27T19:00:00Z").as_deref(), Some("00:30"));
        assert_eq!(moment("2025-12-27T19:00:00Z"), "2025-12-28 00:30");
        let at = parsed("2025-12-27T19:00:00Z").unwrap();
        assert_eq!(day(at).to_string(), "2025-12-28");
        assert_eq!(moment("soon"), "soon");
        assert_eq!(offset_of("Asia/Colombo").as_deref(), Some("UTC+5:30"));
        assert_eq!(offset_of("Asia/Dubai").as_deref(), Some("UTC+4"));
        assert_eq!(offset_of("nowhere"), None);
    }
}
