//! Every operation by name with JSON arguments: what the permission matrix and scripted tests
//! drive, so a check covers exactly the functions a user interface calls. Apps call
//! [`crate::api`] directly.

use crate::api::*;
use crate::drives::Company;
use crate::dto::*;
use crate::{ApiError, AppServices};
use pos_domain::{
    ApprovalId, CartId, CartLineId, CategoryId, DeviceId, ErrorCode, ImportJobId, PaymentAttemptId,
    ProductId, ScanEventId, TaxCategoryId, TaxRateId, UserId, VariantId,
};
use serde::Deserialize;
use serde_json::Value;

macro_rules! commands {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {
        /// The name of every operation in [`crate::api`].
        pub const COMMANDS: &[&str] = &[$(stringify!($name)),*];

        /// Runs `name` with `args` (camelCase keys), as if a user interface had called it.
        pub async fn dispatch(services: &AppServices, name: &str, args: Value) -> Result<Value, ApiError> {
            let args = if args.is_null() { Value::Object(Default::default()) } else { args };
            match name {
                $(stringify!($name) => {
                    #[derive(Deserialize, serde::Serialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Args { $($arg: $ty),* }
                    #[allow(unused_variables)]
                    let a: Args = serde_json::from_value(args).map_err(bad_arguments)?;
                    let out = $name(services $(, a.$arg)*).await?;
                    serde_json::to_value(out).map_err(ApiError::internal)
                })*
                _ => Err(ApiError::internal(format!("no operation named {name}"))),
            }
        }
    };
}

fn bad_arguments(e: serde_json::Error) -> ApiError {
    ApiError::coded(ErrorCode::ValidationFailed, format!("bad arguments: {e}"))
}

