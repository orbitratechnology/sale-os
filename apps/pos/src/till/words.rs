//! Names for what the shop records: payments, reasons, documents and movements.

use pos_domain::returns::{Disposition, ReturnReason};
use pos_domain::settlement::TenderKind;
use pos_domain::stock_docs::{AdjustReason, DocumentType};

use nsh_core::prelude::*;

pub use crate::words::{TENDERS, joined, less, tender};

/// "Cash + Card".
pub fn tenders(kinds: &[TenderKind]) -> String {
    kinds.iter().map(|k| tender(*k)).collect::<Vec<_>>().join(" + ")
}

pub const RETURN_REASONS: [ReturnReason; 5] = [
    ReturnReason::ChangedMind,
    ReturnReason::Defective,
    ReturnReason::WrongItem,
    ReturnReason::DamagedInTransit,
    ReturnReason::Other,
];

pub fn return_reason(reason: ReturnReason) -> String {
    match reason {
        ReturnReason::ChangedMind => t!("common.changed_mind"),
        ReturnReason::Defective => t!("common.faulty"),
        ReturnReason::WrongItem => t!("common.wrong_item"),
        ReturnReason::DamagedInTransit => t!("common.damaged"),
        ReturnReason::Other => t!("common.other"),
    }
}

/// A reason as it was stored.
pub fn stored_return_reason(stored: &str) -> String {
    RETURN_REASONS
        .into_iter()
        .find(|r| r.as_str() == stored)
        .map_or_else(|| stored.to_owned(), return_reason)
}

pub const DISPOSITIONS: [Disposition; 3] = [
    Disposition::Restock,
    Disposition::Damaged,
    Disposition::NoStockChange,
];

pub fn disposition(to: Disposition) -> String {
    match to {
        Disposition::Restock => t!("common.back_to_stock"),
        Disposition::Damaged => t!("common.damaged"),
        Disposition::NoStockChange => t!("returns.not_kept"),
    }
}

pub const DOCUMENTS: [DocumentType; 4] = [
    DocumentType::Receipt,
    DocumentType::Opening,
    DocumentType::Adjustment,
    DocumentType::WriteOff,
];

pub fn stored_document(stored: &str) -> String {
    match stored {
        "opening" => t!("common.opening_stock"),
        "receipt" => t!("common.goods_received"),
        "adjustment" => t!("records.stock_adjustment"),
        "write_off" => t!("records.write_off"),
        other => other.to_owned(),
    }
}

pub const ADJUST_REASONS: [AdjustReason; 6] = [
    AdjustReason::Damage,
    AdjustReason::Loss,
    AdjustReason::Theft,
    AdjustReason::Expired,
    AdjustReason::CountCorrection,
    AdjustReason::Other,
];

pub fn stored_adjust_reason(stored: &str) -> String {
    match stored {
        "damage" => t!("common.damaged"),
        "loss" => t!("common.lost"),
        "theft" => t!("common.theft"),
        "count_correction" => t!("common.count_correction"),
        "expired" => t!("common.expired"),
        "other" => t!("common.other"),
        other => other.to_owned(),
    }
}

/// Any reason the audit log holds: of a return, of a stock change, or typed.
pub fn stored_reason(stored: &str) -> String {
    stored_adjust_reason(&stored_return_reason(stored))
}

pub fn stored_tender(stored: &str) -> String {
    TenderKind::from_code(stored).map_or_else(|| stored.to_owned(), tender)
}

/// Why a stock figure moved.
pub fn movement(stored: &str) -> String {
    match stored {
        "opening" => t!("common.opening_stock"),
        "receipt" => t!("common.goods_received"),
        "sale" => t!("common.sale"),
        "return_restock" => t!("stock.return_back_to_stock"),
        "return_damaged" => t!("stock.return_damaged"),
        "damage" => t!("common.damaged"),
        "loss" => t!("stock.lost_theft_expired"),
        "adjustment" => t!("stock.adjustment"),
        "write_off" => t!("stock.written_off"),
        "correction" => t!("common.count_correction"),
        other => other.to_owned(),
    }
}

