//! E05-T03 / AT-11: every operation of `pos_runtime::api`, called directly (bypassing the UI) as
//! each role, is allowed or refused exactly as the role matrix says (docs/backlog/07 §1.2).
//!
//! The table below must list every registered command. Adding a command without deciding
//! what it requires fails `every_command_is_classified`.

use pos_application::auth::{Argon2PinHasher, PinHasher};
use pos_domain::{Permission, Role, role_has};
use pos_runtime::{AppServices, COMMANDS};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What a command requires.
#[derive(Clone, Copy, Debug)]
enum Need {
    /// Callable without a session (bootstrap, sign-in, diagnostics).
    Public,
    /// Only before setup; refused afterwards for everyone.
    SetupOnly,
    /// Any signed-in user.
    Session,
    /// A signed-in user whose role holds the permission.
    Perm(Permission),
    /// The same, but anyone while no shop is set up on the device.
    PermOnceSetUp(Permission),
}

const UNKNOWN_ID: &str = "0190a5b0-0000-7000-8000-000000000000";

/// Every command, what it needs, and well-formed arguments. Arguments use unknown IDs and
/// stale revisions, so an *allowed* call fails harmlessly after authorization (not found,
/// revision mismatch) and changes nothing.
fn cases() -> Vec<(&'static str, Need, Value)> {
    use Need::*;
    use Permission::*;
    let product = json!({"product": {
        "name": "X", "description": null, "categoryId": null, "productType": "stock", "unit": "ea",
        "taxCategoryId": UNKNOWN_ID, "quickSelect": false,
        "variants": [{"variantId": null, "sku": null, "options": {}, "price": 100, "cost": null,
            "trackStock": true, "lowStockThreshold": null, "scanQty": null, "barcodes": []}]
    }});
    let mut update = product.clone();
    update["productId"] = json!(UNKNOWN_ID);
    update["baseVersion"] = json!(1);
    vec![
        ("app_info", Public, json!({})),
        ("app_bootstrap_state", Public, json!({})),
        (
            "setup_create_workspace",
            SetupOnly,
            json!({"input": workspace_input("Again", "9999")}),
        ),
        ("shop_setup_open", SetupOnly, json!({})),
        ("shop_setup_forget", SetupOnly, json!({})),
        // No dialog here, so the owner's is cancelled.
        ("shop_setup_save", Perm(SettingsEdit), json!({"costs": false})),
        ("auth_list_users", Public, json!({})),
        ("auth_login", Public, json!({"userId": UNKNOWN_ID, "pin": "0000"})),
        ("auth_login_card", Public, json!({"card": "nobody has this card"})),
        // Exercised explicitly at the end of each role's run.
        ("auth_logout", Session, Value::Null),
        // Ends the session too; not invoked mid-run (null args), checked in the round trip below.
        ("auth_lock", Session, Value::Null),
        ("sync_retry_now", Session, Value::Null),
        ("sync_status", Session, Value::Null),
        (
            "sync_link_start",
            Perm(DeviceLink),
            json!({"email": "owner@example.com", "password": "not a real password"}),
        ),
        (
            "sync_link_complete",
            Perm(DeviceLink),
            json!({"mode": "create", "businessId": null, "replaceExisting": false}),
        ),
        ("shop_status", Perm(DeviceLink), json!({})),
        // Not invoked here: for the owner it does it. `only_an_owner_makes_the_main_till` does.
        ("shop_make_main", Perm(DeviceLink), Value::Null),
        ("shop_invite", Perm(DeviceLink), json!({})),
        ("shop_take_back", Perm(DeviceLink), json!({})),
        (
            "shop_send_away",
            Perm(DeviceLink),
            json!({"deviceId": UNKNOWN_ID}),
        ),
        ("shop_leave", Perm(DeviceLink), json!({})),
        (
            "shop_join",
            PermOnceSetUp(DeviceLink),
            json!({"code": "no such code"}),
        ),
        ("sync_repair_queue", Perm(SyncManage), json!({})),
        (
            "sync_repair_action",
            Perm(SyncManage),
            json!({"action": "view_payload", "eventId": UNKNOWN_ID}),
        ),
        ("sale_sync_state", Session, json!({"saleId": UNKNOWN_ID})),
        ("sync_conflicts_list", Perm(ConflictResolve), json!({})),
        (
            "sync_conflict_resolve",
            Perm(ConflictResolve),
            json!({"conflictId": UNKNOWN_ID, "choices": [], "identifiers": null}),
        ),
        (
            "auth_change_pin",
            Session,
            json!({"currentPin": "0000", "newPin": "1111"}),
        ),
        (
            "auth_request_approval",
            Session,
            json!({"approverUserId": UNKNOWN_ID, "pin": "0000", "scope": {"permission": "cart_void", "entityId": "x", "maxPpm": null}}),
        ),
        (
            "auth_approve_with_card",
            Session,
            json!({"card": "nobody has this card", "scope": {"permission": "cart_void", "entityId": "x", "maxPpm": null}}),
        ),
        // Owner only; a wrong PIN, so the permitted call is refused for the PIN, not the role.
        ("register_go_live", Perm(SettingsEdit), json!({"pinCode": "0000"})),
        ("settings_get", Perm(SettingsEdit), json!({})),
        // An unknown key: permitted roles get VALIDATION_FAILED, so nothing changes.
        (
            "settings_update",
            Perm(SettingsEdit),
            json!({"key": "harness.none", "value": true, "baseVersion": 1}),
        ),
        ("app_preferences", Session, json!({})),
        ("staff_list", Perm(StaffManage), json!({})),
        (
            "staff_create",
            Perm(StaffManage),
            json!({"input": {"displayName": "Temp", "role": "cashier", "pin": "4444"}}),
        ),
        (
            "staff_update",
            Perm(StaffManage),
            json!({"input": {"userId": UNKNOWN_ID, "baseVersion": 1, "displayName": "Y", "role": null}}),
        ),
        (
            "staff_deactivate",
            Perm(StaffManage),
            json!({"userId": UNKNOWN_ID, "baseVersion": 1}),
        ),
        (
            "staff_reactivate",
            Perm(StaffManage),
            json!({"userId": UNKNOWN_ID, "baseVersion": 1}),
        ),
        (
            "staff_reset_pin",
            Perm(StaffManage),
            json!({"userId": UNKNOWN_ID, "baseVersion": 1, "pin": "5555"}),
        ),
        (
            "staff_set_card",
            Perm(StaffManage),
            json!({"userId": UNKNOWN_ID, "baseVersion": 1, "card": null}),
        ),
        ("tax_list", Perm(CatalogView), json!({})),
        ("catalog_new_product_defaults", Perm(CatalogView), json!({})),
        ("categories_list", Perm(CatalogView), json!({})),
        // An empty name: permitted roles get VALIDATION_FAILED and nothing is written.
        ("deals_list", Perm(CatalogView), json!({})),
        // No name: permitted roles get VALIDATION_FAILED and nothing is written.
        (
            "deal_save",
            Perm(CatalogEdit),
            json!({"dealId": null, "deal": {"name": " ", "offer": {"kind": "set", "price": 100}, "items": [],
                   "firstDay": null, "lastDay": null, "active": true}, "baseVersion": null}),
        ),
        (
            "category_save",
            Perm(CatalogEdit),
            json!({"categoryId": null, "name": " ", "parentId": null, "icon": null, "colour": null, "baseVersion": null}),
        ),
        (
            "category_archive",
            Perm(CatalogEdit),
            json!({"categoryId": UNKNOWN_ID, "baseVersion": 1}),
        ),
        ("tax_config_get", Perm(SettingsEdit), json!({})),
        (
            "tax_rate_save",
            Perm(SettingsEdit),
            json!({"taxRateId": null, "name": " ", "ratePpm": 0, "from": null, "to": null, "baseVersion": null}),
        ),
        (
            "tax_rate_archive",
            Perm(SettingsEdit),
            json!({"taxRateId": UNKNOWN_ID, "baseVersion": 1}),
        ),
        (
            "tax_category_save",
            Perm(SettingsEdit),
            json!({"taxCategoryId": null, "name": " ", "rateIds": [], "isDefault": false, "baseVersion": null}),
        ),
        ("business_profile_get", Perm(SettingsEdit), json!({})),
        // No dialog in tests: an allowed call answers null (cancelled).
        ("import_products_open", Perm(CatalogImport), json!({})),
        (
            "import_products_validate",
            Perm(CatalogImport),
            json!({"jobId": UNKNOWN_ID, "mapping": [{"column": "name", "index": 0}, {"column": "price", "index": 1}], "onDuplicate": "skip"}),
        ),
        (
            "import_products_commit",
            Perm(CatalogImport),
            json!({"jobId": UNKNOWN_ID}),
        ),
        (
            "import_products_progress",
            Perm(CatalogImport),
            json!({"jobId": UNKNOWN_ID}),
        ),
        (
            "import_products_error_report",
            Perm(CatalogImport),
            json!({"jobId": UNKNOWN_ID}),
        ),
        (
            "import_products_cancel",
            Perm(CatalogImport),
            json!({"jobId": UNKNOWN_ID}),
        ),
        // Stale versions: refused for the version, after the role check.
        (
            "business_profile_update",
            Perm(SettingsEdit),
            json!({"input": {"name": "X", "legalName": null, "taxRegistrationNo": null, "addressLines": [],
                   "phone": null, "email": null, "registerName": "X"}, "businessVersion": 999, "registerVersion": 999}),
        ),
        (
            "business_logo_choose",
            Perm(SettingsEdit),
            json!({"businessVersion": 1}),
        ),
        (
            "business_logo_clear",
            Perm(SettingsEdit),
            json!({"businessVersion": 1}),
        ),
        // The sign-in and the customer's screen show them while nobody is signed in.
        ("business_logo_get", Public, json!({})),
        ("business_logo_colour", Public, json!({})),
        ("display_pictures_list", Public, json!({})),
        ("display_picture_get", Public, json!({"id": UNKNOWN_ID})),
        (
            "display_picture_add",
            Perm(SettingsEdit),
            json!({"image": [1, 2, 3]}),
        ),
        (
            "display_picture_remove",
            Perm(SettingsEdit),
            json!({"id": UNKNOWN_ID}),
        ),
        (
            "product_list",
            Perm(CatalogView),
            json!({"filter": {"query": "", "status": "active", "trackStock": null, "categoryId": null}, "offset": 0, "limit": 10}),
        ),
        ("product_get", Perm(CatalogView), json!({"productId": UNKNOWN_ID})),
        (
            "product_create_from_scan",
            Perm(BarcodeCreateFromScan),
            json!({"product": product["product"].clone(), "barcode": "NOT-ON-IT", "approvalTokenId": null}),
        ),
        (
            "product_add_scanned_barcode",
            Perm(BarcodeCreateFromScan),
            json!({"productId": UNKNOWN_ID, "variantId": UNKNOWN_ID, "barcode": "4791234567891", "packQty": null,
                   "approvalTokenId": null}),
        ),
        ("product_create", Perm(CatalogEdit), product),
        ("quick_items_arrange", Perm(CatalogEdit), json!({"order": []})),
        (
            "label_items",
            Perm(CatalogView),
            json!({"variants": [UNKNOWN_ID]}),
        ),
        ("label_items_without_barcode", Perm(CatalogView), json!({})),
        // Labels for nothing: refused after the role check, before anything is asked or printed.
        (
            "labels_save",
            Perm(CatalogView),
            json!({"order": {"items": [], "price": true, "otherName": false, "giveNumbers": false},
                   "paper": "sheet24", "used": 0}),
        ),
        (
            "labels_print",
            Perm(CatalogView),
            json!({"order": {"items": [], "price": true, "otherName": false, "giveNumbers": false}}),
        ),
        ("product_update", Perm(CatalogEdit), update),
        (
            "product_archive",
            Perm(CatalogEdit),
            json!({"productId": UNKNOWN_ID, "baseVersion": 1}),
        ),
        ("catalog_lookup_code", Perm(CatalogView), json!({"code": "NOPE"})),
        (
            "catalog_shelf",
            Perm(CatalogView),
            json!({"shelf": {"on": "quick"}, "offset": 0, "limit": 24}),
        ),
        (
            "product_photo_get",
            Perm(CatalogView),
            json!({"productId": UNKNOWN_ID}),
        ),
        // Not a picture: refused after the role check, before anything is stored.
        (
            "product_photo_set",
            Perm(CatalogEdit),
            json!({"productId": UNKNOWN_ID, "image": [1, 2, 3]}),
        ),
        (
            "product_photo_clear",
            Perm(CatalogEdit),
            json!({"productId": UNKNOWN_ID}),
        ),
        (
            "product_photos_match",
            Perm(CatalogEdit),
            json!({"files": ["nothing.jpg"]}),
        ),
        (
            "catalog_search",
            Perm(CatalogView),
            json!({"query": "cola", "limit": 5}),
        ),
        (
            "scan_submit",
            Perm(SaleComplete),
            json!({"scanEventId": UNKNOWN_ID, "raw": "NOPE", "source": "scanner"}),
        ),
        ("cart_current", Perm(SaleComplete), json!({})),
        ("cart_recovery", Perm(SaleComplete), json!({})),
        ("cart_recovery_resume", Perm(SaleComplete), json!({})),
        ("cart_recovery_discard", Perm(CartClear), json!({"revision": 0})),
        (
            "cart_add_variant",
            Perm(SaleComplete),
            json!({"variantId": UNKNOWN_ID, "qty": null, "via": "search"}),
        ),
        // Weighing (E20-T06): unknown item / line, so allowed calls fail harmlessly.
        (
            "cart_add_weighed",
            Perm(SaleComplete),
            json!({"variantId": UNKNOWN_ID, "via": "search", "scanEventId": null, "typedQty": null}),
        ),
        (
            "cart_weigh_line",
            Perm(SaleComplete),
            json!({"lineId": UNKNOWN_ID}),
        ),
        (
            "cart_set_quantity",
            Perm(SaleComplete),
            json!({"lineId": UNKNOWN_ID, "qty": 2000}),
        ),
        (
            "cart_remove_line",
            Perm(SaleComplete),
            json!({"lineId": UNKNOWN_ID}),
        ),
        (
            "cart_set_line_discount",
            Perm(CartLineDiscount),
            json!({"lineId": UNKNOWN_ID, "discount": {"kind": "percent", "ratePpm": 50000, "reason": null}, "approvalTokenId": null}),
        ),
        (
            "cart_set_order_discount",
            Perm(CartOrderDiscount),
            json!({"discount": null, "approvalTokenId": null}),
        ),
        // The owner's and the manager's to choose; a cashier needs an approval.
        (
            "cart_set_wholesale",
            Perm(WholesalePrices),
            json!({"on": true, "approvalTokenId": null}),
        ),
        ("cart_set_service_charge", Perm(SaleComplete), json!({"on": true})),
        (
            "cart_override_price",
            Perm(PriceOverride),
            json!({"lineId": UNKNOWN_ID, "unitPrice": 50, "reason": "harness", "approvalTokenId": null}),
        ),
        // The cart holds a line, so voiding needs CartVoid (an empty cart can always be closed).
        (
            "cart_void",
            Perm(CartVoid),
            json!({"revision": 0, "reason": "harness", "approvalTokenId": null}),
        ),
        ("cart_clear", Perm(CartClear), json!({"revision": 0})),
        // POS-012. A stale revision: allowed roles get past the permission check, and the
        // harness's cart keeps its line.
        (
            "cart_park",
            Perm(SaleComplete),
            json!({"revision": 99999, "label": "harness"}),
        ),
        ("cart_parked_list", Perm(SaleComplete), json!({})),
        (
            "cart_label_parked",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID, "label": "harness"}),
        ),
        ("cart_resume", Perm(SaleComplete), json!({"cartId": UNKNOWN_ID})),
        (
            "cart_discard_parked",
            Perm(CartVoid),
            json!({"cartId": UNKNOWN_ID, "reason": "harness", "approvalTokenId": null}),
        ),
        ("order_set_table", Perm(SaleComplete), json!({"table": "4"})),
        // A name too long for a table: the harness's cart stays open with its line.
        (
            "order_open_table",
            Perm(SaleComplete),
            json!({"table": "a table with a name that is far too long"}),
        ),
        ("order_set_takeaway", Perm(SaleComplete), json!({"on": true})),
        (
            "order_set_note",
            Perm(SaleComplete),
            json!({"lineId": UNKNOWN_ID, "note": "harness"}),
        ),
        (
            "order_add_extra",
            Perm(SaleComplete),
            json!({"lineId": UNKNOWN_ID, "variantId": UNKNOWN_ID}),
        ),
        (
            "order_send",
            Perm(SaleComplete),
            json!({"revision": 0, "again": false}),
        ),
        (
            "order_split",
            Perm(SaleComplete),
            json!({"revision": 0, "picks": [{"lineId": UNKNOWN_ID, "quantity": 1000}]}),
        ),
        (
            "order_bill_print",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID, "revision": 0}),
        ),
        ("kitchen_print", Perm(SaleComplete), json!({"fresh": true})),
        ("kitchen_waiting", Perm(SaleComplete), Value::Null),
        (
            "kitchen_ticket_settle",
            Perm(SaleComplete),
            json!({"ticketId": UNKNOWN_ID, "done": true}),
        ),
        (
            "kitchen_printer_test",
            Perm(DeviceConfigure),
            json!({"deviceId": UNKNOWN_ID}),
        ),
        (
            "cart_record_payments",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID, "revision": 0, "payments": [{"kind": "cash", "amount": 100, "reference": null}]}),
        ),
        (
            "checkout_complete",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID, "revision": 0, "tenders": [{"kind": "cash", "amount": 100, "reference": null}], "terminal": null}),
        ),
        (
            "receipt_get",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "widthMm": 58}),
        ),
        ("receipt_print", Perm(SalesView), json!({"saleId": UNKNOWN_ID})),
        ("print_job_retry", Perm(SalesView), json!({"jobId": UNKNOWN_ID})),
        (
            "print_job_resolve",
            Perm(SalesView),
            json!({"jobId": UNKNOWN_ID, "printed": true}),
        ),
        ("receipts_waiting", Perm(SalesView), json!({})),
        (
            "receipts_print_waiting",
            Perm(SalesView),
            json!({"freshOnly": true}),
        ),
        ("print_job_let_go", Perm(SalesView), json!({"jobId": UNKNOWN_ID})),
        (
            "return_find",
            Perm(SalesView),
            json!({"receiptNumber": "R01-999999"}),
        ),
        (
            "return_preview",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "lines": [{"saleLineId": UNKNOWN_ID, "quantity": 1000, "disposition": "restock"}]}),
        ),
        // A cashier gets APPROVAL_REQUIRED (the matrix's "approval" cell).
        (
            "return_create",
            Perm(ReturnCreate),
            json!({"saleId": UNKNOWN_ID, "lines": [{"saleLineId": UNKNOWN_ID, "quantity": 1000, "disposition": "restock"}],
                   "reason": "changed_mind", "note": null, "refunds": [{"kind": "cash", "amount": 100, "reference": null}], "beyondDrawer": false, "approvalTokenId": null}),
        ),
        // D-02 tax invoices: issuing is part of selling; reading, printing and saving need
        // sales access.
        (
            "tax_invoice_issue",
            Perm(SaleComplete),
            json!({"saleId": UNKNOWN_ID, "purchaserTin": "114223344", "purchaserName": "Buyer Ltd",
                   "purchaserAddress": ["1 Road"]}),
        ),
        (
            "tax_invoice_get",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "widthMm": null}),
        ),
        (
            "tax_invoice_print",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID}),
        ),
        (
            "tax_invoice_export_pdf",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "paper": "a4"}),
        ),
        // Same rule as a return: a cashier gets APPROVAL_REQUIRED.
        (
            "exchange_complete",
            Perm(ReturnCreate),
            json!({"saleId": UNKNOWN_ID, "lines": [{"saleLineId": UNKNOWN_ID, "quantity": 1000, "disposition": "restock"}],
                   "reason": "wrong_item", "note": null, "refunds": [], "beyondDrawer": false, "approvalTokenId": null,
                   "cartId": UNKNOWN_ID, "revision": 1, "tenders": []}),
        ),
        (
            "return_receipt_get",
            Perm(SalesView),
            json!({"returnId": UNKNOWN_ID, "widthMm": null}),
        ),
        (
            "return_receipt_print",
            Perm(SalesView),
            json!({"returnId": UNKNOWN_ID}),
        ),
        (
            "receipt_export_pdf",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "returnId": null, "paper": "a4"}),
        ),
        (
            "sales_list",
            Perm(SalesView),
            json!({"filter": {"from": null, "to": null, "receipt": null, "cashierUserId": null, "tender": null}, "after": null, "limit": null}),
        ),
        ("sales_get", Perm(SalesView), json!({"saleId": UNKNOWN_ID})),
        // The sale is looked for first: a cashier is asked for a manager only where there is one.
        (
            "sale_correct_payment",
            Perm(SalesView),
            json!({"saleId": UNKNOWN_ID, "tenderId": UNKNOWN_ID, "kind": "card_external", "reference": null,
                   "approvalTokenId": null}),
        ),
        // An adjustment would need InventoryAdjust instead; the matrix gives both to the same roles.
        (
            "inventory_post_document",
            Perm(InventoryReceive),
            json!({"draft": {"docType": "receipt", "reason": null, "supplierName": null, "reference": null, "note": null,
                             "lines": [{"variantId": UNKNOWN_ID, "quantity": 1000, "unitCost": null}]}}),
        ),
        ("stock_verify", Perm(InventoryView), json!({})),
        (
            "audit_list",
            Perm(AuditView),
            json!({"filter": {"action": null, "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
        ),
        ("stock_overview", Perm(InventoryView), json!({"lowOnly": true})),
        ("stock_suppliers", Perm(InventoryView), json!({})),
        (
            "stock_history",
            Perm(InventoryView),
            json!({"variantId": UNKNOWN_ID, "limit": 10}),
        ),
        (
            "stock_document_get",
            Perm(InventoryView),
            json!({"documentId": UNKNOWN_ID}),
        ),
        // Owner only (diagnostics).
        ("stock_rebuild", Perm(SettingsEdit), json!({})),
        (
            "reports_sales_summary",
            Perm(ReportsView),
            json!({"range": {"from": "2026-01-01", "to": "2026-01-31"}}),
        ),
        (
            "reports_tender_mix",
            Perm(ReportsView),
            json!({"range": {"from": "2026-01-01", "to": "2026-01-31"}}),
        ),
        (
            "reports_top_products",
            Perm(ReportsView),
            json!({"range": {"from": "2026-01-01", "to": "2026-01-31"}, "by": "value", "limit": 10}),
        ),
        ("reports_stock", Perm(ReportsView), json!({"lowOnly": false})),
        (
            "reports_vat",
            Perm(ReportsView),
            json!({"range": {"from": "2026-01-01", "to": "2026-01-31"}}),
        ),
        (
            "reports_to_order",
            Perm(ReportsView),
            json!({"what": {"lookBackWeeks": 4, "coverWeeks": 2}}),
        ),
        (
            "to_order_print",
            Perm(ReportsView),
            json!({"what": {"lookBackWeeks": 4, "coverWeeks": 2}}),
        ),
        (
            "to_order_save",
            Perm(ReportsExport),
            json!({"what": {"lookBackWeeks": 4, "coverWeeks": 2}, "file": "csv"}),
        ),
        ("backup_status", Perm(SettingsEdit), json!({})),
        ("backup_now", Perm(SettingsEdit), json!({})),
        ("backup_add_folder", Perm(SettingsEdit), json!({})),
        (
            "backup_add_drive",
            Perm(SettingsEdit),
            json!({"driveId": "/no/such/drive"}),
        ),
        // Not registered with any company in these tests: refused after the role is.
        (
            "backup_drive_sign_in",
            Perm(SettingsEdit),
            json!({"company": "google", "placeId": null}),
        ),
        ("backup_drive_signed_in", Perm(SettingsEdit), json!({})),
        (
            "backup_remove_place",
            Perm(SettingsEdit),
            json!({"placeId": UNKNOWN_ID}),
        ),
        (
            "backup_copy_now",
            Perm(SettingsEdit),
            json!({"placeId": UNKNOWN_ID}),
        ),
        (
            "backup_check_place",
            Perm(SettingsEdit),
            json!({"placeId": UNKNOWN_ID}),
        ),
        ("backup_remind_after", Perm(SettingsEdit), json!({"days": 7})),
        // No dialog in tests: made, and then cancelled.
        ("backup_save_copy", Perm(SettingsEdit), json!({"backupId": null})),
        (
            "backup_verify",
            Perm(SettingsEdit),
            json!({"backupId": "none.db"}),
        ),
        (
            "backup_restore",
            Perm(SettingsEdit),
            json!({"backupId": "none.db", "confirmLoss": false}),
        ),
        ("backup_look_in_cloud", Perm(SettingsEdit), json!({})),
        ("backup_send_to_cloud", Perm(SettingsEdit), json!({})),
        // Only on a device without a shop; refused (as a validation error) otherwise.
        ("cloud_restore_offered", Public, json!({})),
        // Only for a device without a shop, or one whose data is damaged: refused here.
        ("recover_ways", Public, json!({})),
        ("recover_look_here", Public, json!({})),
        ("recover_choose_folder", Public, json!({})),
        ("recover_choose_file", Public, json!({})),
        ("recover_drive_sign_in", Public, json!({"company": "microsoft"})),
        ("recover_drive_signed_in", Public, json!({})),
        (
            "recover_check",
            Public,
            json!({"backupId": "pos.daily.1.db", "recoveryKey": null}),
        ),
        (
            "recover_here",
            Public,
            json!({"backupId": "pos.daily.1.db", "recoveryKey": null, "shopCode": "K7MP-4QXR-9TWH"}),
        ),
        ("repair_offer", Public, json!({})),
        (
            "repair_check",
            Public,
            json!({"backupId": "pos.daily.1.db", "recoveryKey": null}),
        ),
        (
            "repair",
            Public,
            json!({"backupId": "pos.daily.1.db", "recoveryKey": null, "pin": "0000"}),
        ),
        (
            "cloud_restore_sign_in",
            Public,
            json!({"email": "a@example.com", "password": "none"}),
        ),
        (
            "cloud_restore",
            Public,
            json!({"businessId": UNKNOWN_ID, "backupId": "none", "recoveryKey": "none"}),
        ),
        ("data_export_full", Perm(SettingsEdit), json!({"password": null})),
        ("security_recovery_key", Perm(SettingsEdit), json!({})),
        // Neither encrypted nor with a printer in these tests: refused after the role is.
        (
            "security_key_sheet_print",
            Perm(SettingsEdit),
            json!({"words": {"title": "Recovery key", "about": "Key 7C41", "steps": ["Keep it safe"]}}),
        ),
        (
            "security_recovery_key_change",
            Perm(SettingsEdit),
            json!({"pin": "0000"}),
        ),
        ("diagnostics_export", Session, json!({})),
        (
            "security_recovery_key_confirmed",
            Perm(SettingsEdit),
            json!({"parts": [{"group": 1, "typed": "0000 0000 0"}]}),
        ),
        // Only acts on a locked database; refused (as a validation error) otherwise.
        (
            "db_unlock",
            Public,
            json!({"recoveryKey": "00000000-00000000-00000000-00000000-00000000-00000000-00000000-00000000"}),
        ),
        (
            "reports_cloud_sales",
            Perm(ReportsView),
            json!({"range": {"from": "2026-01-01", "to": "2026-01-31"}, "groupBy": "day"}),
        ),
        // Products and stock need CatalogExport instead; the matrix gives both to the same roles.
        (
            "export_csv",
            Perm(ReportsExport),
            json!({"dataset": "transactions", "range": {"from": "2026-01-01", "to": "2026-01-31"}}),
        ),
        ("cash_session_current", Perm(CashSessionOpen), json!({})),
        // No drawer is open (cashier included), or an approval is needed first.
        (
            "cash_move",
            Perm(CashDrop),
            json!({"kind": "drop", "amount": 100, "reason": null, "approvalTokenId": null}),
        ),
        // A negative float is refused after the permission check: nothing is opened.
        ("cash_session_open", Perm(CashSessionOpen), json!({"float": -1})),
        // No session is open, so a permitted close fails with CASH_SESSION_REQUIRED.
        (
            "cash_session_close",
            Perm(CashSessionClose),
            json!({"counted": 0, "read": [], "note": null}),
        ),
        (
            "cash_session_z_get",
            Perm(CashSessionViewVariance),
            json!({"sessionId": null, "widthMm": null}),
        ),
        (
            "cash_session_z_print",
            Perm(CashSessionViewVariance),
            json!({"sessionId": null}),
        ),
        // No dialog in tests: an allowed call finds no closed session (VALIDATION_FAILED).
        (
            "cash_session_z_export_pdf",
            Perm(CashSessionViewVariance),
            json!({"sessionId": null, "paper": "a4"}),
        ),
        // Devices (E20-T11, ADR-024). No real device in tests: allowed calls reach the
        // virtual printer or report DEVICE_UNAVAILABLE.
        ("devices_list", Perm(DeviceConfigure), json!({})),
        (
            "device_save",
            Perm(DeviceConfigure),
            json!({"input": {"deviceId": null, "kind": "payment_terminal", "role": null, "name": "", "config": {"provider": "nope"}, "enabled": true, "baseVersion": null}}),
        ),
        (
            "device_remove",
            Perm(DeviceConfigure),
            json!({"deviceId": UNKNOWN_ID}),
        ),
        ("printer_status", Session, json!({})),
        ("printer_test", Perm(DeviceConfigure), json!({})),
        // A cashier gets APPROVAL_REQUIRED, a manager hears that there is no network printer.
        (
            "printer_use_address",
            Perm(DeviceConfigure),
            json!({"host": "192.0.2.7", "approvalTokenId": null}),
        ),
        ("printer_profiles", Perm(DeviceConfigure), json!({})),
        (
            "devices_discover",
            Perm(DeviceConfigure),
            json!({"network": false}),
        ),
        (
            "printer_identify",
            Perm(DeviceConfigure),
            json!({"host": "printer"}),
        ),
        // A cashier gets APPROVAL_REQUIRED (no sale needs a manager).
        (
            "drawer_open",
            Perm(DrawerOpen),
            json!({"reason": "harness", "approvalTokenId": null}),
        ),
        // Customer display: none set up, so the test gets DEVICE_UNAVAILABLE and showing
        // the total due does nothing.
        // Scanners: listing USB HID-POS scanners is set-up; their status is for everyone.
        ("hid_scanners_list", Perm(DeviceConfigure), json!({})),
        ("scanner_status", Session, json!({})),
        // No network printer is set up: NOT_FOUND.
        ("printer_look_for", Session, json!({})),
        // Scale: none set up, so the test gets DEVICE_UNAVAILABLE.
        ("scale_status", Session, json!({})),
        ("scale_test", Perm(DeviceConfigure), json!({})),
        ("display_status", Session, json!({})),
        ("display_test", Perm(DeviceConfigure), json!({})),
        ("display_show_total", Perm(SaleComplete), json!({})),
        // Card terminal (E22-T02): none configured, so allowed calls get DEVICE_UNAVAILABLE.
        (
            "payment_start",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID, "amount": 100}),
        ),
        (
            "payment_poll",
            Perm(SaleComplete),
            json!({"attemptId": UNKNOWN_ID}),
        ),
        (
            "payment_cancel",
            Perm(SaleComplete),
            json!({"attemptId": UNKNOWN_ID}),
        ),
        (
            "payment_attempts",
            Perm(SaleComplete),
            json!({"cartId": UNKNOWN_ID}),
        ),
        (
            "payment_resolve",
            Perm(CartVoid),
            json!({"attemptId": UNKNOWN_ID, "resolution": {"outcome": "declined", "reference": null}, "reason": "harness", "approvalTokenId": null}),
        ),
        (
            "payment_reverse",
            Perm(CartVoid),
            json!({"attemptId": UNKNOWN_ID, "reason": "harness", "approvalTokenId": null}),
        ),
    ]
}