commands! {
    app_bootstrap_state();
    setup_create_workspace(input: CreateWorkspaceInput);
    shop_setup_save(costs: bool);
    shop_setup_open();
    shop_setup_forget();
    auth_list_users();
    auth_login(user_id: UserId, pin: String);
    auth_login_card(card: String);
    auth_logout();
    auth_change_pin(current_pin: String, new_pin: String);
    staff_list();
    staff_create(input: NewStaffInput);
    staff_update(input: StaffUpdateInput);
    staff_deactivate(user_id: UserId, base_version: u32);
    staff_reactivate(user_id: UserId, base_version: u32);
    staff_reset_pin(user_id: UserId, base_version: u32, pin: String);
    staff_set_card(user_id: UserId, base_version: u32, card: Option<String>);
    auth_approve_with_card(card: String, scope: pos_domain::ApprovalScope);
    auth_request_approval(approver_user_id: UserId, pin: String, scope: pos_domain::ApprovalScope);
    register_go_live(pin_code: String);
    settings_get();
    settings_update(key: String, value: Value, base_version: u32);
    app_preferences();
    auth_lock();
    backup_status();
    backup_now();
    backup_add_folder();
    backup_drive_sign_in(company: Company, place_id: Option<String>);
    backup_drive_signed_in();
    backup_add_drive(drive_id: String);
    backup_remove_place(place_id: String);
    backup_copy_now(place_id: String);
    backup_check_place(place_id: String);
    backup_remind_after(days: u32);
    backup_save_copy(backup_id: Option<String>);
    backup_verify(backup_id: String);
    backup_restore(backup_id: String, confirm_loss: bool, recovery_key: Option<String>);
    backup_look_in_cloud();
    backup_send_to_cloud();
    recover_ways();
    recover_look_here();
    recover_choose_folder();
    recover_choose_file();
    recover_drive_sign_in(company: Company);
    recover_drive_signed_in();
    recover_check(backup_id: String, recovery_key: Option<String>);
    recover_here(backup_id: String, recovery_key: Option<String>, shop_code: Option<String>);
    repair_offer();
    repair_check(backup_id: String, recovery_key: Option<String>);
    repair(backup_id: String, recovery_key: Option<String>, pin: String);
    cloud_restore_offered();
    cloud_restore_sign_in(email: String, password: String);
    cloud_restore(business_id: String, backup_id: String, recovery_key: String);
    data_export_full(password: Option<String>);
    security_recovery_key();
    security_key_sheet_print(words: KeySheetWordsDto);
    security_recovery_key_change(pin: String);
    security_recovery_key_confirmed(parts: Vec<KeyPartDto>);
    db_unlock(recovery_key: String);
    cash_session_current();
    cash_session_open(float: pos_domain::Money);
    cash_move(kind: pos_domain::cash::MovementKind, amount: pos_domain::Money, reason: Option<String>, approval_token_id: Option<pos_domain::ApprovalId>);
    cash_session_close(counted: pos_domain::Money, read: Vec<ReadTotalDto>, note: Option<String>);
    cash_session_z_get(session_id: Option<pos_domain::CashSessionId>, width_mm: Option<u32>);
    cash_session_z_print(session_id: Option<pos_domain::CashSessionId>);
    cash_session_z_export_pdf(session_id: Option<pos_domain::CashSessionId>, paper: PdfPaperDto);
    app_info();
    categories_list();
    category_save(category_id: Option<CategoryId>, name: String, parent_id: Option<CategoryId>, icon: Option<pos_domain::catalog::Glyph>, colour: Option<pos_domain::catalog::Tint>, base_version: Option<u32>);
    deals_list();
    deal_save(deal_id: Option<pos_domain::DealId>, deal: DealInputDto, base_version: Option<u32>);
    category_archive(category_id: CategoryId, base_version: u32);
    tax_config_get();
    tax_rate_save(tax_rate_id: Option<TaxRateId>, name: String, rate_ppm: u32, from: Option<String>, to: Option<String>, base_version: Option<u32>);
    tax_rate_archive(tax_rate_id: TaxRateId, base_version: u32);
    tax_category_save(tax_category_id: Option<TaxCategoryId>, name: String, rate_ids: Vec<TaxRateId>, is_default: bool, base_version: Option<u32>);
    business_profile_get();
    business_profile_update(input: BusinessProfileInputDto, business_version: u32, register_version: u32);
    business_logo_choose(business_version: u32);
    business_logo_clear(business_version: u32);
    business_logo_get();
    business_logo_colour();
    display_pictures_list();
    display_picture_get(id: uuid::Uuid);
    display_picture_add(image: Vec<u8>);
    display_picture_remove(id: uuid::Uuid);
    devices_list();
    device_save(input: DeviceInputDto);
    device_remove(device_id: DeviceId);
    printer_status();
    printer_test();
    printer_look_for();
    printer_use_address(host: String, approval_token_id: Option<pos_domain::ApprovalId>);
    printer_profiles();
    devices_discover(network: bool);
    printer_identify(host: String);
    hid_scanners_list();
    scanner_status();
    drawer_open(reason: String, approval_token_id: Option<pos_domain::ApprovalId>);
    display_status();
    display_test();
    scale_status();
    scale_test();
    display_show_total();
    diagnostics_export();
    payment_start(cart_id: CartId, amount: pos_domain::Money);
    payment_poll(attempt_id: PaymentAttemptId);
    payment_cancel(attempt_id: PaymentAttemptId);
    payment_resolve(attempt_id: PaymentAttemptId, resolution: ResolutionDto, reason: String, approval_token_id: Option<ApprovalId>);
    payment_reverse(attempt_id: PaymentAttemptId, reason: String, approval_token_id: Option<ApprovalId>);
    payment_attempts(cart_id: CartId);
    reports_sales_summary(range: DateRangeDto);
    reports_tender_mix(range: DateRangeDto);
    reports_top_products(range: DateRangeDto, by: TopByDto, limit: u32);
    reports_stock(low_only: bool);
    reports_vat(range: DateRangeDto);
    reports_to_order(what: OrderForDto);
    to_order_print(what: OrderForDto);
    to_order_save(what: OrderForDto, file: ListFileDto);
    export_csv(dataset: ExportDatasetDto, range: Option<DateRangeDto>);
    audit_list(filter: AuditFilterDto, before: Option<String>, limit: Option<u32>);
    reports_cloud_sales(range: DateRangeDto, group_by: CloudGroupByDto);
    tax_list();
    catalog_new_product_defaults();
    product_list(filter: ProductFilterDto, offset: u32, limit: u32);
    product_get(product_id: ProductId);
    product_create(product: ProductInputDto);
    product_create_from_scan(product: ProductInputDto, barcode: String, approval_token_id: Option<ApprovalId>);
    product_add_scanned_barcode(product_id: ProductId, variant_id: VariantId, barcode: String, pack_qty: Option<pos_domain::Quantity>, approval_token_id: Option<ApprovalId>);
    quick_items_arrange(order: Vec<ProductId>);
    label_items(variants: Vec<VariantId>);
    label_items_without_barcode();
    labels_save(order: LabelOrderDto, paper: LabelPaper, used: u32);
    labels_print(order: LabelOrderDto);
    product_update(product_id: ProductId, base_version: u32, product: ProductInputDto);
    product_archive(product_id: ProductId, base_version: u32);
    catalog_lookup_code(code: String);
    catalog_shelf(shelf: ShelfDto, offset: u32, limit: u32);
    product_photo_get(product_id: ProductId);
    product_photo_set(product_id: ProductId, image: Vec<u8>);
    product_photo_clear(product_id: ProductId);
    product_photos_match(files: Vec<String>);
    catalog_search(query: String, limit: u32);
    scan_submit(scan_event_id: ScanEventId, raw: String, source: ScanSourceDto);
    cart_add_weighed(variant_id: VariantId, via: WeighViaDto, scan_event_id: Option<ScanEventId>, typed_qty: Option<pos_domain::Quantity>);
    cart_weigh_line(line_id: CartLineId);
    cart_current();
    cart_add_variant(variant_id: VariantId, qty: Option<pos_domain::Quantity>, via: AddViaDto);
    cart_set_quantity(line_id: CartLineId, qty: pos_domain::Quantity);
    cart_remove_line(line_id: CartLineId);
    cart_set_line_discount(line_id: CartLineId, discount: Option<DiscountDto>, approval_token_id: Option<ApprovalId>);
    cart_set_order_discount(discount: Option<DiscountDto>, approval_token_id: Option<ApprovalId>);
    cart_set_wholesale(on: bool, approval_token_id: Option<ApprovalId>);
    cart_set_service_charge(on: bool);
    cart_override_price(line_id: CartLineId, unit_price: pos_domain::Money, reason: String, approval_token_id: Option<ApprovalId>);
    cart_clear(revision: u32);
    cart_void(revision: u32, reason: String, approval_token_id: Option<ApprovalId>);
    cart_recovery();
    cart_recovery_resume();
    cart_recovery_discard(revision: u32);
    cart_park(revision: u32, label: Option<String>);
    cart_parked_list();
    cart_label_parked(cart_id: pos_domain::CartId, label: String);
    cart_resume(cart_id: pos_domain::CartId);
    cart_discard_parked(cart_id: pos_domain::CartId, reason: String, approval_token_id: Option<ApprovalId>);
    order_set_table(table: String);
    order_open_table(table: String);
    order_set_takeaway(on: bool);
    order_set_note(line_id: CartLineId, note: String);
    order_add_extra(line_id: CartLineId, variant_id: VariantId);
    order_send(revision: u32, again: bool);
    order_split(revision: u32, picks: Vec<PickDto>);
    order_bill_print(cart_id: CartId, revision: u32);
    kitchen_print(fresh: bool);
    kitchen_waiting();
    kitchen_ticket_settle(ticket_id: pos_domain::KitchenTicketId, done: bool);
    kitchen_printer_test(device_id: DeviceId);
    cart_record_payments(cart_id: pos_domain::CartId, revision: u32, payments: Vec<TenderInputDto>);
    checkout_complete(cart_id: pos_domain::CartId, revision: u32, tenders: Vec<TenderInputDto>, terminal: Option<Vec<TerminalTenderDto>>);
    receipt_get(sale_id: Option<pos_domain::SaleId>, width_mm: Option<u32>);
    receipt_print(sale_id: Option<pos_domain::SaleId>);
    print_job_retry(job_id: pos_domain::PrintJobId);
    print_job_resolve(job_id: pos_domain::PrintJobId, printed: bool);
    receipts_waiting();
    receipts_print_waiting(fresh_only: bool);
    print_job_let_go(job_id: pos_domain::PrintJobId);
    return_find(receipt_number: String);
    return_preview(sale_id: pos_domain::SaleId, lines: Vec<ReturnLineInputDto>);
    return_create(sale_id: pos_domain::SaleId, lines: Vec<ReturnLineInputDto>, reason: pos_domain::returns::ReturnReason, note: Option<String>, refunds: Vec<TenderInputDto>, beyond_drawer: bool, approval_token_id: Option<ApprovalId>);
    exchange_complete(sale_id: pos_domain::SaleId, lines: Vec<ReturnLineInputDto>, reason: pos_domain::returns::ReturnReason, note: Option<String>, refunds: Vec<TenderInputDto>, beyond_drawer: bool, approval_token_id: Option<ApprovalId>, cart_id: pos_domain::CartId, revision: u32, tenders: Vec<TenderInputDto>);
    tax_invoice_issue(sale_id: pos_domain::SaleId, purchaser_tin: String, purchaser_name: String, purchaser_address: Vec<String>);
    tax_invoice_get(sale_id: pos_domain::SaleId, width_mm: Option<u32>);
    tax_invoice_print(sale_id: pos_domain::SaleId);
    tax_invoice_export_pdf(sale_id: pos_domain::SaleId, paper: PdfPaperDto);
    return_receipt_get(return_id: pos_domain::ReturnId, width_mm: Option<u32>);
    return_receipt_print(return_id: pos_domain::ReturnId);
    receipt_export_pdf(sale_id: Option<pos_domain::SaleId>, return_id: Option<pos_domain::ReturnId>, paper: PdfPaperDto);
    sales_list(filter: SalesFilterDto, after: Option<String>, limit: Option<u32>);
    sales_get(sale_id: pos_domain::SaleId);
    sale_correct_payment(sale_id: pos_domain::SaleId, tender_id: pos_domain::TenderId, kind: pos_domain::settlement::TenderKind, reference: Option<String>, approval_token_id: Option<pos_domain::ApprovalId>);
    inventory_post_document(draft: DocumentDraftDto);
    stock_verify();
    stock_rebuild();
    stock_overview(low_only: bool);
    stock_document_get(document_id: pos_domain::InventoryDocumentId);
    stock_suppliers();
    stock_history(variant_id: VariantId, limit: u32);
    sync_retry_now();
    shop_status();
    shop_make_main();
    shop_invite();
    shop_take_back();
    shop_send_away(device_id: String);
    shop_leave();
    shop_join(code: String);
    sync_status();
    sync_link_start(email: String, password: String);
    sync_link_complete(mode: LinkMode, business_id: Option<String>, replace_existing: bool);
    sync_repair_queue();
    sync_repair_action(action: RepairAction, event_id: Option<String>);
    sale_sync_state(sale_id: pos_domain::SaleId);
    sync_conflicts_list();
    sync_conflict_resolve(conflict_id: String, choices: Vec<FieldChoiceDto>, identifiers: Option<String>);
    import_products_open();
    import_products_validate(job_id: ImportJobId, mapping: Vec<MappingEntryDto>, on_duplicate: OnDuplicateDto);
    import_products_commit(job_id: ImportJobId);
    import_products_progress(job_id: ImportJobId);
    import_products_error_report(job_id: ImportJobId);
    import_products_cancel(job_id: ImportJobId);
}
