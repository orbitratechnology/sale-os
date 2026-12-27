//! Words the till and the back office share.

use nsh_core::prelude::*;
use pos_domain::settlement::TenderKind;

pub const TENDERS: [TenderKind; 5] = [
    TenderKind::Cash,
    TenderKind::CardExternal,
    TenderKind::BankTransferExternal,
    TenderKind::QrExternal,
    TenderKind::OtherExternal,
];

/// A payment's short name, for lists.
pub fn tender(kind: TenderKind) -> String {
    match kind {
        TenderKind::Cash => t!("common.cash"),
        TenderKind::CardExternal => t!("sales.card"),
        TenderKind::BankTransferExternal => t!("common.bank_transfer"),
        TenderKind::QrExternal => t!("sales.qr"),
        TenderKind::OtherExternal => t!("common.other"),
    }
}

/// Parts of a line, as "2 × 250.00 · TEA".
pub fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// An amount that is taken off.
pub fn less(amount: &str) -> String {
    format!("−{amount}")
}
