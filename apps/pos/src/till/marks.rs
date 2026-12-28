//! Icons for what the till records: payments, stock documents, stock moves and the audit log.

use crate::ui::{Mark, icons};
use pos_domain::catalog::Tint;
use pos_domain::settlement::TenderKind;

pub use crate::marks::tender;

/// How a sale was paid: by its first payment, or as several.
pub fn tenders(kinds: &[TenderKind]) -> Mark {
    match kinds {
        [one] => tender(*one),
        [] => Mark::Icon(icons::RECEIPT, Tint::Slate),
        _ => Mark::Icon(icons::LAYERS, Tint::Amber),
    }
}

/// A stock document, or why a stock figure moved.
pub fn movement(stored: &str) -> Mark {
    match stored {
        "opening" => Mark::Icon(icons::FLAG, Tint::Slate),
        "receipt" => Mark::Icon(icons::TRUCK, Tint::Teal),
        "sale" => Mark::Icon(icons::SHOPPING_CART, Tint::Blue),
        "return_restock" | "return_damaged" => Mark::Icon(icons::UNDO_2, Tint::Violet),
        "damage" | "loss" | "write_off" => Mark::Icon(icons::PACKAGE_X, Tint::Clay),
        _ => Mark::Icon(icons::PENCIL, Tint::Amber),
    }
}

/// An entry of the audit log, by the part of the shop it is about.
pub fn action(stored: &str) -> Mark {
    let (area, what) = stored.split_once('.').unwrap_or((stored, ""));
    match (area, what) {
        ("auth", "login_failed" | "locked_out") => Mark::Icon(icons::LOCK, Tint::Rose),
        ("auth", "approval_granted") => Mark::Icon(icons::SHIELD_CHECK, Tint::Violet),
        ("auth" | "security", _) => Mark::Icon(icons::KEY_ROUND, Tint::Slate),
        ("staff", _) => Mark::Icon(icons::USER, Tint::Violet),
        ("catalog", _) => Mark::Icon(icons::PACKAGE, Tint::Amber),
        ("cart", _) => Mark::Icon(icons::SHOPPING_CART, Tint::Blue),
        ("sale", _) => Mark::Icon(icons::RECEIPT, Tint::Blue),
        ("tender", _) => Mark::Icon(icons::CREDIT_CARD, Tint::Blue),
        ("return" | "refund", _) => Mark::Icon(icons::UNDO_2, Tint::Clay),
        ("inventory", _) => Mark::Icon(icons::BOXES, Tint::Teal),
        ("receipt" | "print", _) => Mark::Icon(icons::PRINTER, Tint::Slate),
        ("cash_session", _) => Mark::Icon(icons::INBOX, Tint::Green),
        ("report", _) => Mark::Icon(icons::CHART_COLUMN, Tint::Blue),
        ("backup", _) => Mark::Icon(icons::HARD_DRIVE, Tint::Teal),
        ("sync", _) => Mark::Icon(icons::CLOUD, Tint::Teal),
        ("device", _) => Mark::Icon(icons::USB, Tint::Slate),
        ("business" | "location" | "register" | "mode", _) => Mark::Icon(icons::STORE, Tint::Amber),
        _ => Mark::Icon(icons::SETTINGS, Tint::Slate),
    }
}