fn workspace_input(name: &str, pin: &str) -> Value {
    json!({
        "businessName": name, "legalName": null, "addressLines": ["1 High St"], "phone": null, "email": null,
        "countryCode": "GB", "timezone": "Europe/London", "currencyCode": "GBP", "pricesIncludeTax": true,
        "locationName": "Main", "registerName": "Till 1", "ownerName": "Olu", "ownerPin": pin,
        "taxRates": [{"name": "VAT 20%", "ratePpm": 200000}]
    })
}

/// RET-002 (E12-T04): a completed sale is never changed or removed; the only way back is a
/// return. No command may void, edit or delete a sale, a return or a tender.
#[test]
fn nothing_can_void_or_delete_a_completed_sale() {
    for cmd in COMMANDS {
        let touches_records = ["sale_", "sales_", "return_", "tender_"]
            .iter()
            .any(|p| cmd.starts_with(p));
        let destructive = ["void", "delete", "update", "edit", "cancel"]
            .iter()
            .any(|w| cmd.contains(w));
        assert!(
            !(touches_records && destructive),
            "{cmd} would change a completed record"
        );
    }
}

#[test]
fn every_command_is_classified() {
    let classified: BTreeSet<&str> = cases().iter().map(|c| c.0).collect();
    let registered: BTreeSet<&str> = COMMANDS.iter().copied().collect();
    assert_eq!(
        classified, registered,
        "every operation needs an entry in the permission table"
    );
}

