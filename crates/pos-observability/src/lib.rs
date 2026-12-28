//! Structured, privacy-safe logging (E01-T04, PRD §13 "logs must redact access tokens, PINs
//! and personal data not required for diagnostics").
//!
//! - One JSON object per line: `ts`, `level`, `target`, `message`, event fields, the fields
//!   of every enclosing span, and process-wide context set with [`set_context`]
//!   (e.g. `register_id`).
//! - Fields whose *name* looks secret (`pin`, `password`, `token`, …) are written as
//!   `"[REDACTED]"`, whatever their value.
//! - Any string value is scanned for card-number-like digit runs (13–19 digits passing the
//!   Luhn check), which are masked: card data must never reach a log (PAY-005).
//! - Files roll daily and only the newest `retention_days` files are kept.

#[cfg(not(target_arch = "wasm32"))]
mod install;
mod layer;
mod redact;

#[cfg(not(target_arch = "wasm32"))]
pub use install::{LogConfig, LogGuard, LogInitError, init};
pub use layer::{JsonLayer, capture_json_lines};
pub use redact::{REDACTED, is_secret_field, mask_card_numbers};

use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

static CONTEXT: OnceLock<RwLock<BTreeMap<&'static str, String>>> = OnceLock::new();

fn context() -> &'static RwLock<BTreeMap<&'static str, String>> {
    CONTEXT.get_or_init(Default::default)
}

/// Adds a field to every subsequent log line, e.g. `set_context("register_id", id)`.
pub fn set_context(key: &'static str, value: impl ToString) {
    if let Ok(mut map) = context().write() {
        map.insert(key, value.to_string());
    }
}

pub(crate) fn context_snapshot() -> BTreeMap<&'static str, String> {
    context().read().map(|m| m.clone()).unwrap_or_default()
}