/// Which of an item's two stocks.
pub fn bucket(stored: &str) -> String {
    if stored == "damaged" {
        t!("common.damaged")
    } else {
        t!("common.sellable")
    }
}

/// An item's name with its variant's.
pub fn item(name: &str, label: &str) -> String {
    if label.is_empty() {
        name.to_owned()
    } else {
        format!("{name} {label}")
    }
}

/// Plain words for a recorded action (07-contracts §5); one without them shows as stored.
pub fn action(stored: &str) -> String {
    match stored {
        "auth.login" => t!("audit.signed_in"),
        "auth.login_failed" => t!("audit.wrong_pin"),
        "auth.locked_out" => t!("audit.locked_out_after_wrong_pins"),
        "auth.logout" => t!("audit.signed_out"),
        "auth.session_locked" => t!("audit.till_locked"),
        "auth.approval_granted" => t!("common.manager_approval"),
        "staff.created" => t!("audit.staff_added"),
        "staff.updated" => t!("audit.staff_changed"),
        "staff.deactivated" => t!("audit.staff_deactivated"),
        "staff.reactivated" => t!("audit.staff_reactivated"),
        "staff.pin_reset" => t!("audit.pin_reset"),
        "staff.card_given" => t!("audit.card_given"),
        "staff.card_removed" => t!("audit.card_removed"),
        "business.created" => t!("audit.shop_set_up"),
        "location.upserted" => t!("audit.location_saved"),
        "mode.changed" => t!("audit.practice_live_switched"),
        "catalog.product_created" => t!("audit.product_added"),
        "catalog.product_updated" => t!("audit.product_changed"),
        "catalog.barcode_added" => t!("audit.barcode_added"),
        "catalog.product_archived" => t!("audit.product_archived"),
        "cart.cleared" => t!("audit.cart_cleared"),
        "cart.voided" => t!("audit.sale_voided"),
        "cart.price_overridden" => t!("audit.price_changed_at_the_till"),
        "cart.discount_applied" => t!("common.discount"),
        "cart.wholesale_set" => t!("audit.wholesale_prices_switched"),
        "cart.service_charge_set" => t!("audit.service_charge_switched"),
        "sale.completed" => t!("common.sale"),
        "tender.recorded_external" => t!("audit.external_payment_recorded"),
        "return.completed" => t!("common.return"),
        "refund.recorded" => t!("common.refund"),
        "inventory.opening_posted" => t!("common.opening_stock"),
        "inventory.receipt_posted" => t!("common.goods_received"),
        "inventory.adjustment_posted" => t!("audit.stock_adjusted"),
        "inventory.write_off_posted" => t!("audit.stock_written_off"),
        "inventory.negative_flagged" => t!("audit.sold_below_zero_stock"),
        "inventory.projection_rebuilt" => t!("audit.stock_totals_rebuilt"),
        "receipt.reprinted" => t!("audit.receipt_reprinted"),
        "print.unknown_resolved" => t!("audit.print_outcome_resolved"),
        "cash_session.opened" => t!("audit.drawer_opened"),
        "cash_session.dropped" => t!("cash.cash_to_the_safe"),
        "cash_session.paid_in" => t!("cash.paid_in"),
        "sale.payment_corrected" => t!("sales.payment_corrected"),
        "cash_session.paid_out" => t!("cash.paid_out"),
        "cash_session.closed" => t!("common.drawer_closed"),
        "report.exported" => t!("audit.exported"),
        "business.updated" => t!("audit.shop_details_changed"),
        "cart.payments_recorded" => t!("audit.payment_recorded_or_removed"),
        "cart.parked" => t!("audit.sale_parked"),
        "cart.split" => t!("audit.bill_split"),
        "cart.bill_printed" => t!("audit.bill_printed_for_the_guests"),
        "kitchen.cancelled" => t!("audit.cancelled_in_the_kitchen"),
        "cart.parked_discarded" => t!("audit.parked_sale_discarded"),
        "cart.resumed" => t!("audit.parked_sale_resumed"),
        "cart.recovered" => t!("audit.unfinished_sale_recovered"),
        "cart.recovery_discarded" => t!("audit.unfinished_sale_discarded"),
        "catalog.deal_saved" => t!("audit.deal_saved"),
        "catalog.category_saved" => t!("audit.category_saved"),
        "catalog.product_photo" => t!("audit.product_photo_changed"),
        "catalog.import_committed" => t!("audit.products_imported"),
        "device.saved" => t!("audit.device_saved"),
        "device.removed" => t!("audit.device_removed"),
        "settings.updated" => t!("audit.settings_changed"),
        "tax.config_updated" => t!("audit.taxes_changed"),
        "register.updated" => t!("audit.till_details_changed"),
        "data.exported" => t!("audit.all_data_exported"),
        "data.setup_saved" => t!("audit.setup_saved"),
        "backup.created" => t!("audit.backup_made"),
        "backup.copied" => t!("audit.backup_copied"),
        "backup.restored" => t!("audit.backup_restored"),
        "security.recovery_key_viewed" => t!("audit.recovery_key_viewed"),
        "security.recovery_key_printed" => t!("audit.recovery_key_printed"),
        "security.recovery_key_changed" => t!("audit.recovery_key_changed"),
        "sync.linked" => t!("audit.linked_to_the_cloud"),
        "sync.conflict_resolved" => t!("audit.sync_conflict_resolved"),
        "receipt.exported_pdf" => t!("audit.receipt_saved_as_pdf"),
        "tender.status_changed" => t!("audit.payment_status_changed"),
        "device.test_printed" | "device.test_weighed" | "device.test_displayed" => t!("audit.device_tested"),
        other => other.to_owned(),
    }
}

