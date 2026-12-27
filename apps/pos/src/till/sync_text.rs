//! The cloud's state in words (E17-T09).

use super::state::Till;
use crate::clock;
use crate::ui::{self, Tone};
use nsh_core::LiveRegion;
use nsh_core::prelude::*;
use pos_domain::SaleId;
use pos_runtime::api;
use pos_runtime::api::sync::SyncStatusDto;
use std::time::Duration;

pub fn indicator(s: &SyncStatusDto) -> String {
    match s.indicator.as_str() {
        "synced" => match s.last_push_ok_at.as_deref().and_then(clock::time) {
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

/// Why the cloud refused a record, and what happens now.
pub fn refusal(code: Option<&str>) -> String {
    match code {
        Some("SNAPSHOT_MISMATCH") => t!("sync.the_cloud_checked_the_totals_of"),
        Some("EVENT_INVALID") => t!("sync.the_cloud_could_not_accept_this"),
        Some("EVENT_VERSION_UNSUPPORTED") => t!("sync.the_cloud_does_not_understand_this"),
        Some("EVENT_ID_REUSED") => t!("sync.this_record_has_the_same_identity"),
        _ => t!("sync.the_cloud_refused_this_record_it"),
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

/// Where one sale is, followed until the cloud has it.
pub fn mark(till: Till, id: SaleId, practice: bool) -> impl IntoElement {
    let state = signal(None::<String>);
    spawn(async move {
        loop {
            if let Ok(now) = till
                .ask(move |s| async move { api::sync::sale_sync_state(&s, id).await })
                .await
            {
                let waiting = now.state == "pending";
                state.set(Some(now.state));
                if !waiting {
                    break;
                }
            }
            timer(Duration::from_secs(3)).await;
        }
    });
    ui::muted(move || {
        let says = state.with(|s| sale(s.as_deref()));
        if practice {
            format!("{says} · {}", t!("common.sandbox"))
        } else {
            says
        }
    })
    .accessibility_live_region(|| LiveRegion::Polite)
}
