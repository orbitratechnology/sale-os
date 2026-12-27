//! The cloud's state in words (E17-T09).

use crate::ui::Tone;
use chrono::{DateTime, Local, NaiveDate};
use nsh_core::prelude::*;
use pos_runtime::api::sync::SyncStatusDto;

pub fn indicator(s: &SyncStatusDto) -> String {
    match s.indicator.as_str() {
        "synced" => match s.last_push_ok_at.as_deref().and_then(clock) {
            Some(time) => t!("sync.synced_last_at_time", time = time),
            None => t!("sync.synced"),
        },
        "pending" => t!("sync.sync_pending_n", n = s.pending),
        "offline" => t!("sync.offline_n_pending", n = s.pending),
        "attention" => {
            let mut what = Vec::new();
            match s.conflicts {
                0 => {}
                1 => what.push(t!("sync.1_conflict")),
                n => what.push(t!("sync.n_conflicts", n = n)),
            }
            if s.rejected > 0 {
                what.push(t!("sync.n_refused", n = s.rejected));
            }
            if what.is_empty() {
                t!("sync.attention_needed")
            } else {
                t!("sync.attention_needed_what", what = what.join(", "))
            }
        }
        "revoked" => t!("sync.device_revoked_saved_on_this_computer"),
        "update_required" => t!("sync.update_required_saved_on_this_computer"),
        _ => t!("common.not_linked_saved_on_this_computer"),
    }
}

pub fn tone(s: &SyncStatusDto) -> Tone {
    match s.indicator.as_str() {
        "synced" => Tone::Good,
        "attention" | "revoked" | "update_required" => Tone::Danger,
        "offline" => Tone::Warning,
        _ => Tone::Neutral,
    }
}

/// Where one sale is (AT-13).
pub fn sale(state: Option<&str>) -> String {
    match state {
        None => t!("common.saved_on_this_device"),
        Some("synced") => t!("sync.synced"),
        Some("pending") => t!("sync.saved_on_this_device_sync_pending"),
        Some("attention") => t!("sync.saved_on_this_device_the_cloud"),
        Some(_) => t!("sync.saved_on_this_device_not_linked"),
    }
}

/// The time of day here of a moment the runtime wrote down.
pub fn clock(iso: &str) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&Local);
    Some(at.format("%H:%M").to_string())
}

/// The time, with its date unless it was today.
pub fn moment(iso: &str) -> String {
    match DateTime::parse_from_rfc3339(iso) {
        Ok(at) => {
            let at = at.with_timezone(&Local);
            let today: NaiveDate = Local::now().date_naive();
            if at.date_naive() == today {
                at.format("%H:%M").to_string()
            } else {
                at.format("%Y-%m-%d %H:%M").to_string()
            }
        }
        Err(_) => iso.to_owned(),
    }
}