/// What an audit entry is about, when it has no number or name of its own.
pub fn subject(kind: &str) -> String {
    match kind {
        "staff_user" => t!("common.staff"),
        "cart" => t!("audit.sale_in_progress"),
        "sale" => t!("common.sale"),
        "return" => t!("common.return"),
        "receipt" => t!("common.receipt"),
        "cash_session" => t!("audit.drawer_session"),
        "register" => t!("common.till"),
        "business" => t!("common.business"),
        "setting" => t!("common.settings"),
        "product" | "product_variant" => t!("common.product"),
        "category" => t!("common.categories"),
        "deal" => t!("common.deals"),
        "inventory_document" => t!("common.stock_document"),
        "stock_balances" => t!("audit.stock_figures"),
        "device" => t!("settings.device"),
        "tax_rate" | "tax_category" => t!("common.tax"),
        "import" => t!("common.import_products"),
        "export" | "data_export" => t!("audit.exports"),
        "backup" => t!("settings.backups"),
        other => other.replace('_', " "),
    }
}

/// How large a backup is.
pub fn file_size(kb: u32) -> String {
    if kb < 1024 {
        format!("{kb} KB")
    } else {
        format!("{}.{} MB", kb / 1024, (kb % 1024) * 10 / 1024)
    }
}

pub fn sales(n: u32) -> String {
    if n == 1 {
        t!("settings.1_sale")
    } else {
        t!("settings.n_sales", n = n)
    }
}

/// So long without a copy outside the till.
pub fn without_a_copy(days: u32) -> String {
    if days == 1 {
        t!("backups.no_copy_for_a_day")
    } else {
        t!("backups.no_copy_for_n_days", n = days)
    }
}

/// Said once the data has a new key.
pub fn key_changed() -> String {
    if os().is_desktop() {
        t!("keys.changed_sale_os_is_restarting")
    } else {
        t!("keys.changed_open_again")
    }
}

/// Said once a backup is in place; a phone does not let an app start itself again.
pub fn restored() -> String {
    if os().is_desktop() {
        t!("settings.restored_sale_os_is_restarting")
    } else {
        t!("settings.restored_open_again")
    }
}
