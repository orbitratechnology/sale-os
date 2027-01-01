//! What happened and what to do, in the till's language. An error's `message` is for the log
//! and is never shown.

use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::ApiError;
use pos_runtime::api::device::Trouble;

/// The text for `e`; reading it follows the language.
pub fn describe(e: &ApiError) -> String {
    if e.code == ErrorCode::AuthPinInvalid {
        return match e.details.as_ref().and_then(|d| d.remaining_attempts) {
            None => t!("shell.wrong_pin"),
            Some(1) => t!("shell.wrong_pin_1_try_left_before"),
            Some(n) => t!("shell.wrong_pin_n_tries_left_before", n = n),
        };
    }
    describe_code(e.code)
}

/// The text for a failure of which only the code was kept.
pub fn describe_code(code: ErrorCode) -> String {
    t!(key(code))
}

/// What is wrong with a device, and what to do about it.
pub fn trouble(why: Trouble) -> String {
    match why {
        Trouble::NotThere => t!("devices.not_there"),
        Trouble::InUse => t!("devices.in_use"),
        Trouble::NotAllowed => t!("devices.not_allowed"),
        Trouble::NoAnswer => t!("devices.no_answer"),
        Trouble::Garbled => t!("devices.garbled"),
        Trouble::WrongUnit => t!("devices.wrong_unit"),
        Trouble::Unsuitable => t!("devices.unsuitable"),
        Trouble::PaperOut => t!("devices.paper_out"),
        Trouble::PaperLow => t!("devices.paper_low"),
        Trouble::CoverOpen => t!("devices.cover_open"),
        Trouble::Faulty => t!("devices.faulty"),
    }
}

/// The same in a word or two, beside the device's name.
pub fn trouble_in_short(why: Trouble) -> String {
    match why {
        Trouble::PaperOut => t!("devices.short_no_paper"),
        Trouble::PaperLow => t!("devices.short_paper_low"),
        Trouble::CoverOpen => t!("devices.short_cover_open"),
        Trouble::NotThere | Trouble::NoAnswer => t!("devices.short_not_connected"),
        _ => t!("checkout.check_it"),
    }
}

fn key(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::SessionLocked => "shell.you_are_signed_out_sign_in",
        ErrorCode::PermissionDenied => "shell.your_role_cannot_do_this_ask",
        ErrorCode::ApprovalRequired => "shell.this_needs_a_managers_approval",
        ErrorCode::ApprovalInvalid => "shell.that_approval_cannot_be_used_it",
        ErrorCode::ValidationFailed => "shell.that_value_is_not_valid_check",
        ErrorCode::CardDataRejected => "shell.that_looks_like_a_card_number",
        ErrorCode::CatalogNotFound => "shell.that_product_no_longer_exists",
        ErrorCode::CatalogDuplicateBarcode => "shell.another_product_already_uses_that_barcode",
        ErrorCode::CatalogDuplicateSku => "shell.another_product_already_uses_that_sku",
        ErrorCode::ScanInvalid => "shell.that_code_could_not_be_read",
        ErrorCode::CartRevisionMismatch => "shell.the_cart_changed_check_it_and",
        ErrorCode::AuthCardUnknown => "auth.nobody_here_has_this_card",
        ErrorCode::CartHasPayments => "shell.money_is_recorded_for_this_sale",
        ErrorCode::PricingDiscountExceeds => "shell.the_discount_is_larger_than_the",
        ErrorCode::ReturnQtyExceeds => "shell.that_is_more_than_is_left",
        ErrorCode::CashSessionRequired => "shell.the_cash_drawer_is_not_open",
        ErrorCode::CashSessionAlreadyOpen => "shell.the_drawer_is_already_open_on",
        ErrorCode::CashNotInDrawer => "shell.the_drawer_should_not_hold_this",
        ErrorCode::ReturnRefundMismatch => "shell.the_refund_must_add_up_to",
        ErrorCode::StoreBusy => "shell.the_till_is_busy_try_again",
        ErrorCode::StoreIo => "shell.sale_os_cannot_read_or_write",
        ErrorCode::StoreDiskFull => "shell.cannot_save_disk_full_nothing_was",
        ErrorCode::StoreLocked => "shell.this_data_is_encrypted_and_this",
        ErrorCode::StoreCorrupt => "shell.the_local_database_looks_damaged_do",
        ErrorCode::AuthCredentialsInvalid => "shell.that_email_or_password_is_not",
        ErrorCode::AuthRateLimited => "shell.too_many_sign_in_attempts_wait",
        ErrorCode::AuthRequired => "shell.sign_in_to_the_cloud_account",
        ErrorCode::SyncReplayPending => "shell.this_till_is_getting_its_sales",
        ErrorCode::SyncOffline => "shell.the_cloud_could_not_be_reached",
        ErrorCode::SyncJoinNotAllowed => "shell.this_till_already_has_live_sales",
        ErrorCode::SyncBusinessIdTaken => "shell.another_cloud_account_already_has_this",
        ErrorCode::SyncRegisterInUse => "common.another_device_is_linked_to_this",
        ErrorCode::SyncBackupsFull => "shell.the_cloud_has_no_room_for_backups",
        ErrorCode::SyncDeviceRevoked => "shell.this_register_was_disconnected_by_the",
        ErrorCode::SyncUpgradeRequired => "shell.the_cloud_needs_a_newer_version",
        ErrorCode::StoreSchemaTooNew => "shell.this_database_was_created_by_a",
        _ => "shell.something_went_wrong",
    }
}