/// Work the operations start (printing, sync) runs on this runtime between calls, as in the app.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    })
}

type Till = Arc<AppServices>;

fn invoke(w: &Till, cmd: &str, body: Value) -> Result<Value, Value> {
    runtime()
        .block_on(pos_runtime::dispatch(w, cmd, body))
        .map_err(|e| serde_json::to_value(e).unwrap())
}

/// The catalogued code of a refusal. A plain string error means the arguments did not
/// deserialize: a broken table entry, which must not pass as a refusal.
fn code(cmd: &str, res: &Result<Value, Value>) -> Option<String> {
    match res {
        Ok(_) => None,
        Err(e) => Some(
            e["code"]
                .as_str()
                .unwrap_or_else(|| panic!("{cmd}: not an ApiError (bad arguments?): {e}"))
                .to_owned(),
        ),
    }
}

const REFUSED: [&str; 2] = ["PERMISSION_DENIED", "APPROVAL_REQUIRED"];

fn start() -> (tempfile::TempDir, Till) {
    start_with(None)
}

fn start_with(dialog: Option<Arc<dyn pos_runtime::FileDialog>>) -> (tempfile::TempDir, Till) {
    let dir = tempfile::tempdir().unwrap();
    // Cheap Argon2 parameters: this test signs in many times. The app uses ADR-013's cost.
    let hasher: Arc<dyn PinHasher> = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    let mut services = runtime().block_on(AppServices::start_with_hasher(dir.path(), None, hasher));
    if let Some(d) = dialog {
        services = services.with_file_dialog(d);
    }
    (dir, Arc::new(services))
}

#[test]
fn each_role_gets_exactly_what_the_matrix_grants() {
    let (_dir, w) = start();

    // Before setup there is no register: nothing that needs a session can run.
    for (cmd, need, args) in cases() {
        if matches!(need, Need::Session | Need::Perm(_)) && !args.is_null() {
            let res = invoke(&w, cmd, args);
            assert_eq!(
                code(cmd, &res).as_deref(),
                Some("SESSION_LOCKED"),
                "{cmd} before setup"
            );
        }
    }

    // Set up, sign the owner in, and create the other roles and a product, all through the operations.
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let mut users = vec![(Role::Owner, owner, "1234")];
    for (role, name, pin) in [(Role::Manager, "Mia", "2222"), (Role::Cashier, "Cal", "3333")] {
        let s = invoke(
            &w,
            "staff_create",
            json!({"input": {"displayName": name, "role": role, "pin": pin}}),
        )
        .unwrap();
        users.push((role, s["userId"].as_str().unwrap().to_owned(), pin));
    }
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["variants"][0]["sku"] = json!("COLA");
    invoke(&w, "product_create", product).unwrap();
    let scanned = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-000000000001", "raw": "COLA", "source": "manual"}),
    )
    .unwrap();
    assert_eq!(scanned["outcome"], "added");

    for (role, user_id, pin) in &users {
        invoke(&w, "auth_login", json!({"userId": user_id, "pin": pin})).unwrap();
        for (cmd, need, args) in cases() {
            if args.is_null() {
                continue;
            }
            let res = invoke(&w, cmd, args);
            let got = code(cmd, &res);
            match need {
                Need::Public | Need::Session => assert!(
                    !matches!(
                        got.as_deref(),
                        Some("SESSION_LOCKED" | "PERMISSION_DENIED" | "APPROVAL_REQUIRED")
                    ),
                    "{role:?} {cmd}: {res:?}"
                ),
                Need::SetupOnly => assert_eq!(got.as_deref(), Some("PERMISSION_DENIED"), "{role:?} {cmd}"),
                Need::Perm(p) | Need::PermOnceSetUp(p) if role_has(*role, p) => assert!(
                    !matches!(
                        got.as_deref(),
                        Some("SESSION_LOCKED" | "PERMISSION_DENIED" | "APPROVAL_REQUIRED")
                    ),
                    "{role:?} holds {p:?} but {cmd} refused: {res:?}"
                ),
                Need::Perm(p) | Need::PermOnceSetUp(p) => assert!(
                    got.as_deref().is_some_and(|c| REFUSED.contains(&c)),
                    "{role:?} lacks {p:?} but {cmd} gave {res:?}"
                ),
            }
        }
        // Signing out locks everything that needs a session.
        invoke(&w, "auth_logout", json!({})).unwrap();
        for (cmd, need, args) in cases() {
            if !matches!(need, Need::Public | Need::SetupOnly) && !args.is_null() {
                let res = invoke(&w, cmd, args);
                assert_eq!(
                    code(cmd, &res).as_deref(),
                    Some("SESSION_LOCKED"),
                    "{cmd} after {role:?} logout"
                );
            }
        }
    }

    // Nothing the refused calls attempted happened: the cart still has its one line.
    let owner = &users[0];
    invoke(&w, "auth_login", json!({"userId": owner.1, "pin": owner.2})).unwrap();
    let cart = invoke(&w, "cart_current", json!({})).unwrap();
    assert_eq!(cart["lines"].as_array().unwrap().len(), 1);
    assert_eq!(cart["lines"][0]["quantity"], 1000);
}

#[test]
fn only_an_owner_makes_the_main_till() {
    let (_dir, w) = start();
    let input = json!({"input": workspace_input("Shop", "1234")});
    let created = invoke(&w, "setup_create_workspace", input).unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    for (role, pin) in [("manager", "2222"), ("cashier", "3333")] {
        let input = json!({"input": {"displayName": role, "role": role, "pin": pin}});
        let who = invoke(&w, "staff_create", input).unwrap()["userId"].clone();
        let mine = json!({"userId": created["ownerUserId"], "pin": "1234"});
        invoke(&w, "auth_login", json!({"userId": who, "pin": pin})).unwrap();
        let e = invoke(&w, "shop_make_main", json!({})).unwrap_err();
        assert_eq!(e["code"], "PERMISSION_DENIED", "{role}: {e}");
        invoke(&w, "auth_login", mine).unwrap();
    }
    invoke(&w, "auth_logout", json!({})).unwrap();
    let e = invoke(&w, "shop_make_main", json!({})).unwrap_err();
    assert_eq!(e["code"], "SESSION_LOCKED", "{e}");
}

#[test]
fn a_failed_sign_in_keeps_the_current_session() {
    // Regression: auth_login used to end the current session before checking the PIN.
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let wrong = invoke(&w, "auth_login", json!({"userId": owner, "pin": "9999"}));
    assert_eq!(code("auth_login", &wrong).as_deref(), Some("AUTH_PIN_INVALID"));
    let state = invoke(&w, "app_bootstrap_state", json!({})).unwrap();
    assert_eq!(state["session"]["userId"], owner.as_str());
    assert_eq!(state["setupComplete"], true);
    assert_eq!(state["workspace"]["registerName"], "Till 1");
    assert_eq!(state["workspace"]["mode"], "sandbox");
    // A successful switch ends the previous session in the sessions table.
    let cashier = invoke(
        &w,
        "staff_create",
        json!({"input": {"displayName": "Cal", "role": "cashier", "pin": "3333"}}),
    )
    .unwrap();
    let s = invoke(
        &w,
        "auth_login",
        json!({"userId": cashier["userId"], "pin": "3333"}),
    )
    .unwrap();
    assert_eq!(s["role"], "cashier");
    let services = w.clone();
    let db = services.db.as_ref().unwrap().clone();
    let (open, closed): (i64, i64) = runtime().block_on(async move {
        sqlx::query_as("SELECT sum(ended_at IS NULL), sum(ended_at IS NOT NULL) FROM staff_sessions")
            .fetch_one(db.readers())
            .await
            .unwrap()
    });
    assert_eq!((open, closed), (1, 1));
}

#[test]
fn an_approval_round_trip_end_to_end() {
    // E05-T04 through the shell: APPROVAL_REQUIRED carries the scope, a manager's PIN turns
    // it into a token, a failed attempt keeps the token, a successful one uses it up.
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let manager = invoke(
        &w,
        "staff_create",
        json!({"input": {"displayName": "Mia", "role": "manager", "pin": "2222"}}),
    )
    .unwrap();
    let cashier = invoke(
        &w,
        "staff_create",
        json!({"input": {"displayName": "Cal", "role": "cashier", "pin": "3333"}}),
    )
    .unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["variants"][0]["sku"] = json!("COLA");
    invoke(&w, "product_create", product).unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": cashier["userId"], "pin": "3333"}),
    )
    .unwrap();
    let cart = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-000000000009", "raw": "COLA", "source": "manual"}),
    )
    .unwrap()["cart"]
        .clone();
    let revision = cart["revision"].clone();

    let void = |token: Value, revision: Value| {
        invoke(
            &w,
            "cart_void",
            json!({"revision": revision, "reason": "walked out", "approvalTokenId": token}),
        )
    };
    let refused = void(Value::Null, revision.clone()).unwrap_err();
    assert_eq!(refused["code"], "APPROVAL_REQUIRED");
    let scope = refused["details"]["scope"].clone();
    assert_eq!(scope["permission"], "cart_void");
    assert_eq!(scope["entityId"], cart["cartId"]);

    let token = invoke(
        &w,
        "auth_request_approval",
        json!({"approverUserId": manager["userId"], "pin": "2222", "scope": scope}),
    )
    .unwrap();
    let id = token["approvalTokenId"].clone();
    // A stale revision fails for another reason: the token is kept for the retry.
    let stale = void(id.clone(), json!(0)).unwrap_err();
    assert_eq!(stale["code"], "CART_REVISION_MISMATCH");
    let done = void(id.clone(), revision.clone()).unwrap();
    assert_eq!(done["lines"].as_array().unwrap().len(), 0);
    // Used up.
    let again = void(id, json!(0)).unwrap_err();
    assert_eq!(again["code"], "APPROVAL_INVALID");
}

