//! PAY-005 / E19-T05: no card number gets in through a user interface. Every operation of
//! `api` that takes text checks its arguments before it does anything: text or a number anywhere in them holding a Luhn-valid run
//! of 13–19 digits (spaces and dashes ignored) is refused with `CARD_DATA_REJECTED`, and the
//! command never sees it. So no card number can reach the database, the outbox, a receipt or
//! the logs, whichever free-text field it is typed into. The refusal names the field, never
//! the value.
//!
//! Scanned codes (`raw`, `barcode` for a product made from a scan, and `card` for a staff card) and search text
//! (`query`), and the names of photo files (`files`: barcodes, or a camera's date and time) are different: about one EAN-13 barcode in
//! ten also passes Luhn. There, card *swipes* are refused (magnetic-stripe track data, as a
//! keyboard-wedge reader types it) and so are 15–19 digit Luhn runs (no retail barcode is that
//! long: GTINs are at most 14 digits). PINs and the cloud password are never stored or logged,
//! so they are not checked.

use crate::ApiError;
use pos_domain::ErrorCode;
use pos_domain::settlement::looks_like_card_number;
use serde_json::Value;

/// Keys holding a scan or a search (see the module comment).
const SCANNED: &[&str] = &["raw", "query", "barcode", "files", "card"];
/// Keys never stored or logged.
const UNCHECKED: &[&str] = &[
    "pin",
    "ownerPin",
    "password",
    "newPin",
    "currentPin",
    "recoveryKey",
];

/// Identifiers the app made itself (UUIDs, backup file names with a millisecond time, epoch
/// milliseconds): never typed, and a 13-digit time passes Luhn one time in ten.
pub fn is_identifier(key: &str, value: &str) -> bool {
    key == "id"
        || key.ends_with("Id")
        || key.ends_with("Ids")
        || key.ends_with("Ms")
        || uuid::Uuid::try_parse(value).is_ok()
}

/// Magnetic-stripe track 1 (`%B<pan>^`) or track 2 (`;<pan>=`) as a reader types it.
fn looks_like_track_data(text: &str) -> bool {
    let track = |start: &str, end: char| {
        text.match_indices(start).any(|(i, _)| {
            let rest = &text[i + start.len()..];
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            (12..=19).contains(&digits) && rest[digits..].starts_with(end)
        })
    };
    track("%B", '^') || track("%b", '^') || track(";", '=')
}

fn long_card_run(text: &str) -> bool {
    let joined: String = text.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    joined
        .split(|c: char| !c.is_ascii_digit())
        .any(|run| run.len() >= 15 && looks_like_card_number(run))
}

/// The path (`input.lines[2].note`) of the first string that looks like card data.
pub fn find(value: &Value) -> Option<String> {
    fn walk(v: &Value, path: &str, key: &str) -> Option<String> {
        match v {
            Value::String(s) => {
                let bad = if UNCHECKED.contains(&key) || is_identifier(key, s) {
                    false
                } else if SCANNED.contains(&key) {
                    looks_like_track_data(s) || long_card_run(s)
                } else {
                    looks_like_card_number(s) || looks_like_track_data(s)
                };
                bad.then(|| path.to_owned())
            }
            // An amount or a quantity: a card number typed there is digits like any other.
            Value::Number(n) => {
                let digits = n.to_string();
                (!is_identifier(key, &digits) && looks_like_card_number(&digits)).then(|| path.to_owned())
            }
            Value::Array(items) => items
                .iter()
                .enumerate()
                .find_map(|(i, x)| walk(x, &format!("{path}[{i}]"), key)),
            Value::Object(map) => map.iter().find_map(|(k, x)| {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                walk(x, &p, k)
            }),
            _ => None,
        }
    }
    walk(value, "", "")
}

/// The refusal for a command whose arguments hold card data at `path`.
pub fn refusal(cmd: &str, path: &str) -> ApiError {
    tracing::warn!(command = cmd, field = path, "card data refused");
    let mut e = ApiError::coded(
        ErrorCode::CardDataRejected,
        "That looks like a card number. Card numbers must never be typed into Sale OS: take card payments on the card terminal.",
    );
    e.details = Some(Box::new(crate::error::ErrorDetails {
        field: Some(path.to_owned()),
        ..Default::default()
    }));
    e
}

/// Refuses an operation whose arguments (camelCase keys, as [`find`] expects) hold card data.
pub fn check(operation: &str, args: &Value) -> Result<(), ApiError> {
    match find(args) {
        Some(path) => Err(refusal(operation, &path)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAN: &str = "4111 1111 1111 1111";

    #[test]
    fn card_numbers_anywhere_are_found_by_path() {
        assert_eq!(find(&json!({"name": "Tea"})), None);
        assert_eq!(
            find(&json!({"input": {"name": PAN}})).as_deref(),
            Some("input.name")
        );
        assert_eq!(
            find(&json!({"input": {"lines": [{"note": "ok"}, {"note": format!("card {PAN}")}]}})).as_deref(),
            Some("input.lines[1].note")
        );
        assert_eq!(
            find(&json!({"note": "4111-1111-1111-1111"})).as_deref(),
            Some("note")
        );
        // Typed as a price, it arrives as a number.
        assert_eq!(
            find(&json!({"input": {"price": 4_111_111_111_111_111_i64}})).as_deref(),
            Some("input.price")
        );
        assert_eq!(
            find(&json!({"price": 125_000, "asOfMs": 1_795_067_246_946_i64})),
            None
        );
        // Not Luhn-valid, or too short: fine.
        assert_eq!(find(&json!({"note": "4111 1111 1111 1112"})), None);
        assert_eq!(find(&json!({"note": "order 123456789012"})), None);
    }

    #[test]
    fn scans_allow_barcodes_but_not_swipes() {
        // An EAN-13 that also passes Luhn is a barcode.
        assert!(looks_like_card_number("5000000000104"));
        assert_eq!(find(&json!({"raw": "5000000000104"})), None);
        assert_eq!(find(&json!({"query": "5000000000104"})), None);
        // A swipe, or a 16-digit card number typed into the scan box, is not.
        assert!(find(&json!({"raw": "%B4111111111111111^DOE/JOHN^2512101"})).is_some());
        assert!(find(&json!({"raw": ";4111111111111111=2512101?"})).is_some());
        assert!(find(&json!({"raw": "4111111111111111"})).is_some());
        // Not checked: never stored or logged.
        assert_eq!(find(&json!({"pin": "4111111111111111"})), None);
    }

    #[test]
    fn identifiers_are_not_card_numbers() {
        // A backup's id holds a 13-digit millisecond time that passes Luhn.
        assert!(looks_like_card_number("1795067246946"));
        assert_eq!(find(&json!({"backupId": "pos.manual.1795067246946.db"})), None);
        assert_eq!(find(&json!({"asOfMs": "1795067246946"})), None);
        // A UUID whose digits happen to run long, under any key.
        assert_eq!(
            find(&json!({"items": ["01234567-8901-4234-8567-890123456789"]})),
            None
        );
        // A note is still checked.
        assert!(find(&json!({"note": "1795067246946"})).is_some());
    }
}