#[test]
fn a_cash_sale_end_to_end() {
    // E09-T08 through the shell: short tender reports what is still due; enough cash
    // completes with a receipt number, change, and a fresh cart.
    let out = tempfile::tempdir().unwrap();
    let (_dir, w) = start_with(Some(Arc::new(ImportDialog {
        open: std::path::PathBuf::new(),
        save_dir: out.path().to_path_buf(),
    })));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["variants"][0]["sku"] = json!("COLA");
    invoke(&w, "product_create", product).unwrap();
    let cart = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-00000000000a", "raw": "COLA", "source": "manual"}),
    )
    .unwrap()["cart"]
        .clone();
    let pay = |amount: i64| {
        invoke(
            &w,
            "checkout_complete",
            json!({
                "cartId": cart["cartId"], "revision": cart["revision"],
                "tenders": [{"kind": "cash", "amount": amount, "reference": null}]
            }),
        )
    };
    let short = pay(40).unwrap_err();
    assert_eq!(short["code"], "TENDER_INSUFFICIENT");
    assert_eq!(short["details"]["remaining"], 60);
    let done = pay(500).unwrap();
    assert_eq!(done["receiptNumber"], "R01-000001");
    assert_eq!(
        (done["total"].as_i64(), done["change"].as_i64()),
        (Some(100), Some(400))
    );
    assert_eq!(done["syncPending"], true);
    let next = invoke(&w, "cart_current", json!({})).unwrap();
    assert_ne!(next["cartId"], cart["cartId"]);
    assert_eq!(next["lines"].as_array().unwrap().len(), 0);
    // The receipt, as stored, for the last sale.
    let receipt = invoke(&w, "receipt_get", json!({"saleId": null, "widthMm": 58})).unwrap();
    assert_eq!(receipt["receiptNumber"], "R01-000001");
    assert_eq!(receipt["columns"], 32);
    let text: Vec<&str> = receipt["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert!(
        text.iter()
            .any(|l| l.starts_with("Change") && l.ends_with("4.00")),
        "{text:?}"
    );
    assert!(text.iter().all(|l| l.chars().count() <= 32));
    // Printed on the virtual printer; a second copy is a reprint.
    let printed = invoke(&w, "receipt_print", json!({"saleId": null})).unwrap();
    assert_eq!(
        (printed["status"].as_str(), printed["reprint"].as_bool()),
        (Some("completed"), Some(false))
    );
    let again = invoke(&w, "receipt_print", json!({"saleId": null})).unwrap();
    assert_eq!(again["reprint"], true);
    let services = w.clone();
    assert!(services.data_dir.join("virtual-printer/R01-000001.bin").exists());
    // Paying the old cart again gives the same sale: its answer may have been lost.
    assert_eq!(pay(500).unwrap()["receiptNumber"], "R01-000001");
    let sales = invoke(
        &w,
        "sales_list",
        json!({"filter": {}, "after": null, "limit": null}),
    );
    assert_eq!(sales.unwrap()["rows"].as_array().unwrap().len(), 1);

    // E12: the cola comes back. Found by the receipt number, previewed, then made.
    let sale = invoke(&w, "return_find", json!({"receiptNumber": "R01-000001"})).unwrap();
    assert_eq!(sale["lines"][0]["available"], 1000);
    let lines =
        json!([{"saleLineId": sale["lines"][0]["saleLineId"], "quantity": 1000, "disposition": "restock"}]);
    let plan = invoke(
        &w,
        "return_preview",
        json!({"saleId": sale["saleId"], "lines": lines}),
    )
    .unwrap();
    assert_eq!(plan["total"], 100);
    let make = |refund: i64| {
        invoke(
            &w,
            "return_create",
            json!({"saleId": sale["saleId"], "lines": lines, "reason": "defective", "note": null,
                   "refunds": [{"kind": "cash", "amount": refund, "reference": null}], "beyondDrawer": false, "approvalTokenId": null}),
        )
    };
    let wrong = make(90).unwrap_err();
    assert_eq!(wrong["code"], "RETURN_REFUND_MISMATCH");
    let done = make(100).unwrap();
    assert_eq!(done["returnNumber"], "R01-R-000001");
    assert_eq!(done["originalReceiptNumber"], "R01-000001");
    // Nothing more to return.
    assert_eq!(make(100).unwrap_err()["code"], "RETURN_QTY_EXCEEDS");
    let refund = invoke(
        &w,
        "return_receipt_get",
        json!({"returnId": done["returnId"], "widthMm": 58}),
    )
    .unwrap();
    assert_eq!(refund["receiptNumber"], "R01-R-000001");
    assert!(
        refund["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["text"].as_str().unwrap().starts_with("REFUND TOTAL"))
    );
    let printed = invoke(&w, "return_receipt_print", json!({"returnId": done["returnId"]})).unwrap();
    assert_eq!(printed["status"], "completed");
    assert!(
        services
            .data_dir
            .join("virtual-printer/R01-R-000001.bin")
            .exists()
    );

    // E12-T03: the sale in the history, with its return.
    let page = invoke(
        &w,
        "sales_list",
        json!({"filter": {"from": null, "to": null, "receipt": "1", "cashierUserId": null, "tender": "cash"}, "after": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page["rows"][0]["refunded"], 100);
    assert_eq!(page["next"], Value::Null);
    let detail = invoke(&w, "sales_get", json!({"saleId": page["rows"][0]["saleId"]})).unwrap();
    assert_eq!(detail["lines"][0]["returned"], 1000);
    assert_eq!(detail["tenders"][0]["confirmationSource"], "operator");
    assert_eq!(detail["returns"][0]["returnNumber"], "R01-R-000001");
    let bad = invoke(
        &w,
        "sales_list",
        json!({"filter": {"from": "yesterday", "to": null, "receipt": null, "cashierUserId": null, "tender": null}, "after": null, "limit": null}),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");

    // E14-T04: export the day's lines where the save dialog says (the suggested name here).
    let day = page["rows"][0]["businessDate"].clone();
    let first = invoke(
        &w,
        "export_csv",
        json!({"dataset": "transactions", "range": {"from": day, "to": day}}),
    )
    .unwrap();
    assert_eq!(first["rows"], 1);
    let name = first["fileName"].as_str().unwrap();
    assert!(
        name.starts_with("transactions_") && name.ends_with(".csv"),
        "{name}"
    );
    assert_eq!(
        first["path"].as_str().unwrap(),
        out.path().join(name).display().to_string()
    );
    let bytes = std::fs::read(out.path().join(name)).unwrap();
    assert!(bytes.starts_with("\u{feff}receipt_number,".as_bytes()));
    let products = invoke(&w, "export_csv", json!({"dataset": "products", "range": null})).unwrap();
    assert_eq!(products["rows"], 1);
}

/// A save dialog that answers from a script and remembers the names it suggested.
#[derive(Default)]
struct ScriptedDialog {
    answers: std::sync::Mutex<Vec<Option<std::path::PathBuf>>>,
    suggested: std::sync::Mutex<Vec<String>>,
}

impl pos_runtime::FileDialog for ScriptedDialog {
    fn ask(
        &self,
        suggested: &str,
        filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter, ("PDF", ["pdf"].as_slice()));
        self.suggested.lock().unwrap().push(suggested.to_owned());
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(self.answers.lock().unwrap().remove(0));
        rx
    }
}

#[test]
fn a_receipt_pdf_end_to_end() {
    // E13-T04 / AT-08: no printer involved. Rust asks where to save (the dialog is scripted
    // here), writes the PDF and audits it; cancelling writes and records nothing.
    let out = tempfile::tempdir().unwrap();
    let dialog = Arc::new(ScriptedDialog::default());
    *dialog.answers.lock().unwrap() = vec![
        None,
        Some(out.path().join("my receipt")),
        Some(out.path().join("refund.pdf")),
    ];
    let (_dir, w) = start_with(Some(dialog.clone()));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("可口可乐 كولا");
    product["product"]["variants"][0]["sku"] = json!("COLA");
    invoke(&w, "product_create", product).unwrap();
    let cart = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-00000000000a", "raw": "COLA", "source": "manual"}),
    )
    .unwrap()["cart"]
        .clone();
    invoke(
        &w,
        "checkout_complete",
        json!({"cartId": cart["cartId"], "revision": cart["revision"],
               "tenders": [{"kind": "cash", "amount": 100, "reference": null}]}),
    )
    .unwrap();
    let sale = invoke(&w, "return_find", json!({"receiptNumber": "R01-000001"})).unwrap();
    let pdf = |args: Value| invoke(&w, "receipt_export_pdf", args);
    let exported = || {
        invoke(
            &w,
            "audit_list",
            json!({"filter": {"action": "receipt.exported_pdf", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
        )
        .unwrap()["rows"]
            .as_array()
            .unwrap()
            .clone()
    };

    // A sale or a return, not both and not neither.
    for (s, r) in [
        (Value::Null, Value::Null),
        (sale["saleId"].clone(), json!(UNKNOWN_ID)),
    ] {
        let e = pdf(json!({"saleId": s, "returnId": r, "paper": "a4"})).unwrap_err();
        assert_eq!(e["code"], "VALIDATION_FAILED");
    }
    // Cancelled: nothing saved, nothing recorded.
    assert_eq!(
        pdf(json!({"saleId": sale["saleId"], "returnId": null, "paper": "receipt"})).unwrap(),
        Value::Null
    );
    assert!(exported().is_empty());
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
    // Saved: ".pdf" is added to a bare name; the file is a PDF; the save is audited.
    let saved = pdf(json!({"saleId": sale["saleId"], "returnId": null, "paper": "a4"})).unwrap();
    assert_eq!(saved["fileName"], "my receipt.pdf");
    let bytes = std::fs::read(out.path().join("my receipt.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF-"), "not a PDF");
    let rows = exported();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["entityType"], "receipt");
    let meta: Value = serde_json::from_str(rows[0]["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(meta["file"], "my receipt.pdf");
    assert_eq!(meta["format"], "a4");
    assert_eq!(meta["receiptNumber"], "R01-000001");
    // Only the temporary file's rename leaves the folder: no ".tmp" behind.
    let names: Vec<String> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["my receipt.pdf".to_owned()]);

    // A return's refund receipt, on the till's paper width (80 mm by default).
    let lines =
        json!([{"saleLineId": sale["lines"][0]["saleLineId"], "quantity": 1000, "disposition": "restock"}]);
    let done = invoke(
        &w,
        "return_create",
        json!({"saleId": sale["saleId"], "lines": lines, "reason": "defective", "note": null,
               "refunds": [{"kind": "cash", "amount": 100, "reference": null}], "beyondDrawer": false, "approvalTokenId": null}),
    )
    .unwrap();
    let saved = pdf(json!({"saleId": null, "returnId": done["returnId"], "paper": "receipt"})).unwrap();
    assert_eq!(saved["fileName"], "refund.pdf");
    assert!(
        std::fs::read(out.path().join("refund.pdf"))
            .unwrap()
            .starts_with(b"%PDF-")
    );
    assert_eq!(exported().len(), 2);
    assert_eq!(
        *dialog.suggested.lock().unwrap(),
        vec![
            "receipt-R01-000001.pdf",
            "receipt-R01-000001-A4.pdf",
            "refund-R01-R-000001.pdf"
        ]
    );
}

#[test]
fn stock_figures_checked_and_rebuilt_end_to_end() {
    // E11-T06 through the shell: a stock figure changed outside the app is found by
    // `stock_verify`, named as the stock screen shows it, and `stock_rebuild` puts it back
    // and audits it.
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("Tea");
    product["product"]["variants"][0]["sku"] = json!("TEA");
    let made = invoke(&w, "product_create", product).unwrap();
    let variant = made["variants"][0]["variantId"].clone();
    invoke(
        &w,
        "inventory_post_document",
        json!({"draft": {"docType": "receipt", "reason": null, "supplierName": null, "reference": null, "note": null,
                         "lines": [{"variantId": variant, "quantity": 12000, "unitCost": null}]}}),
    )
    .unwrap();
    assert_eq!(invoke(&w, "stock_verify", json!({})).unwrap(), json!([]));

    let db = w.clone().db.as_ref().unwrap().clone();
    runtime().block_on(async {
        sqlx::query("UPDATE stock_balances SET on_hand_milli = 999")
            .execute(db.writer())
            .await
            .unwrap();
    });
    let drift = invoke(&w, "stock_verify", json!({})).unwrap();
    let row = &drift.as_array().unwrap()[..];
    assert_eq!(row.len(), 1, "{drift}");
    assert_eq!(
        (
            row[0]["itemName"].as_str(),
            row[0]["sku"].as_str(),
            row[0]["bucket"].as_str(),
            row[0]["recorded"].as_i64(),
            row[0]["fromMovements"].as_i64(),
        ),
        (
            Some("Tea"),
            Some("TEA"),
            Some("sellable"),
            Some(999),
            Some(12_000)
        )
    );
    assert!(!row[0]["locationName"].as_str().unwrap().is_empty());
    assert_eq!(row[0]["variantId"], variant);

    let fixed = invoke(&w, "stock_rebuild", json!({})).unwrap();
    assert_eq!(fixed, drift, "the rebuild reports what it repaired");
    assert_eq!(invoke(&w, "stock_verify", json!({})).unwrap(), json!([]));
    let audited = invoke(
        &w,
        "audit_list",
        json!({"filter": {"action": "inventory.projection_rebuilt", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(audited["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn a_z_summary_pdf_end_to_end() {
    // E15-T02 + E13-T04: a closed session's Z summary saved as a PDF through the same Save
    // dialog as receipts. Rust renders the stored summary and writes the file; cancelling
    // writes and records nothing; the save is audited with the session's number.
    let out = tempfile::tempdir().unwrap();
    let dialog = Arc::new(ScriptedDialog::default());
    *dialog.answers.lock().unwrap() = vec![
        None,
        Some(out.path().join("z.pdf")),
        Some(out.path().join("z-a4")),
    ];
    let (_dir, w) = start_with(Some(dialog.clone()));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let pdf = |args: Value| invoke(&w, "cash_session_z_export_pdf", args);
    // No closed session yet: nothing to save, and the dialog is never shown.
    let none = pdf(json!({"sessionId": null, "paper": "a4"})).unwrap_err();
    assert_eq!(none["code"], "VALIDATION_FAILED");
    assert!(dialog.suggested.lock().unwrap().is_empty());

    invoke(&w, "cash_session_open", json!({"float": 5000})).unwrap();
    let closed = invoke(
        &w,
        "cash_session_close",
        json!({"counted": 4990, "read": [], "note": "short a coin"}),
    )
    .unwrap();
    let session = closed["session"]["cashSessionId"].clone();
    let exported = || {
        invoke(
            &w,
            "audit_list",
            json!({"filter": {"action": "receipt.exported_pdf", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
        )
        .unwrap()["rows"]
            .as_array()
            .unwrap()
            .clone()
    };

    // Cancelled: nothing saved, nothing recorded.
    assert_eq!(
        pdf(json!({"sessionId": session, "paper": "receipt"})).unwrap(),
        Value::Null
    );
    assert!(exported().is_empty());
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
    // The till's roll (80 mm by default), by session id.
    let saved = pdf(json!({"sessionId": session, "paper": "receipt"})).unwrap();
    assert_eq!(saved["fileName"], "z.pdf");
    assert!(
        std::fs::read(out.path().join("z.pdf"))
            .unwrap()
            .starts_with(b"%PDF-")
    );
    // A4, as the last closed session; ".pdf" is added to a bare name.
    let saved = pdf(json!({"sessionId": null, "paper": "a4"})).unwrap();
    assert_eq!(saved["fileName"], "z-a4.pdf");
    let bytes = std::fs::read(out.path().join("z-a4.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    assert_eq!(
        *dialog.suggested.lock().unwrap(),
        vec![
            "z-summary-R01-Z-0001.pdf",
            "z-summary-R01-Z-0001.pdf",
            "z-summary-R01-Z-0001-A4.pdf"
        ]
    );
    let rows = exported();
    assert_eq!(rows.len(), 2);
    let meta: Value = serde_json::from_str(rows[0]["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(
        (
            meta["receiptNumber"].as_str(),
            meta["format"].as_str(),
            meta["file"].as_str()
        ),
        (Some("R01-Z-0001"), Some("a4"), Some("z-a4.pdf"))
    );
    assert_eq!(rows[0]["entityType"], "receipt");
    // An unknown session: refused before the dialog.
    let unknown = pdf(json!({"sessionId": UNKNOWN_ID, "paper": "a4"})).unwrap_err();
    assert_eq!(unknown["code"], "VALIDATION_FAILED");
    assert_eq!(dialog.suggested.lock().unwrap().len(), 3);
}

#[test]
fn a_cash_session_end_to_end() {
    // E15-T02 through the shell: open with a float, sell for cash, close with a count,
    // then read and print the Z summary.
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let state = invoke(&w, "cash_session_current", json!({})).unwrap();
    // A new till starts in sandbox: practice sales need no drawer.
    assert_eq!(
        (state["session"].clone(), state["required"].clone()),
        (Value::Null, json!(false))
    );
    let bad = invoke(&w, "cash_session_open", json!({"float": -1})).unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");
    let opened = invoke(&w, "cash_session_open", json!({"float": 5000})).unwrap();
    assert_eq!(opened["session"]["number"], "R01-Z-0001");
    // Counts are blind, the owner's too, until the shop says otherwise.
    assert_eq!(
        (opened["blind"].clone(), opened["expected"].clone()),
        (json!(true), Value::Null)
    );
    let settings = invoke(&w, "settings_get", json!({})).unwrap();
    let all = settings.as_array().or(settings["settings"].as_array()).unwrap();
    let blind = all.iter().find(|s| s["key"] == "cash.blind_count").unwrap();
    invoke(
        &w,
        "settings_update",
        json!({"key": "cash.blind_count", "value": false, "baseVersion": blind["version"]}),
    )
    .unwrap();
    let now = invoke(&w, "cash_session_current", json!({})).unwrap();
    assert_eq!(now["expected"], 5000);
    let again = invoke(&w, "cash_session_open", json!({"float": 5000})).unwrap_err();
    assert_eq!(again["code"], "CASH_SESSION_ALREADY_OPEN");

    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["variants"][0]["sku"] = json!("COLA");
    invoke(&w, "product_create", product).unwrap();
    let cart = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-00000000000b", "raw": "COLA", "source": "manual"}),
    )
    .unwrap()["cart"]
        .clone();
    invoke(
        &w,
        "checkout_complete",
        json!({"cartId": cart["cartId"], "revision": cart["revision"],
               "tenders": [{"kind": "cash", "amount": 500, "reference": null}]}),
    )
    .unwrap();
    let now = invoke(&w, "cash_session_current", json!({})).unwrap();
    assert_eq!(now["expected"], 5100); // 50.00 + the 1.00 sale
    assert_eq!(now["totals"]["tenders"][0]["kind"], "cash");
    // To the safe, and back again.
    let move_cash = |kind: &str, reason: Value| {
        invoke(
            &w,
            "cash_move",
            json!({"kind": kind, "amount": 1000, "reason": reason, "approvalTokenId": null}),
        )
    };
    let now = move_cash("drop", Value::Null).unwrap();
    assert_eq!(
        (now["expected"].as_i64(), now["movements"][0]["kind"].as_str()),
        (Some(4100), Some("drop"))
    );
    assert_eq!(
        move_cash("paid_in", Value::Null).unwrap_err()["code"],
        "VALIDATION_FAILED"
    );
    move_cash("paid_in", json!("taken back out of the safe")).unwrap();

    let closed = invoke(
        &w,
        "cash_session_close",
        json!({"counted": 5090, "read": [], "note": "short a coin"}),
    )
    .unwrap();
    assert_eq!(
        (closed["expected"].as_i64(), closed["variance"].as_i64()),
        (Some(5100), Some(-10))
    );
    assert_eq!(closed["session"]["open"], false);
    let z = invoke(
        &w,
        "cash_session_z_get",
        json!({"sessionId": null, "widthMm": 58}),
    )
    .unwrap();
    assert_eq!(z["receiptNumber"], "R01-Z-0001");
    let printed = invoke(&w, "cash_session_z_print", json!({"sessionId": null})).unwrap();
    assert_eq!(printed["status"], "completed");
    let services = w.clone();
    assert!(services.data_dir.join("virtual-printer/R01-Z-0001.bin").exists());
    let gone = invoke(
        &w,
        "cash_session_close",
        json!({"counted": 0, "read": [], "note": null}),
    )
    .unwrap_err();
    assert_eq!(gone["code"], "CASH_SESSION_REQUIRED");

    // Going live: the owner's PIN; then the till is live and sales need an open drawer.
    let wrong = invoke(&w, "register_go_live", json!({"pinCode": "9999"})).unwrap_err();
    assert_eq!(wrong["code"], "AUTH_PIN_INVALID");
    invoke(&w, "register_go_live", json!({"pinCode": "1234"})).unwrap();
    let boot = invoke(&w, "app_bootstrap_state", json!({})).unwrap();
    assert_eq!(boot["workspace"]["mode"], "live");
    assert_eq!(
        invoke(&w, "cash_session_current", json!({})).unwrap()["required"],
        true
    );
    let again = invoke(&w, "register_go_live", json!({"pinCode": "1234"})).unwrap_err();
    assert_eq!(again["code"], "VALIDATION_FAILED");

    // E04-T03: settings, then the idle lock ends the session.
    let all = invoke(&w, "settings_get", json!({})).unwrap();
    let width = all
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "receipt.paper_width_mm")
        .unwrap()
        .clone();
    assert_eq!(
        (width["value"].as_i64(), width["kind"]["type"].as_str()),
        (Some(80), Some("choice"))
    );
    let changed = invoke(
        &w,
        "settings_update",
        json!({"key": "receipt.paper_width_mm", "value": 58, "baseVersion": width["version"]}),
    )
    .unwrap();
    assert_eq!(changed["value"], 58);
    let bad = invoke(
        &w,
        "settings_update",
        json!({"key": "receipt.paper_width_mm", "value": {"oops": 1}, "baseVersion": changed["version"]}),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");
    let prefs = invoke(&w, "app_preferences", json!({})).unwrap();
    assert_eq!(
        (prefs["scannerSuffix"].as_str(), prefs["lockTimeoutSecs"].as_u64()),
        (Some("Enter"), Some(300))
    );
    invoke(&w, "auth_lock", json!({})).unwrap();
    assert_eq!(
        invoke(&w, "app_preferences", json!({})).unwrap_err()["code"],
        "SESSION_LOCKED"
    );
}

/// Opens a given file, and saves the error report into a folder.
struct ImportDialog {
    open: std::path::PathBuf,
    save_dir: std::path::PathBuf,
}

impl pos_runtime::FileDialog for ImportDialog {
    fn ask(
        &self,
        suggested: &str,
        filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter.0, "CSV");
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(self.save_dir.join(suggested)));
        rx
    }
    fn open(&self, filter: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter, ("CSV", ["csv", "txt"].as_slice()));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(self.open.clone()));
        rx
    }
}

#[test]
fn a_products_import_end_to_end() {
    // E06-T07: Rust opens the file the dialog names; the screen sends only the mapping.
    let out = tempfile::tempdir().unwrap();
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/catalogue/demo20.csv");
    let dialog = Arc::new(ImportDialog {
        open: fixture,
        save_dir: out.path().to_path_buf(),
    });
    let (_dir, w) = start_with(Some(dialog));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let preview = invoke(&w, "import_products_open", json!({})).unwrap();
    assert_eq!(preview["fileName"], "demo20.csv");
    assert_eq!(preview["totalRows"], 22);
    assert_eq!(preview["delimiter"], ",");
    assert_eq!(preview["header"][0], "name");
    let job = preview["jobId"].clone();
    // Without the price column: refused.
    let mut mapping: Vec<Value> = preview["mapping"].as_array().unwrap().clone();
    let no_price: Vec<Value> = mapping
        .iter()
        .filter(|m| m["column"] != "price")
        .cloned()
        .collect();
    let e = invoke(
        &w,
        "import_products_validate",
        json!({"jobId": job, "mapping": no_price, "onDuplicate": "error"}),
    )
    .unwrap_err();
    assert_eq!(e["code"], "VALIDATION_FAILED");
    let summary = invoke(
        &w,
        "import_products_validate",
        json!({"jobId": job, "mapping": mapping, "onDuplicate": "error"}),
    )
    .unwrap();
    assert_eq!(
        (
            summary["validRows"].as_u64(),
            summary["productsToCreate"].as_u64()
        ),
        (Some(22), Some(20))
    );
    let before = invoke(&w, "import_products_progress", json!({"jobId": job})).unwrap();
    assert_eq!(
        (before["rowsDone"].as_u64(), before["rowsTotal"].as_u64()),
        (Some(0), Some(22))
    );
    let done = invoke(&w, "import_products_commit", json!({"jobId": job})).unwrap();
    assert_eq!(done["productsCreated"], 20);
    let after = invoke(&w, "import_products_progress", json!({"jobId": job})).unwrap();
    assert_eq!(
        (after["rowsDone"].as_u64(), after["rowsTotal"].as_u64()),
        (Some(22), Some(22))
    );
    let list = invoke(
        &w,
        "product_list",
        json!({"filter": {"query": "", "status": "active", "trackStock": null, "categoryId": null}, "offset": 0, "limit": 50}),
    )
    .unwrap();
    assert_eq!(list["total"], 20);
    // The same file again: every product exists, so every row is a duplicate; the report lists them.
    let again = invoke(&w, "import_products_open", json!({})).unwrap();
    mapping = again["mapping"].as_array().unwrap().clone();
    let s = invoke(
        &w,
        "import_products_validate",
        json!({"jobId": again["jobId"], "mapping": mapping, "onDuplicate": "error"}),
    )
    .unwrap();
    assert_eq!(s["duplicateRows"], 22);
    assert_eq!(s["problems"][0]["status"], "duplicate_existing");
    let saved = invoke(
        &w,
        "import_products_error_report",
        json!({"jobId": again["jobId"]}),
    )
    .unwrap();
    assert_eq!(saved["fileName"], "demo20-errors.csv");
    let report = std::fs::read_to_string(out.path().join("demo20-errors.csv")).unwrap();
    assert_eq!(report.lines().count(), 23);
    invoke(&w, "import_products_cancel", json!({"jobId": again["jobId"]})).unwrap();
}

#[test]
fn at01_new_business_twenty_products_and_a_cash_sale() {
    // AT-01 (PRD §16.4.1): a new business creates its profile, adds at least 20 products and
    // completes a cash sale, all on this machine. Stage 2 has no network client at all (no
    // sync transport exists yet and the CSP allows only local content), so nothing here can
    // reach a cloud.
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/catalogue/demo20.csv");
    let out = tempfile::tempdir().unwrap();
    let (_dir, w) = start_with(Some(Arc::new(ImportDialog {
        open: fixture,
        save_dir: out.path().to_path_buf(),
    })));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Corner Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    // The profile.
    let profile = invoke(&w, "business_profile_get", json!({})).unwrap();
    let mut input = json!({"name": "Corner Shop", "legalName": null, "taxRegistrationNo": "GB123456789",
        "addressLines": ["1 High Street"], "phone": null, "email": null, "registerName": "Front till"});
    input["name"] = profile["name"].clone();
    invoke(
        &w,
        "business_profile_update",
        json!({"input": input, "businessVersion": profile["businessVersion"], "registerVersion": profile["registerVersion"]}),
    )
    .unwrap();
    // 20 products from the demo file.
    let preview = invoke(&w, "import_products_open", json!({})).unwrap();
    invoke(
        &w,
        "import_products_validate",
        json!({"jobId": preview["jobId"], "mapping": preview["mapping"], "onDuplicate": "error"}),
    )
    .unwrap();
    assert_eq!(
        invoke(&w, "import_products_commit", json!({"jobId": preview["jobId"]})).unwrap()["productsCreated"],
        20
    );
    // AT-02 on the way: found by barcode, by SKU and by name.
    let by_code = invoke(&w, "catalog_lookup_code", json!({"code": "4006381333931"})).unwrap();
    assert_eq!(by_code["name"], "Cola 330ml");
    let by_sku = invoke(&w, "catalog_lookup_code", json!({"code": "BREAD-W"})).unwrap();
    assert_eq!(by_sku["name"], "White Bread");
    let by_name = invoke(&w, "catalog_search", json!({"query": "banan", "limit": 5})).unwrap();
    assert_eq!(by_name[0]["name"], "Bananas");
    // E09-T04: stock on hand comes with each stock-tracked result (nothing received yet).
    let stock = &by_name[0]["onHand"];
    if by_name[0]["trackStock"] == true {
        assert_eq!(stock, 0);
    } else {
        assert_eq!(stock, &Value::Null);
    }
    // The test cash sale: two scans (one barcode, one SKU), paid in cash with change.
    let mut cart = Value::Null;
    for (i, code) in ["4006381333931", "BREAD-W"].iter().enumerate() {
        cart = invoke(
            &w,
            "scan_submit",
            json!({"scanEventId": format!("0190a5b0-0000-7000-8000-0000000001{i:02}"), "raw": code, "source": "manual"}),
        )
        .unwrap()["cart"]
            .clone();
    }
    assert_eq!(cart["lines"].as_array().unwrap().len(), 2);
    let done = invoke(
        &w,
        "checkout_complete",
        json!({"cartId": cart["cartId"], "revision": cart["revision"],
               "tenders": [{"kind": "cash", "amount": 500, "reference": null}]}),
    )
    .unwrap();
    assert_eq!(done["receiptNumber"], "R01-000001");
    assert_eq!(
        (done["total"].as_i64(), done["change"].as_i64()),
        (Some(260), Some(240))
    );
    // Saved here, waiting for a cloud that is not linked.
    assert_eq!(done["syncPending"], true);
    let receipt = invoke(&w, "receipt_get", json!({"saleId": null, "widthMm": 80})).unwrap();
    let text: Vec<&str> = receipt["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert!(text.iter().any(|l| l.trim() == "Corner Shop"), "{text:?}");
    assert!(text.iter().any(|l| l.contains("Tax no. GB123456789")), "{text:?}");
}

/// E19-T03: a backup, a change after it, then the restore (which needs the owner to
/// confirm the loss on an unlinked till). The restored database has no trace of the change,
/// records who restored what, and keeps the replaced database as a `pre_restore` backup.
#[test]
fn a_restore_puts_the_till_back_to_the_backup_and_records_it() {
    let (dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let made = invoke(&w, "backup_now", json!({})).unwrap();
    let id = made["id"].as_str().unwrap().to_owned();
    assert_eq!(made["kind"], "manual");
    let check = invoke(&w, "backup_verify", json!({"backupId": id})).unwrap();
    assert_eq!(check["restorable"], true, "{check}");

    // A product made after the backup.
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    invoke(&w, "product_create", product).unwrap();

    // Not confirmed: refused, nothing changes.
    let refused = invoke(
        &w,
        "backup_restore",
        json!({"backupId": id, "confirmLoss": false}),
    );
    assert_eq!(
        code("backup_restore", &refused).as_deref(),
        Some("VALIDATION_FAILED")
    );
    let status = invoke(&w, "backup_status", json!({})).unwrap();
    assert_eq!(status["linked"], false);
    assert!(
        status["backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"] == id.as_str())
    );

    invoke(&w, "backup_restore", json!({"backupId": id, "confirmLoss": true})).unwrap();

    // What the app finds when it starts again.
    runtime().block_on(async {
        let db = pos_local_db::LocalDb::open(&pos_local_db::DbOptions::in_dir(dir.path()))
            .await
            .unwrap();
        let q = |sql: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, i64>(sql)
                    .fetch_one(db.readers())
                    .await
                    .unwrap()
            }
        };
        assert_eq!(
            q("SELECT count(*) FROM products").await,
            0,
            "the product after the backup is gone"
        );
        assert_eq!(
            q("SELECT count(*) FROM audit_events WHERE action = 'backup.restored'").await,
            1
        );
        assert!(
            db.backups()
                .iter()
                .any(|b| b.meta.kind == pos_local_db::backup::BackupKind::PreRestore),
            "the replaced database is kept"
        );
        db.close().await;
    });
}

/// A save dialog for the full export: answers with a path in `dir`, or cancels.
struct ZipDialog {
    to: Option<std::path::PathBuf>,
}

impl pos_runtime::FileDialog for ZipDialog {
    fn ask(
        &self,
        suggested: &str,
        filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter, ("ZIP", ["zip"].as_slice()));
        assert!(
            suggested.starts_with("sale-os-export-") && suggested.ends_with(".zip"),
            "{suggested}"
        );
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(self.to.clone());
        rx
    }
}

/// A dialog that saves to a path and opens a path.
struct OneFile(std::path::PathBuf);

impl pos_runtime::FileDialog for OneFile {
    fn ask(
        &self,
        suggested: &str,
        filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert!(suggested.starts_with("sale-os-setup-") && suggested.ends_with(".zip"));
        self.open(filter)
    }

    fn open(&self, filter: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter, ("ZIP", ["zip"].as_slice()));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(self.0.clone()));
        rx
    }
}

/// ADR-044: one shop's setup is saved, and the next shop starts with it: looked at first, made at once.
#[test]
fn the_next_shop_starts_from_the_first_ones_file() {
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("setup.zip");
    let till = || start_with(Some(Arc::new(OneFile(path.clone()))));
    let (_dir, first) = till();
    let mut input = workspace_input("First", "1234");
    input["currencyCode"] = json!("LKR");
    input["shopKind"] = json!("cafe");
    let made = invoke(&first, "setup_create_workspace", json!({ "input": input })).unwrap();
    invoke(
        &first,
        "auth_login",
        json!({"userId": made["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    invoke(
        &first,
        "category_save",
        json!({"categoryId": null, "name": "Drinks", "parentId": null, "icon": null, "colour": null, "baseVersion": null}),
    )
    .unwrap();
    let saved = invoke(&first, "shop_setup_save", json!({"costs": false})).unwrap();
    assert_eq!(
        (&saved["fileName"], &saved["products"]),
        (&json!("setup.zip"), &json!(0))
    );
    let audited = invoke(
        &first,
        "audit_list",
        json!({"filter": {"action": "data.setup_saved", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(audited["rows"].as_array().unwrap().len(), 1);

    let (_dir, second) = till();
    // Nothing was chosen yet.
    let mut input = workspace_input("Second", "4321");
    input["fromSetupFile"] = json!(true);
    let create = json!({ "input": input });
    assert_eq!(
        invoke(&second, "setup_create_workspace", create.clone()).unwrap_err()["code"],
        "NOT_FOUND"
    );
    let offer = invoke(&second, "shop_setup_open", json!({})).unwrap();
    assert_eq!(offer["answer"], "ready");
    assert_eq!(offer["shop"]["currencyCode"], "LKR");
    assert_eq!(offer["shop"]["shopKind"], "cafe");
    assert_eq!(offer["shop"]["categories"], 1);
    let made = invoke(&second, "setup_create_workspace", create).unwrap();
    invoke(
        &second,
        "auth_login",
        json!({"userId": made["ownerUserId"], "pin": "4321"}),
    )
    .unwrap();
    let categories = invoke(&second, "categories_list", json!({})).unwrap();
    assert_eq!(categories.as_array().unwrap().len(), 1);
    assert_eq!(
        invoke(&second, "business_profile_get", json!({})).unwrap()["name"],
        "Second"
    );

    let (_dir, third) = till();
    for (bytes, answer) in [
        (&b"holiday photos"[..], "notOurs"),
        (&std::fs::read(&path).unwrap()[40..], "damaged"),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let offer = invoke(&third, "shop_setup_open", json!({})).unwrap();
        assert_eq!((&offer["answer"], &offer["shop"]), (&json!(answer), &Value::Null));
    }
}

/// E19-T04: the owner saves the export where the dialog says; it is audited with the
/// file's name. Cancelling writes and records nothing.
#[test]
fn the_owner_exports_all_data_and_it_is_audited() {
    let out = tempfile::tempdir().unwrap();
    for to in [None, Some(out.path().join("everything"))] {
        let (_dir, w) = start_with(Some(Arc::new(ZipDialog { to: to.clone() })));
        let created = invoke(
            &w,
            "setup_create_workspace",
            json!({"input": workspace_input("Shop", "1234")}),
        )
        .unwrap();
        let owner = created["ownerUserId"].as_str().unwrap().to_owned();
        invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
        let done = invoke(&w, "data_export_full", json!({"password": null})).unwrap();
        let audited = invoke(
            &w,
            "audit_list",
            json!({"filter": {"action": "data.exported", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
        )
        .unwrap();
        let rows = audited["rows"].as_array().unwrap().len();
        if to.is_none() {
            assert_eq!(done, Value::Null);
            assert_eq!(rows, 0);
            continue;
        }
        assert_eq!(done["fileName"], "everything.zip");
        assert!(done["tables"].as_u64().unwrap() > 20, "{done}");
        let bytes = std::fs::read(out.path().join("everything.zip")).unwrap();
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert_eq!(rows, 1);
        assert_eq!(audited["rows"][0]["entityId"], "everything.zip");
    }
}

/// Every string (and empty optional) argument position in `args`, as a JSON pointer and the
/// guard's dotted path, with the key it sits under.
fn text_positions(args: &Value) -> Vec<(String, String, String)> {
    fn walk(v: &Value, pointer: &str, dotted: &str, key: &str, out: &mut Vec<(String, String, String)>) {
        match v {
            Value::String(_) | Value::Null => out.push((pointer.into(), dotted.into(), key.into())),
            Value::Array(items) => {
                for (i, x) in items.iter().enumerate() {
                    walk(x, &format!("{pointer}/{i}"), &format!("{dotted}[{i}]"), key, out);
                }
            }
            Value::Object(map) => {
                for (k, x) in map {
                    let d = if dotted.is_empty() {
                        k.clone()
                    } else {
                        format!("{dotted}.{k}")
                    };
                    walk(x, &format!("{pointer}/{k}"), &d, k, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(args, "", "", "", &mut out);
    out
}

/// Every file under `roots` with what is in it. SQLite takes its working files away a moment
/// after the till has closed; when one goes while this reads, it starts again from a new list, so
/// that no file is left out.
fn everything_in(roots: &[&std::path::Path]) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    fn read(roots: &[&std::path::Path]) -> std::io::Result<Vec<(std::path::PathBuf, Vec<u8>)>> {
        let mut files = Vec::new();
        let mut folders: Vec<_> = roots.iter().map(|r| r.to_path_buf()).collect();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder)? {
                let path = entry?.path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = std::fs::read(&path)?;
                    files.push((path, bytes));
                }
            }
        }
        Ok(files)
    }
    for _ in 0..100 {
        match read(roots) {
            Ok(files) => return files,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => panic!("{e}"),
        }
    }
    panic!("the files kept changing after the till had closed");
}

/// E19-T05 / PAY-005: a test card number typed into any text argument of any command is
/// refused before the command runs (a swipe, for scans and searches); and afterwards it is
/// nowhere on disk: not in the database, its WAL, the backups, or the logs.
#[test]
fn a_card_number_typed_anywhere_is_refused_and_stored_nowhere() {
    const PAN: &str = "4111 1111 1111 1111";
    const SWIPE: &str = "%B4111111111111111^TEST/CARD^2512101000000000000?";
    let logs = tempfile::tempdir().unwrap();
    let log = pos_observability::init(&pos_observability::LogConfig {
        dir: Some(logs.path().to_path_buf()),
        file_prefix: "sweep".into(),
        retention_days: 1,
        plain: false,
        stderr: false,
        default_filter: "debug".into(),
    })
    .ok();
    let (dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    invoke(&w, "backup_now", json!({})).unwrap();

    let never_stored = [
        "pin",
        "ownerPin",
        "password",
        "newPin",
        "currentPin",
        "recoveryKey",
    ];
    let mut swept = 0;
    let mut mistyped = Vec::new();
    for (cmd, _, args) in cases() {
        for (pointer, dotted, key) in text_positions(&args) {
            // An operation without arguments.
            if pointer.is_empty() {
                continue;
            }
            // Identifiers the app made (ids, epoch milliseconds) are not typed text.
            if never_stored.contains(&key.as_str())
                || key == "id"
                || key.ends_with("Id")
                || key.ends_with("Ids")
                || key.ends_with("Ms")
            {
                continue;
            }
            let mut a = args.clone();
            let typed = if ["raw", "query", "barcode", "files"].contains(&key.as_str()) {
                SWIPE
            } else {
                PAN
            };
            *a.pointer_mut(&pointer).unwrap() = Value::String(format!("note {typed}"));
            let e = invoke(&w, cmd, a).expect_err(cmd);
            // Not a text argument: a choice, a date or an amount type. It never reached the operation.
            if e["message"].as_str().unwrap().starts_with("bad arguments:") {
                mistyped.push(format!("{cmd} {dotted}"));
                continue;
            }
            assert_eq!(e["code"], "CARD_DATA_REJECTED", "{cmd} {dotted}: {e}");
            assert_eq!(e["details"]["field"], dotted.as_str(), "{cmd}");
            // Not even part of the number comes back. The correlation id is a random UUID and
            // can contain "4111" by chance (it did once on CI), so it is left out of the check.
            let mut shown = e.clone();
            shown.as_object_mut().unwrap().remove("correlationId");
            assert!(
                !shown.to_string().contains("4111"),
                "the refusal repeats the number: {e}"
            );
            swept += 1;
        }
    }
    eprintln!("{swept} refused; not text: {mistyped:#?}");
    assert!(swept > 80, "only {swept} text arguments were tried");
    // Typed with dashes, too.
    let (_, _, mut product) = cases().into_iter().find(|c| c.0 == "product_create").unwrap();
    product["product"]["name"] = json!("4111-1111-1111-1111");
    let e = invoke(&w, "product_create", product).unwrap_err();
    assert_eq!(e["details"]["field"], "product.name");

    drop(w);
    drop(log); // flushes the log file
    let mut files = everything_in(&[dir.path(), logs.path()]);
    // Events and receipts are packed in the database, so that nobody sees their text in the file.
    let texts = runtime().block_on(async {
        use pos_local_db::{DbOptions, LocalDb, packed};
        let db = LocalDb::open(&DbOptions::in_dir(dir.path())).await.unwrap();
        let rows: Vec<(String, Option<Vec<u8>>)> = sqlx::query_as(
            "SELECT payload_json, packed FROM outbox_events UNION ALL SELECT document_json, packed FROM receipts",
        )
        .fetch_all(db.readers())
        .await
        .unwrap();
        db.close().await;
        let text = |(text, packed)| packed::text(text, packed).unwrap();
        rows.into_iter().map(text).collect::<Vec<_>>().join("\n")
    });
    assert!(texts.contains("business"));
    files.push(("the events and receipts".into(), texts.into_bytes()));
    assert!(
        files
            .iter()
            .any(|(f, _)| f.extension().is_some_and(|e| e == "db"))
    );
    assert!(
        files.iter().any(|(f, _)| f.starts_with(logs.path())),
        "the test wrote no logs to check"
    );
    for (f, bytes) in &files {
        let text = String::from_utf8_lossy(bytes);
        for needle in ["4111111111111111", "4111 1111 1111 1111", "4111-1111-1111-1111"] {
            assert!(!text.contains(needle), "{} holds the card number", f.display());
        }
    }
    let logged: String = files
        .iter()
        .filter(|(f, _)| f.starts_with(logs.path()))
        .map(|(_, bytes)| std::str::from_utf8(bytes).unwrap())
        .collect();
    assert!(
        logged.contains("card data refused"),
        "the refusals were logged (and the log was read)"
    );
    eprintln!("{swept} text arguments refused; {} files clean", files.len());
}

/// The app over a given data folder and key store (ADR-023).
fn start_keyed(dir: &std::path::Path, keys: Arc<dyn pos_runtime::db_key::DbKeyStore>) -> Till {
    let hasher: Arc<dyn PinHasher> = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    Arc::new(runtime().block_on(AppServices::start_with(dir, None, hasher, keys)))
}

/// ADR-023: the till's data is encrypted with a key from the keychain; the owner can
/// read the recovery key (audited); on a computer whose keychain lacks the key, the app is
/// locked until the recovery key is typed, and a wrong one is refused.
#[test]
fn encrypted_till_recovery_key_and_unlock() {
    use pos_runtime::db_key::MemoryDbKey;
    let dir = tempfile::tempdir().unwrap();
    let keychain = Arc::new(MemoryDbKey::default());
    let recovery;
    {
        let w = start_keyed(dir.path(), keychain.clone());
        let created = invoke(
            &w,
            "setup_create_workspace",
            json!({"input": workspace_input("Shop", "1234")}),
        )
        .unwrap();
        let owner = created["ownerUserId"].as_str().unwrap().to_owned();
        invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
        let status = invoke(&w, "backup_status", json!({})).unwrap();
        assert_eq!(status["encrypted"], true, "{status}");
        assert_eq!(status["recoveryKeyConfirmed"], false);
        let key = invoke(&w, "security_recovery_key", json!({})).unwrap();
        recovery = key["text"].as_str().unwrap().to_owned();
        assert_eq!(recovery.split('-').count(), 8);
        // "I have it on paper" is not taken on trust: two groups are typed back from there.
        let part = |n: usize| json!({"group": n, "typed": key["groups"][n - 1]});
        for (parts, group) in [
            (json!([]), None),
            (json!([part(3), part(3)]), None),
            (json!([part(3), {"group": 7, "typed": "0000 0000 0"}]), Some("7")),
            (json!([part(3), {"group": 9, "typed": "0000 0000 0"}]), Some("9")),
        ] {
            let e = invoke(&w, "security_recovery_key_confirmed", json!({"parts": parts})).unwrap_err();
            assert_eq!(e["code"], "VALIDATION_FAILED");
            assert_eq!(e["details"]["value"].as_str(), group, "{e}");
        }
        let status = invoke(
            &w,
            "security_recovery_key_confirmed",
            json!({"parts": [part(3), part(7)]}),
        )
        .unwrap();
        assert_eq!(status["recoveryKeyConfirmed"], true);
        // No printer: nothing is printed, and nothing stands in a file instead.
        let words = json!({"title": "Recovery key", "about": "", "steps": []});
        let e = invoke(&w, "security_key_sheet_print", json!({"words": words})).unwrap_err();
        assert_eq!(e["code"], "DEVICE_UNAVAILABLE");
        assert!(!dir.path().join("virtual-printer").exists());
        let audited = invoke(
            &w,
            "audit_list",
            json!({"filter": {"action": "security.recovery_key_viewed", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
        )
        .unwrap();
        assert_eq!(audited["rows"].as_array().unwrap().len(), 1);
        assert!(
            !audited.to_string().contains(&recovery),
            "the key is not in the audit log"
        );
        // Not locked: unlocking is refused.
        let e = invoke(&w, "db_unlock", json!({"recoveryKey": recovery})).unwrap_err();
        assert_eq!(e["code"], "VALIDATION_FAILED");
        invoke(&w, "auth_logout", json!({})).unwrap();
    }
    let bytes = std::fs::read(dir.path().join("pos.db")).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"), "encrypted on disk");

    // A new Windows account (an empty keychain): locked, and the app says so.
    let empty = Arc::new(MemoryDbKey::default());
    {
        let w = start_keyed(dir.path(), empty.clone());
        let e = invoke(&w, "app_bootstrap_state", json!({})).unwrap_err();
        assert_eq!(e["code"], "STORE_LOCKED", "{e}");
        let wrong = "0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD";
        let e = invoke(&w, "db_unlock", json!({"recoveryKey": wrong})).unwrap_err();
        assert_eq!(e["code"], "STORE_LOCKED");
        let e = invoke(&w, "db_unlock", json!({"recoveryKey": "too short"})).unwrap_err();
        assert_eq!(e["code"], "VALIDATION_FAILED");
        assert!(
            empty.0.lock().unwrap().is_empty(),
            "nothing kept from a wrong key"
        );
        invoke(&w, "db_unlock", json!({"recoveryKey": recovery.to_lowercase()})).unwrap();
    }
    // After the restart it opens.
    let w = start_keyed(dir.path(), empty);
    let state = invoke(&w, "app_bootstrap_state", json!({})).unwrap();
    assert_eq!(state["setupComplete"], true);
}

/// Saves to a fixed folder, whatever the suggested name.
struct SaveInto(std::path::PathBuf);

impl pos_runtime::FileDialog for SaveInto {
    fn ask(
        &self,
        suggested: &str,
        _filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(self.0.join(suggested)));
        rx
    }
}

/// The entries of a ZIP whose local headers carry their sizes (as Sale OS writes them).
fn unzip(bytes: &[u8]) -> BTreeMap<String, String> {
    use std::io::Read;
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]) as usize;
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let mut out = BTreeMap::new();
    let mut i = 0;
    while u32_at(i) == 0x0403_4b50 {
        let compressed = u32_at(i + 18) as usize;
        let (name_len, extra_len) = (u16_at(i + 26), u16_at(i + 28));
        let name = String::from_utf8(bytes[i + 30..i + 30 + name_len].to_vec()).unwrap();
        let start = i + 30 + name_len + extra_len;
        let mut text = String::new();
        flate2::read::DeflateDecoder::new(&bytes[start..start + compressed])
            .read_to_string(&mut text)
            .unwrap();
        out.insert(name, text);
        i = start + compressed;
    }
    out
}

/// E19-T07: the diagnostics bundle holds the till's state and the redacted logs, and no PIN
/// hash, payload or card number.
#[test]
fn the_diagnostics_bundle_tells_support_enough_and_nothing_private() {
    let out = tempfile::tempdir().unwrap();
    let (dir, w) = start_with(Some(Arc::new(SaveInto(out.path().to_path_buf()))));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("Zebra Biscuits Deluxe");
    invoke(&w, "product_create", product).unwrap();
    // A log line that slipped a card number through (redaction at write time is the first line
    // of defence; the bundle masks again).
    std::fs::create_dir_all(dir.path().join("logs")).unwrap();
    std::fs::write(
        dir.path().join("logs/sale-os.2026-11-19.log"),
        "{\"msg\":\"reference 4111 1111 1111 1111 refused\"}\n",
    )
    .unwrap();

    let done = invoke(&w, "diagnostics_export", json!({})).unwrap();
    let peek = unzip(&std::fs::read(out.path().join(done["fileName"].as_str().unwrap())).unwrap());
    let peek: Value = serde_json::from_str(&peek["diagnostics.json"]).unwrap();
    assert_eq!(
        done["integrityOk"], true,
        "{}",
        peek["database"]["integrityCheck"]
    );
    assert_eq!(done["stockDrift"], 0);
    assert_eq!(done["files"], 2);
    let name = done["fileName"].as_str().unwrap();
    assert!(
        name.starts_with("sale-os-diagnostics-") && name.ends_with(".zip"),
        "{name}"
    );
    let files = unzip(&std::fs::read(out.path().join(name)).unwrap());
    let diag: Value = serde_json::from_str(&files["diagnostics.json"]).unwrap();
    assert_eq!(diag["database"]["integrityCheck"], json!(["ok"]));
    assert!(diag["database"]["schemaVersion"].as_i64().unwrap() >= 18);
    assert!(!diag["database"]["recentAudit"].as_array().unwrap().is_empty());
    assert!(!diag["database"]["settings"].as_array().unwrap().is_empty());
    assert!(
        diag["database"]["outbox"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["events"].as_i64() > Some(0))
    );
    assert_eq!(
        diag["app"]["encrypted"], false,
        "this harness runs without a keychain"
    );

    let all: String = files.values().cloned().collect();
    let hashes: Vec<String> = runtime().block_on(async {
        let db = pos_local_db::LocalDb::open(&pos_local_db::DbOptions::in_dir(dir.path()))
            .await
            .unwrap();
        let h = sqlx::query_scalar("SELECT pin_hash FROM staff_users")
            .fetch_all(db.readers())
            .await
            .unwrap();
        db.close().await;
        h
    });
    for h in &hashes {
        assert!(!all.contains(h.as_str()), "a PIN hash is in the bundle");
    }
    assert!(!all.contains("$argon2"));
    assert!(
        !all.contains("Zebra Biscuits Deluxe"),
        "no event payloads or business records"
    );
    assert!(!all.contains("4111 1111 1111 1111"), "the card number is masked");
    assert!(
        files["logs/sale-os.2026-11-19.log"].contains("1111]"),
        "masked, last four kept"
    );
}

/// Hands over each path in turn when asked to open a file.
#[derive(Default)]
struct LogoDialog {
    files: std::sync::Mutex<Vec<std::path::PathBuf>>,
}

impl pos_runtime::FileDialog for LogoDialog {
    fn ask(&self, _: &str, _: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(None);
        rx
    }
    fn open(&self, filter: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<std::path::PathBuf>> {
        assert_eq!(filter, ("Images", ["png", "jpg", "jpeg"].as_slice()));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(self.files.lock().unwrap().remove(0)));
        rx
    }
}

#[test]
fn the_owner_sets_and_removes_the_business_logo() {
    // SET-001: Rust opens the dialog; the image is shrunk to a PNG in app data and recorded
    // on the business. A file that is not an image is refused and changes nothing.
    let files = tempfile::tempdir().unwrap();
    let jpeg = files.path().join("shop logo.jpg");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/pos-receipts/tests/fixtures/logo-800x600.jpg"
        ),
        &jpeg,
    )
    .unwrap();
    let text = files.path().join("notes.png");
    std::fs::write(&text, "not an image").unwrap();
    let dialog = Arc::new(LogoDialog::default());
    *dialog.files.lock().unwrap() = vec![jpeg, text];
    let (dir, w) = start_with(Some(dialog));
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let profile = invoke(&w, "business_profile_get", json!({})).unwrap();
    assert_eq!(profile["hasLogo"], false);
    assert_eq!(invoke(&w, "business_logo_get", json!({})).unwrap(), Value::Null);

    let set = invoke(
        &w,
        "business_logo_choose",
        json!({"businessVersion": profile["businessVersion"]}),
    )
    .unwrap();
    assert_eq!(set["hasLogo"], true);
    let url = invoke(&w, "business_logo_get", json!({})).unwrap();
    assert!(url.as_str().unwrap().starts_with("data:image/png;base64,"));
    // It is with the shop's data, so that every backup has it, and not a file beside it.
    assert!(!dir.path().join("logo.png").exists());
    let state = invoke(&w, "app_bootstrap_state", json!({})).unwrap();
    assert_eq!(state["workspace"]["brand"]["hasLogo"], true);

    let refused = invoke(
        &w,
        "business_logo_choose",
        json!({"businessVersion": set["businessVersion"]}),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "VALIDATION_FAILED");
    assert_eq!(refused["details"]["field"], "logo");
    assert_eq!(refused["details"]["value"], "notAnImage");
    assert_eq!(
        invoke(&w, "business_logo_get", json!({})).unwrap(),
        url,
        "unchanged"
    );

    let cleared = invoke(
        &w,
        "business_logo_clear",
        json!({"businessVersion": set["businessVersion"]}),
    )
    .unwrap();
    assert_eq!(cleared["hasLogo"], false);
    assert_eq!(invoke(&w, "business_logo_get", json!({})).unwrap(), Value::Null);
}

#[test]
fn the_shops_own_pictures_are_kept_for_its_customers_screen() {
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let wide = image::RgbImage::from_pixel(2400, 1200, image::Rgb([30, 120, 60]));
    let mut png = std::io::Cursor::new(Vec::new());
    wide.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    for _ in 0..10 {
        invoke(&w, "display_picture_add", json!({"image": &png})).unwrap();
    }
    let all = invoke(&w, "display_pictures_list", json!({})).unwrap();
    assert_eq!(all.as_array().unwrap().len(), 10, "{all}");
    let eleventh = invoke(&w, "display_picture_add", json!({"image": &png})).unwrap_err();
    assert_eq!(eleventh["code"], "VALIDATION_FAILED");
    // Kept whole, as large as a screen shows it.
    let kept = invoke(&w, "display_picture_get", json!({"id": all[0]})).unwrap();
    let bytes: Vec<u8> = serde_json::from_value(kept).unwrap();
    let back = image::load_from_memory(&bytes).unwrap();
    assert_eq!((back.width(), back.height()), (1920, 960));
    invoke(&w, "display_picture_remove", json!({"id": all[0]})).unwrap();
    let left = invoke(&w, "display_pictures_list", json!({})).unwrap();
    assert_eq!(left.as_array().unwrap()[..], all.as_array().unwrap()[1..]);
}

#[test]
fn a_network_printer_saved_end_to_end_prints_the_next_receipt_and_kicks_the_drawer() {
    // E20-T11 through the shell: Settings → Devices saves a network printer (the profile's
    // 42 columns), the next sale's receipt reaches it over TCP, the cash sale pulses the
    // drawer, and the status bar sees it. A small TCP printer stands in for the hardware.
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = received.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { continue };
            c.set_read_timeout(Some(std::time::Duration::from_millis(300)))
                .ok();
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = c.read(&mut buf) {
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
            }
            if !data.is_empty() {
                sink.lock().unwrap().push(data);
            }
        }
    });

    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let status = invoke(&w, "printer_status", json!({})).unwrap();
    assert_eq!(status["configured"], false);

    // A bad address is refused at its field and nothing is stored.
    let bad = invoke(
        &w,
        "device_save",
        json!({"input": {"deviceId": null, "kind": "receipt_printer", "role": null, "name": "Front",
            "config": {"connection": {"kind": "network", "host": "", "port": 9100}, "profileId": "TM-T88V"},
            "enabled": true, "baseVersion": null}}),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");
    assert_eq!(bad["details"]["field"], "connection.host");

    let config =
        json!({"connection": {"kind": "network", "host": "127.0.0.1", "port": port}, "profileId": "TM-T88V"});
    let saved = invoke(
        &w,
        "device_save",
        json!({"input": {"deviceId": null, "kind": "receipt_printer", "role": null, "name": "Front",
            "config": config, "enabled": true, "baseVersion": null}}),
    )
    .unwrap();
    assert_eq!(saved["version"], 1);
    let status = invoke(&w, "printer_status", json!({})).unwrap();
    assert_eq!(status["configured"], true);
    assert_eq!(status["adapter"], "escpos_net");
    assert_eq!(status["drawer"], true);

    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("Café crème");
    product["product"]["variants"][0]["sku"] = json!("CAFE");
    invoke(&w, "product_create", product).unwrap();
    let cart = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": "0190a5b0-0000-7000-8000-00000000000b", "raw": "CAFE", "source": "manual"}),
    )
    .unwrap()["cart"]
        .clone();
    let done = invoke(
        &w,
        "checkout_complete",
        json!({"cartId": cart["cartId"], "revision": cart["revision"],
               "tenders": [{"kind": "cash", "amount": 100, "reference": null}], "terminal": null}),
    )
    .unwrap();
    assert_eq!(done["drawer"], "opened", "{done}");
    // The preview uses the printer's width.
    let receipt = invoke(
        &w,
        "receipt_get",
        json!({"saleId": done["saleId"], "widthMm": null}),
    )
    .unwrap();
    assert_eq!(receipt["columns"], 42);
    let job = invoke(&w, "receipt_print", json!({"saleId": done["saleId"]})).unwrap();
    assert_eq!(job["status"], "completed", "{job}");
    // Give the in-test printer a moment to record the connection's bytes.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let jobs = received.lock().unwrap().clone();
    // The drawer pulse (ESC p) and the receipt (with "Caf" + an accented byte, not '?').
    assert!(
        jobs.iter().any(|j| j.windows(2).any(|w| w == [0x1b, b'p'])),
        "drawer pulse sent"
    );
    let receipt_job = jobs
        .iter()
        .find(|j| j.windows(4).any(|w| w == b"Caf\x82" || w == b"Caf\xe9"))
        .expect("receipt with é");
    assert!(!receipt_job.windows(4).any(|w| w == b"Caf?"));
    // The router gave the printer another address: the till finds it and goes on there.
    let away =
        json!({"connection": {"kind": "network", "host": "127.0.0.9", "port": port}, "profileId": "TM-T88V"});
    invoke(
        &w,
        "device_save",
        json!({"input": {"deviceId": saved["deviceId"], "kind": "receipt_printer", "role": null, "name": "Front",
            "config": away, "enabled": true, "baseVersion": 1}}),
    )
    .unwrap();
    let job = invoke(&w, "receipt_print", json!({"saleId": done["saleId"]})).unwrap();
    assert_ne!(job["status"], "completed");
    let found = invoke(&w, "printer_look_for", json!({})).unwrap();
    let hosts: Vec<_> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["host"].clone())
        .collect();
    assert_eq!(hosts, ["127.0.0.1"]);
    let status = invoke(
        &w,
        "printer_use_address",
        json!({"host": hosts[0], "approvalTokenId": null}),
    )
    .unwrap();
    assert_eq!(status["target"], format!("127.0.0.1:{port}"));
    let job = invoke(&w, "receipt_print", json!({"saleId": done["saleId"]})).unwrap();
    assert_eq!(job["status"], "completed", "{job}");
    // Removing it goes back to the virtual printer.
    invoke(&w, "device_remove", json!({"deviceId": saved["deviceId"]})).unwrap();
    assert_eq!(
        invoke(&w, "printer_status", json!({})).unwrap()["configured"],
        false
    );
}

#[test]
fn a_printer_that_pushes_its_status_shows_paper_out_without_being_asked() {
    // E20-T11 / ASB through the shell: a saved network printer that answers `GS a` with
    // automatic status back is followed by its status link; when its paper runs out while
    // idle, `printer_status` says so at once, from what was pushed, without a new
    // connection. A small TCP printer stands in for the hardware.
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let paper_out = Arc::new(AtomicBool::new(false));
    let accepted = Arc::new(AtomicUsize::new(0));
    let (flag, count) = (paper_out.clone(), accepted.clone());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { continue };
            count.fetch_add(1, Ordering::SeqCst);
            let flag = flag.clone();
            std::thread::spawn(move || {
                c.set_read_timeout(Some(std::time::Duration::from_millis(20)))
                    .ok();
                let block = |out: bool| if out { [0x18, 0, 0x0C, 0] } else { [0x10, 0, 0, 0] };
                let (mut asb_on, mut sent_out) = (false, false);
                let mut buf = [0u8; 4096];
                loop {
                    match c.read(&mut buf) {
                        Ok(0) => return,
                        Ok(n) => {
                            if buf[..n].windows(3).any(|w| w == [0x1D, 0x61, 0x0F]) {
                                asb_on = true;
                                sent_out = flag.load(Ordering::SeqCst);
                                if c.write_all(&block(sent_out)).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(_) => return,
                    }
                    let out = flag.load(Ordering::SeqCst);
                    if asb_on && out != sent_out {
                        sent_out = out;
                        if c.write_all(&block(out)).is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });

    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let config = json!({"connection": {"kind": "network", "host": "127.0.0.1", "port": port},
                        "profileId": "TM-T88V", "statusQuery": true});
    invoke(
        &w,
        "device_save",
        json!({"input": {"deviceId": null, "kind": "receipt_printer", "role": null, "name": "Front",
            "config": config, "enabled": true, "baseVersion": null}}),
    )
    .unwrap();
    let wait = |what: &str, f: &dyn Fn(&Value) -> bool| {
        let started = std::time::Instant::now();
        loop {
            let status = invoke(&w, "printer_status", json!({})).unwrap();
            if f(&status) {
                return status;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "{what}: {status}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let ready = wait("pushing", &|s| s["push"] == true);
    assert_eq!(ready["state"], "ready", "{ready}");
    let connections = accepted.load(Ordering::SeqCst);

    paper_out.store(true, Ordering::SeqCst);
    let out = wait("paper out", &|s| s["state"] == "offline");
    assert_eq!(out["trouble"], "paper_out");
    assert_eq!(out["push"], true);
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        connections,
        "pushed, not asked: no new connection"
    );
}

/// A customer display's side of a virtual null-modem cable: records every byte it gets.
#[cfg(unix)]
struct PtyDisplay {
    path: String,
    received: Arc<std::sync::Mutex<Vec<u8>>>,
    _slave: serialport::TTYPort,
}

#[cfg(unix)]
impl PtyDisplay {
    fn start() -> Self {
        use std::io::Read;
        let (mut master, slave) = serialport::TTYPort::pair().expect("pty pair");
        let path = serialport::SerialPort::name(&slave).expect("slave name");
        serialport::SerialPort::set_timeout(&mut master, std::time::Duration::from_millis(20)).unwrap();
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = received.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            loop {
                match master.read(&mut buf) {
                    Ok(n) if n > 0 => sink.lock().unwrap().extend_from_slice(&buf[..n]),
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
            }
        });
        Self {
            path,
            received,
            _slave: slave,
        }
    }

    /// Waits until `needle` has arrived after byte `from`; returns where it ends.
    fn wait_for(&self, from: usize, needle: &[u8]) -> usize {
        let started = std::time::Instant::now();
        loop {
            {
                let got = self.received.lock().unwrap();
                if let Some(at) = got[from.min(got.len())..]
                    .windows(needle.len())
                    .position(|w| w == needle)
                {
                    return from + at + needle.len();
                }
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(5),
                    "never received {:?}; got {:?}",
                    String::from_utf8_lossy(needle),
                    String::from_utf8_lossy(&got)
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(unix)]
#[test]
fn a_customer_display_on_a_serial_port_follows_a_sale_end_to_end() {
    // Settings → Devices saves a pole display on a serial port; from then on the display
    // greets with the shop's name, shows each scanned item with the running total, the
    // total due at payment and the change after the sale, all as ESC/POS display bytes on
    // the wire; "Test display" is audited; switching to CD5220 changes the bytes.
    use pos_device_hw::DisplayProtocol;
    use pos_device_hw::display::{frame_bytes, init_bytes};
    use pos_device_ports::{DisplayFrame, DisplayLine};
    let pair = |l: &str, r: &str| DisplayLine::Pair(l.into(), r.into());
    let esc = |f: DisplayFrame| frame_bytes(DisplayProtocol::EscPos, &f);
    let pty = PtyDisplay::start();

    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Kamal Stores", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let status = invoke(&w, "display_status", json!({})).unwrap();
    assert_eq!(status["configured"], false);
    let none = invoke(&w, "display_test", json!({})).unwrap_err();
    assert_eq!(none["code"], "DEVICE_UNAVAILABLE", "{none}");
    // Showing the total with no display does nothing, and fails nothing.
    invoke(&w, "display_show_total", json!({})).unwrap();

    let save = |config: Value, id: Value, version: Value| {
        invoke(
            &w,
            "device_save",
            json!({"input": {"deviceId": id, "kind": "customer_display", "role": null, "name": "Pole",
                "config": config, "enabled": true, "baseVersion": version}}),
        )
    };
    let bad = save(
        json!({"serial": {"port": "", "baud": 9600}, "protocol": "escPos"}),
        Value::Null,
        Value::Null,
    )
    .unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");
    assert_eq!(bad["details"]["field"], "serial.port");

    let saved = save(
        json!({"serial": {"port": pty.path, "baud": 9600}, "protocol": "escPos"}),
        Value::Null,
        Value::Null,
    )
    .unwrap();
    let mut welcome = init_bytes(DisplayProtocol::EscPos);
    welcome.extend(esc(DisplayFrame::new(
        DisplayLine::Centered("WELCOME".into()),
        DisplayLine::Centered("Kamal Stores".into()),
    )));
    let mut at = pty.wait_for(0, &welcome);

    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("Café crème");
    product["product"]["variants"][0]["sku"] = json!("CAFE");
    product["product"]["variants"][0]["price"] = json!(250);
    invoke(&w, "product_create", product).unwrap();
    let scan = |n: u8| {
        invoke(
            &w,
            "scan_submit",
            json!({"scanEventId": format!("0190a5b0-0000-7000-8000-0000000000{n:02x}"), "raw": "CAFE", "source": "manual"}),
        )
        .unwrap()["cart"]
            .clone()
    };
    scan(1);
    at = pty.wait_for(
        at,
        &esc(DisplayFrame::new(
            pair("Cafe creme", "2.50"),
            pair("TOTAL", "2.50"),
        )),
    );
    let cart = scan(2);
    at = pty.wait_for(
        at,
        &esc(DisplayFrame::new(
            pair("Cafe creme", "5.00"),
            pair("TOTAL", "5.00"),
        )),
    );

    invoke(&w, "display_show_total", json!({})).unwrap();
    at = pty.wait_for(
        at,
        &esc(DisplayFrame::new(
            DisplayLine::Text("TOTAL DUE".into()),
            pair("", "5.00"),
        )),
    );
    invoke(
        &w,
        "checkout_complete",
        json!({"cartId": cart["cartId"], "revision": cart["revision"],
               "tenders": [{"kind": "cash", "amount": 2000, "reference": null}], "terminal": null}),
    )
    .unwrap();
    at = pty.wait_for(
        at,
        &esc(DisplayFrame::new(pair("PAID", "20.00"), pair("CHANGE", "15.00"))),
    );

    let tested = invoke(&w, "display_test", json!({})).unwrap();
    assert_eq!(tested, Value::Null, "it worked");
    pty.wait_for(
        at,
        &esc(DisplayFrame::new(
            DisplayLine::Centered("SALE OS DISPLAY TEST".into()),
            DisplayLine::Text("12345678901234567890".into()),
        )),
    );
    let status = invoke(&w, "display_status", json!({})).unwrap();
    assert_eq!(status["configured"], true);
    assert_eq!(status["state"], "ready");
    assert_eq!(
        status["target"],
        format!("{} @ 9600, ESC/POS", pty.path),
        "{status}"
    );
    let audited = invoke(
        &w,
        "audit_list",
        json!({"filter": {"action": "device.test_displayed", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(audited["rows"].as_array().unwrap().len(), 1, "{audited}");

    // The CD5220 command set instead: the new device writes its own init and lines.
    let from = pty.received.lock().unwrap().len();
    save(
        json!({"serial": {"port": pty.path, "baud": 9600}, "protocol": "cd5220"}),
        saved["deviceId"].clone(),
        saved["version"].clone(),
    )
    .unwrap();
    let mut cd = init_bytes(DisplayProtocol::Cd5220);
    cd.extend(frame_bytes(
        DisplayProtocol::Cd5220,
        &DisplayFrame::new(
            DisplayLine::Centered("WELCOME".into()),
            DisplayLine::Centered("Kamal Stores".into()),
        ),
    ));
    pty.wait_for(from, &cd);
}

#[test]
fn a_hid_pos_scanner_is_saved_and_its_scans_go_through_the_scan_pipeline() {
    // Settings → Devices: the USB HID-POS list (none attached on this machine), a refused
    // configuration, a saved one beside the serial scanner, its status for any signed-in
    // user, and a scan as the scanner delivers it (AIM identifier in front) going through
    // scan_submit with its scan-event id: found, and counted once when delivered twice.
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Kamal Stores", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let listed = invoke(&w, "hid_scanners_list", json!({})).unwrap();
    assert!(listed.is_array(), "{listed}");
    assert_eq!(invoke(&w, "scanner_status", json!({})).unwrap(), json!([]));

    let save = |config: Value| {
        invoke(
            &w,
            "device_save",
            json!({"input": {"deviceId": null, "kind": "scanner", "role": "hidpos", "name": "USB scanner",
                "config": config, "enabled": true, "baseVersion": null}}),
        )
    };
    let bad = save(json!({"hidPos": {"vendorId": 0, "productId": 4864}})).unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED", "{bad}");
    assert_eq!(bad["details"]["field"], "hidPos.vendorId");
    let saved = save(
        json!({"hidPos": {"vendorId": 1504, "productId": 4864, "serialNumber": null,
        "path": "/dev/hidraw9", "label": "Zebra DS2208 (05e0:1300)"}}),
    )
    .unwrap();
    let stored = saved["config"].clone();
    assert_eq!(stored["hidPos"]["vendorId"], 1504);
    let audited = invoke(
        &w,
        "audit_list",
        json!({"filter": {"action": "device.saved", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(audited["rows"].as_array().unwrap().len(), 1, "{audited}");

    // Not plugged in here: the till says so, by name, and keeps trying.
    let started = std::time::Instant::now();
    let status = loop {
        let s = invoke(&w, "scanner_status", json!({})).unwrap();
        if s[0]["state"] == "offline" || started.elapsed() > std::time::Duration::from_secs(5) {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(status[0]["connection"], "hidPos", "{status}");
    assert_eq!(status[0]["target"], "Zebra DS2208 (05e0:1300)");
    assert_eq!(status[0]["state"], "offline", "{status}");
    assert_eq!(status[0]["trouble"], "not_there", "{status}");

    // The scan, as the HID-POS scanner hands it to the window.
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["variants"][0]["barcodes"] =
        json!([{"raw": "4006381333931", "symbology": null, "qualifier": "primary", "packQty": null}]);
    invoke(&w, "product_create", product).unwrap();
    let scan = || {
        invoke(
            &w,
            "scan_submit",
            json!({"scanEventId": "0190a5b0-0000-7000-8000-0000000000a1", "raw": "]E04006381333931", "source": "scanner"}),
        )
        .unwrap()
    };
    let first = scan();
    assert_eq!(first["outcome"], "added", "{first}");
    let again = scan();
    assert_eq!(again["outcome"], "duplicate", "{again}");
    assert_eq!(again["cart"]["lines"].as_array().unwrap().len(), 1);
    assert_eq!(again["cart"]["lines"][0]["quantity"], 1000);
}

/// A Toledo-8217 scale on the other end of a virtual null-modem cable: answers every `W`
/// with the frame it currently holds.
#[cfg(unix)]
struct PtyScale {
    path: String,
    reply: Arc<std::sync::Mutex<Vec<u8>>>,
    _slave: serialport::TTYPort,
}

#[cfg(unix)]
impl PtyScale {
    fn start(reply: &[u8]) -> Self {
        use std::io::{Read, Write};
        let (mut master, slave) = serialport::TTYPort::pair().expect("pty pair");
        let path = serialport::SerialPort::name(&slave).expect("slave name");
        serialport::SerialPort::set_timeout(&mut master, std::time::Duration::from_millis(20)).unwrap();
        let reply = Arc::new(std::sync::Mutex::new(reply.to_vec()));
        let frame = reply.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                match master.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        for _ in buf[..n].iter().filter(|&&b| b == b'W') {
                            let f = frame.lock().unwrap().clone();
                            if master.write_all(&f).is_err() {
                                return;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
            }
        });
        Self {
            path,
            reply,
            _slave: slave,
        }
    }

    fn set(&self, frame: &[u8]) {
        *self.reply.lock().unwrap() = frame.to_vec();
    }
}

#[cfg(unix)]
#[test]
fn a_scale_on_a_serial_port_weighs_items_sold_by_weight_end_to_end() {
    // Settings → Devices saves a Toledo-8217 scale on a serial port and tests it (audited);
    // a scanned item sold by kilogram answers `weigh`, the till weighs it under that scan and
    // the line gets the exact weight and price; an unstable weight is refused and adds
    // nothing; the Weigh key re-weighs the line; typing the quantity still works.
    let pty = PtyScale::start(b"\x0201.234\r");
    let (_dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Kamal Stores", "1234")}),
    )
    .unwrap();
    invoke(
        &w,
        "auth_login",
        json!({"userId": created["ownerUserId"], "pin": "1234"}),
    )
    .unwrap();
    let status = invoke(&w, "scale_status", json!({})).unwrap();
    assert_eq!(status["configured"], false);
    let none = invoke(&w, "scale_test", json!({})).unwrap_err();
    assert_eq!(none["code"], "DEVICE_UNAVAILABLE", "{none}");

    let save = |config: Value| {
        invoke(
            &w,
            "device_save",
            json!({"input": {"deviceId": null, "kind": "scale", "role": null, "name": "Counter scale",
                "config": config, "enabled": true, "baseVersion": null}}),
        )
    };
    let bad =
        save(json!({"serial": {"port": pty.path, "baud": 1234}, "protocol": "toledo8217"})).unwrap_err();
    assert_eq!(bad["code"], "VALIDATION_FAILED");
    assert_eq!(bad["details"]["field"], "serial.baud");
    save(json!({"serial": {"port": pty.path, "baud": 9600}, "protocol": "toledo8217", "unit": "kg"}))
        .unwrap();
    let tested = invoke(&w, "scale_test", json!({})).unwrap();
    assert_eq!(
        tested,
        json!({"outcome": "stable", "weightGrams": "1234", "trouble": null})
    );
    let status = invoke(&w, "scale_status", json!({})).unwrap();
    assert_eq!(status["state"], "ready", "{status}");
    assert_eq!(status["target"], format!("{} @ 9600, Toledo 8217 (kg)", pty.path));
    let audited = invoke(
        &w,
        "audit_list",
        json!({"filter": {"action": "device.test_weighed", "userId": null, "from": null, "to": null}, "before": null, "limit": 10}),
    )
    .unwrap();
    assert_eq!(audited["rows"].as_array().unwrap().len(), 1, "{audited}");

    // Bananas at 450.00 a kilogram.
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let mut product = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
    product["product"]["taxCategoryId"] = tax;
    product["product"]["name"] = json!("Bananas");
    product["product"]["unit"] = json!("kg");
    product["product"]["variants"][0]["sku"] = json!("BANANA");
    product["product"]["variants"][0]["price"] = json!(45000);
    product["product"]["variants"][0]["trackStock"] = json!(false);
    invoke(&w, "product_create", product).unwrap();

    let scan_id = "0190a5b0-0000-7000-8000-0000000000b1";
    let scanned = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": scan_id, "raw": "BANANA", "source": "scanner"}),
    )
    .unwrap();
    assert_eq!(scanned["outcome"], "weigh", "{scanned}");
    assert_eq!(scanned["name"], "Bananas");
    assert_eq!(scanned["unit"], "kg");
    let variant = scanned["variantId"].clone();
    let weighed = invoke(
        &w,
        "cart_add_weighed",
        json!({"variantId": variant, "via": "scanner", "scanEventId": scan_id, "typedQty": null}),
    )
    .unwrap();
    assert_eq!(weighed["outcome"], "weighed", "{weighed}");
    assert_eq!(weighed["weightGrams"], "1234");
    let line = &weighed["cart"]["lines"][0];
    // 1.234 kg × 450.00 = 555.30 exactly.
    assert_eq!(line["quantity"], 1234);
    assert_eq!(weighed["cart"]["total"], 55530, "{weighed}");
    let line_id = weighed["lineId"].clone();

    // Still moving: refused after the settle time, nothing added.
    pty.set(b"\x02?A\r");
    let refused = invoke(
        &w,
        "cart_add_weighed",
        json!({"variantId": variant, "via": "search", "scanEventId": null, "typedQty": null}),
    )
    .unwrap();
    assert_eq!(refused["outcome"], "refused");
    assert_eq!(refused["reason"], "unstable");
    assert_eq!(refused["cart"], Value::Null);
    // Typed instead: a line of its own (0.25 kg × 450.00 = 112.50), the weighed one unchanged.
    let typed = invoke(
        &w,
        "cart_add_weighed",
        json!({"variantId": variant, "via": "search", "scanEventId": null, "typedQty": 250}),
    )
    .unwrap();
    assert_eq!(typed["outcome"], "weighed", "{typed}");
    assert_eq!(typed["weightGrams"], "250");
    assert_eq!(typed["cart"]["lines"].as_array().unwrap().len(), 2);
    assert_eq!(typed["cart"]["lines"][0]["quantity"], 1234);
    assert_eq!(typed["cart"]["lines"][1]["quantity"], 250);
    invoke(&w, "cart_remove_line", json!({"lineId": typed["lineId"]})).unwrap();
    // Over capacity and nothing on the pan: refused at once.
    pty.set(b"\x02?`\r");
    assert_eq!(
        invoke(&w, "cart_weigh_line", json!({"lineId": line_id})).unwrap()["reason"],
        "overload"
    );
    pty.set(b"\x02?B\r");
    assert_eq!(
        invoke(&w, "cart_weigh_line", json!({"lineId": line_id})).unwrap()["reason"],
        "zero"
    );
    // The Weigh key: the line takes the new weight. 0.333 kg × 450.00 = 149.85.
    pty.set(b"\x0200.333\r");
    let reweighed = invoke(&w, "cart_weigh_line", json!({"lineId": line_id})).unwrap();
    assert_eq!(reweighed["outcome"], "weighed", "{reweighed}");
    assert_eq!(reweighed["cart"]["lines"].as_array().unwrap().len(), 1);
    assert_eq!(reweighed["cart"]["lines"][0]["quantity"], 333);
    assert_eq!(reweighed["cart"]["total"], 14985);
    // Typed instead (the fallback).
    let typed = invoke(&w, "cart_set_quantity", json!({"lineId": line_id, "qty": 500})).unwrap();
    assert_eq!(typed["total"], 22500);
    // The scanner's scan id counted once: a repeat delivery is a duplicate.
    let again = invoke(
        &w,
        "scan_submit",
        json!({"scanEventId": scan_id, "raw": "BANANA", "source": "scanner"}),
    )
    .unwrap();
    assert_eq!(again["outcome"], "duplicate");
}

/// CAT-010: photos named after products find them, a stored photo is small, and a backup carries
/// it: photos live in the database, and nothing else is copied.
#[test]
fn photos_find_their_products_and_come_back_with_a_backup() {
    let (dir, w) = start();
    let created = invoke(
        &w,
        "setup_create_workspace",
        json!({"input": workspace_input("Shop", "1234")}),
    )
    .unwrap();
    let owner = created["ownerUserId"].as_str().unwrap().to_owned();
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    let tax = invoke(&w, "tax_list", json!({})).unwrap()[0]["taxCategoryId"].clone();
    let make = |name: &str, sku: &str, barcode: &str| {
        let mut p = cases().into_iter().find(|c| c.0 == "product_create").unwrap().2;
        p["product"]["taxCategoryId"] = tax.clone();
        p["product"]["name"] = json!(name);
        p["product"]["variants"][0]["sku"] = json!(sku);
        p["product"]["variants"][0]["barcodes"] =
            json!([{"raw": barcode, "symbology": null, "qualifier": "primary", "packQty": null}]);
        invoke(&w, "product_create", p).unwrap()["productId"].clone()
    };
    let tea = make("Ceylon Tea 200 g", "TEA-200", "4006381333931");
    let milk = make("Fresh milk 1 l", "MILK-1", "9780201379624");
    let found = invoke(
        &w,
        "product_photos_match",
        json!({"files": [
            "4006381333931.jpg", "tea-200.PNG", "C:\\photos\\ceylon tea 200g (2).jpeg", "fresh_milk_1l.webp",
            "IMG_4821.jpg", "fresh.jpg", ".jpg"
        ]}),
    )
    .unwrap();
    let ids: Vec<Value> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["productId"].clone())
        .collect();
    assert_eq!(
        ids,
        [
            tea.clone(),
            tea.clone(),
            tea.clone(),
            milk,
            Value::Null,
            Value::Null,
            Value::Null
        ]
    );

    let mut shot = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(1600, 1200, |x, y| image::Rgb([(x / 7) as u8, (y / 5) as u8, 90]))
        .write_to(&mut shot, image::ImageFormat::Jpeg)
        .unwrap();
    invoke(
        &w,
        "product_photo_set",
        json!({"productId": tea, "image": shot.into_inner()}),
    )
    .unwrap();
    let stored = invoke(&w, "product_photo_get", json!({"productId": tea})).unwrap();
    let len = stored.as_array().unwrap().len();
    assert!((500..40_000).contains(&len), "{len} bytes");

    let backup = invoke(&w, "backup_now", json!({})).unwrap()["id"].clone();
    invoke(&w, "product_photo_clear", json!({"productId": tea})).unwrap();
    assert_eq!(
        invoke(&w, "product_photo_get", json!({"productId": tea})).unwrap(),
        Value::Null
    );
    invoke(
        &w,
        "backup_restore",
        json!({"backupId": backup, "confirmLoss": true}),
    )
    .unwrap();

    // The app starts again on what came back.
    let hasher: Arc<dyn PinHasher> = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    let w: Till = Arc::new(runtime().block_on(AppServices::start_with_hasher(dir.path(), None, hasher)));
    invoke(&w, "auth_login", json!({"userId": owner, "pin": "1234"})).unwrap();
    assert_eq!(
        invoke(&w, "product_photo_get", json!({"productId": tea})).unwrap(),
        stored
    );
}
