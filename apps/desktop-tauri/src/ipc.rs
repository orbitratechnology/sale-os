//! IPC command adapters: `pos_runtime::api` behind Tauri. Nothing else happens here.

use crate::IpcError;
use pos_domain::{
    ApprovalId, CartId, CartLineId, CategoryId, DeviceId, ImportJobId, PaymentAttemptId, ProductId,
    ScanEventId, TaxCategoryId, TaxRateId, UserId, VariantId,
};
use pos_runtime::AppServices;
use pos_runtime::api::{self, *};
use pos_runtime::dto::*;
use tauri::State;

/// What the shell needs before anything else: set up yet? who is signed in? No session
/// required.
#[tauri::command]
#[specta::specta]
pub async fn app_bootstrap_state(services: State<'_, AppServices>) -> Result<BootstrapState, IpcError> {
    api::app_bootstrap_state(&services).await
}

/// First run (E04-T01). Refused once setup has completed. Does not sign anyone in: the UI
/// signs the owner in with `auth_login`, so every session is a real, audited sign-in.
#[tauri::command]
#[specta::specta]
pub async fn setup_create_workspace(
    services: State<'_, AppServices>,
    input: CreateWorkspaceInput,
) -> Result<CreatedWorkspaceDto, IpcError> {
    api::setup_create_workspace(&services, input).await
}

/// Active staff for the PIN pad. No session required.
#[tauri::command]
#[specta::specta]
pub async fn auth_list_users(services: State<'_, AppServices>) -> Result<Vec<SignInUser>, IpcError> {
    api::auth_list_users(&services).await
}

/// PIN sign-in with lockout (E05-T02). On success it replaces any current session; a failed
/// attempt leaves the current session untouched.
#[tauri::command]
#[specta::specta]
pub async fn auth_login(
    services: State<'_, AppServices>,
    user_id: UserId,
    pin: String,
) -> Result<SessionDto, IpcError> {
    api::auth_login(&services, user_id, pin).await
}

#[tauri::command]
#[specta::specta]
pub async fn auth_logout(services: State<'_, AppServices>) -> Result<(), IpcError> {
    api::auth_logout(&services).await
}

/// Changes the signed-in user's own PIN (required after an owner reset).
#[tauri::command]
#[specta::specta]
pub async fn auth_change_pin(
    services: State<'_, AppServices>,
    current_pin: String,
    new_pin: String,
) -> Result<SessionDto, IpcError> {
    api::auth_change_pin(&services, current_pin, new_pin).await
}

#[tauri::command]
#[specta::specta]
pub async fn staff_list(services: State<'_, AppServices>) -> Result<Vec<StaffDto>, IpcError> {
    api::staff_list(&services).await
}

#[tauri::command]
#[specta::specta]
pub async fn staff_create(
    services: State<'_, AppServices>,
    input: NewStaffInput,
) -> Result<StaffDto, IpcError> {
    api::staff_create(&services, input).await
}

#[tauri::command]
#[specta::specta]
pub async fn staff_update(
    services: State<'_, AppServices>,
    input: StaffUpdateInput,
) -> Result<StaffDto, IpcError> {
    api::staff_update(&services, input).await
}

#[tauri::command]
#[specta::specta]
pub async fn staff_deactivate(
    services: State<'_, AppServices>,
    user_id: UserId,
    base_version: u32,
) -> Result<StaffDto, IpcError> {
    api::staff_deactivate(&services, user_id, base_version).await
}

/// Lets a deactivated staff member sign in again (owner, like deactivating).
#[tauri::command]
#[specta::specta]
pub async fn staff_reactivate(
    services: State<'_, AppServices>,
    user_id: UserId,
    base_version: u32,
) -> Result<StaffDto, IpcError> {
    api::staff_reactivate(&services, user_id, base_version).await
}

/// Sets a temporary PIN; the user must change it at next sign-in.
#[tauri::command]
#[specta::specta]
pub async fn staff_reset_pin(
    services: State<'_, AppServices>,
    user_id: UserId,
    base_version: u32,
    pin: String,
) -> Result<StaffDto, IpcError> {
    api::staff_reset_pin(&services, user_id, base_version, pin).await
}

/// A manager approves `scope` with their PIN (E05-T04). Needs a signed-in requester; the
/// approver must hold the permission and must be someone else.
#[tauri::command]
#[specta::specta]
pub async fn auth_request_approval(
    services: State<'_, AppServices>,
    approver_user_id: UserId,
    pin: String,
    scope: pos_domain::ApprovalScope,
) -> Result<ApprovalTokenDto, IpcError> {
    api::auth_request_approval(&services, approver_user_id, pin, scope).await
}

/// The owner switches this till from sandbox (practice) to live, confirming with their PIN
/// (PRD §7.1 step 9). One way; refused while a cart has items or a drawer session is open.
#[tauri::command]
#[specta::specta]
pub async fn register_go_live(services: State<'_, AppServices>, pin_code: String) -> Result<(), IpcError> {
    api::register_go_live(&services, pin_code).await
}

/// E04-T03 (owner): every setting with its type, current value and version.
#[tauri::command]
#[specta::specta]
pub async fn settings_get(services: State<'_, AppServices>) -> Result<Vec<SettingDto>, IpcError> {
    api::settings_get(&services).await
}

/// E04-T03 (owner): changes one setting. `valueJson` must match the setting's type;
/// `baseVersion` is the version shown (a newer change gives `CONFLICT_VERSION`).
#[tauri::command]
#[specta::specta]
pub async fn settings_update(
    services: State<'_, AppServices>,
    key: String,
    value_json: String,
    base_version: u32,
) -> Result<SettingDto, IpcError> {
    api::settings_update(&services, key, value_json, base_version).await
}

/// The till's own preferences (scanner, idle lock), for anyone signed in.
#[tauri::command]
#[specta::specta]
pub async fn app_preferences(services: State<'_, AppServices>) -> Result<PreferencesDto, IpcError> {
    api::app_preferences(&services).await
}

/// Locks the till after inactivity (`security.lock_timeout_secs`): ends the session like a
/// sign-out, audited as `auth.session_locked`. The cart is kept.
#[tauri::command]
#[specta::specta]
pub async fn auth_lock(services: State<'_, AppServices>) -> Result<(), IpcError> {
    api::auth_lock(&services).await
}

/// The backups on this computer and in the second folder, newest first.
#[tauri::command]
#[specta::specta]
pub async fn backup_status(services: State<'_, AppServices>) -> Result<BackupStatusDto, IpcError> {
    api::backup_status(&services).await
}

/// Makes a backup now (and its second copy), audited as `backup.created`.
#[tauri::command]
#[specta::specta]
pub async fn backup_now(services: State<'_, AppServices>) -> Result<BackupDto, IpcError> {
    api::backup_now(&services).await
}

/// Asks for the second folder in the system dialog; cancelling changes nothing.
#[tauri::command]
#[specta::specta]
pub async fn backup_choose_folder(services: State<'_, AppServices>) -> Result<BackupStatusDto, IpcError> {
    api::backup_choose_folder(&services).await
}

/// Stops copying backups to a second folder.
#[tauri::command]
#[specta::specta]
pub async fn backup_clear_folder(services: State<'_, AppServices>) -> Result<BackupStatusDto, IpcError> {
    api::backup_clear_folder(&services).await
}

/// A full `integrity_check` of one backup.
#[tauri::command]
#[specta::specta]
pub async fn backup_verify(
    services: State<'_, AppServices>,
    backup_id: String,
) -> Result<BackupCheckDto, IpcError> {
    api::backup_verify(&services, backup_id).await
}

/// Restores a backup, then restarts the app. The database it replaces is kept as a
/// `pre_restore` backup. On a register that is not linked, sales made after the backup are
/// lost: `confirm_loss` must say the owner saw that. A linked register gets them back from the
/// cloud after the restart, so the cloud must be reachable now and the backup must be from this
/// same link.
#[tauri::command]
#[specta::specta]
pub async fn backup_restore(
    services: State<'_, AppServices>,
    backup_id: String,
    confirm_loss: bool,
) -> Result<(), IpcError> {
    api::backup_restore(&services, backup_id, confirm_loss).await
}

/// E19-T04: every table of this till's database as CSV in one ZIP, with a manifest, saved where
/// the owner chooses in the system dialog (null: cancelled; nothing written or audited). PIN
/// hashes are left out. Audited `data.exported` with the file's name.
#[tauri::command]
#[specta::specta]
pub async fn data_export_full(services: State<'_, AppServices>) -> Result<Option<DataExportDto>, IpcError> {
    api::data_export_full(&services).await
}

/// ADR-023: the database recovery key, for the owner to write down (audited
/// `security.recovery_key_viewed`; the key itself is never recorded). Without it, a backup
/// cannot be read on another computer.
#[tauri::command]
#[specta::specta]
pub async fn security_recovery_key(services: State<'_, AppServices>) -> Result<String, IpcError> {
    api::security_recovery_key(&services).await
}

/// The owner wrote the recovery key down: the Backups page stops asking.
#[tauri::command]
#[specta::specta]
pub async fn security_recovery_key_confirmed(
    services: State<'_, AppServices>,
) -> Result<BackupStatusDto, IpcError> {
    api::security_recovery_key_confirmed(&services).await
}

/// ADR-023: when the database is encrypted and this computer has no key for it (a new Windows
/// account, a reinstalled PC, a backup copied from another till), the owner types the recovery
/// key. It is checked against the database, kept in the keychain, and the app restarts. Needs
/// no session (nobody can sign in to a locked database); refused when the database is open.
#[tauri::command]
#[specta::specta]
pub async fn db_unlock(services: State<'_, AppServices>, recovery_key: String) -> Result<(), IpcError> {
    api::db_unlock(&services, recovery_key).await
}

/// The register's drawer: the open session (if any) and whether sales need one.
#[tauri::command]
#[specta::specta]
pub async fn cash_session_current(services: State<'_, AppServices>) -> Result<CashStateDto, IpcError> {
    api::cash_session_current(&services).await
}

/// Opens the drawer with a float (minor units).
#[tauri::command]
#[specta::specta]
pub async fn cash_session_open(
    services: State<'_, AppServices>,
    float_minor: String,
) -> Result<CashStateDto, IpcError> {
    api::cash_session_open(&services, float_minor).await
}

/// Closes the drawer with the counted cash. Final. A cashier's count is blind: the reply
/// has no expected cash or variance.
#[tauri::command]
#[specta::specta]
pub async fn cash_session_close(
    services: State<'_, AppServices>,
    counted_minor: String,
    note: Option<String>,
) -> Result<ClosedCashDto, IpcError> {
    api::cash_session_close(&services, counted_minor, note).await
}

/// A closed session's Z summary as stored (`sessionId: null`: the last one on this till).
#[tauri::command]
#[specta::specta]
pub async fn cash_session_z_get(
    services: State<'_, AppServices>,
    session_id: Option<pos_domain::CashSessionId>,
    width_mm: Option<u32>,
) -> Result<ReceiptDto, IpcError> {
    api::cash_session_z_get(&services, session_id, width_mm).await
}

/// Prints a closed session's Z summary (later copies are reprints).
#[tauri::command]
#[specta::specta]
pub async fn cash_session_z_print(
    services: State<'_, AppServices>,
    session_id: Option<pos_domain::CashSessionId>,
) -> Result<PrintJobDto, IpcError> {
    api::cash_session_z_print(&services, session_id).await
}

/// Saves a closed session's Z summary as a PDF (`sessionId: null`: the last one on this
/// till), on the till's receipt paper or A4. As with receipts (E13-T04), Rust renders it,
/// asks where to save it with the system dialog and writes the file; the WebView never
/// names a path. `null` when the user cancels. Audited as `receipt.exported_pdf`.
#[tauri::command]
#[specta::specta]
pub async fn cash_session_z_export_pdf(
    services: State<'_, AppServices>,
    session_id: Option<pos_domain::CashSessionId>,
    paper: PdfPaperDto,
) -> Result<Option<SavedFileDto>, IpcError> {
    api::cash_session_z_export_pdf(&services, session_id, paper).await
}

/// Version, build flavour and local database status. No session required.
#[tauri::command]
#[specta::specta]
pub async fn app_info(services: State<'_, AppServices>) -> Result<AppInfo, IpcError> {
    api::app_info(&services).await
}

/// Every category, archived ones included (flagged).
#[tauri::command]
#[specta::specta]
pub async fn categories_list(services: State<'_, AppServices>) -> Result<Vec<CategoryDto>, IpcError> {
    api::categories_list(&services).await
}

/// Creates (`categoryId: null`) or renames / moves a category; at most 3 levels, no cycles.
#[tauri::command]
#[specta::specta]
pub async fn category_save(
    services: State<'_, AppServices>,
    category_id: Option<CategoryId>,
    name: String,
    parent_id: Option<CategoryId>,
    base_version: Option<u32>,
) -> Result<CategoryDto, IpcError> {
    api::category_save(&services, category_id, name, parent_id, base_version).await
}

/// Archives a category without active subcategories.
#[tauri::command]
#[specta::specta]
pub async fn category_archive(
    services: State<'_, AppServices>,
    category_id: CategoryId,
    base_version: u32,
) -> Result<(), IpcError> {
    api::category_archive(&services, category_id, base_version).await
}

/// (owner) Every tax rate with its dates, and every tax category with its rates.
#[tauri::command]
#[specta::specta]
pub async fn tax_config_get(services: State<'_, AppServices>) -> Result<TaxConfigDto, IpcError> {
    api::tax_config_get(&services).await
}

/// (owner) Creates or changes a tax rate. `from` inclusive, `to` exclusive (business dates);
/// two active rates with the same name may not cover the same day.
#[tauri::command]
#[specta::specta]
pub async fn tax_rate_save(
    services: State<'_, AppServices>,
    tax_rate_id: Option<TaxRateId>,
    name: String,
    rate_ppm: u32,
    from: Option<String>,
    to: Option<String>,
    base_version: Option<u32>,
) -> Result<TaxRateConfigDto, IpcError> {
    api::tax_rate_save(&services, tax_rate_id, name, rate_ppm, from, to, base_version).await
}

/// (owner) Archives a rate no active tax category uses; otherwise `VALIDATION_FAILED` with
/// the categories in `details.value`.
#[tauri::command]
#[specta::specta]
pub async fn tax_rate_archive(
    services: State<'_, AppServices>,
    tax_rate_id: TaxRateId,
    base_version: u32,
) -> Result<(), IpcError> {
    api::tax_rate_archive(&services, tax_rate_id, base_version).await
}

/// (owner) Creates or changes a tax category; making it the default moves the flag.
#[tauri::command]
#[specta::specta]
pub async fn tax_category_save(
    services: State<'_, AppServices>,
    tax_category_id: Option<TaxCategoryId>,
    name: String,
    rate_ids: Vec<TaxRateId>,
    is_default: bool,
    base_version: Option<u32>,
) -> Result<TaxCategoryConfigDto, IpcError> {
    api::tax_category_save(
        &services,
        tax_category_id,
        name,
        rate_ids,
        is_default,
        base_version,
    )
    .await
}

/// The business profile and this till's name (owner).
#[tauri::command]
#[specta::specta]
pub async fn business_profile_get(services: State<'_, AppServices>) -> Result<BusinessProfileDto, IpcError> {
    api::business_profile_get(&services).await
}

/// Saves the profile with the versions it showed (`CONFLICT_VERSION` if either changed).
/// Only what changed is written; `business.updated` / `register.updated` are audited.
#[tauri::command]
#[specta::specta]
pub async fn business_profile_update(
    services: State<'_, AppServices>,
    input: BusinessProfileInputDto,
    business_version: u32,
    register_version: u32,
) -> Result<BusinessProfileDto, IpcError> {
    api::business_profile_update(&services, input, business_version, register_version).await
}

/// Asks for a PNG or JPEG (the dialog opens from Rust), shrinks it to at most 512 px and
/// keeps it as `logo.png` in app data, then records it on the business. `null` when the
/// owner cancels. Receipts saved as PDF show it at the top.
#[tauri::command]
#[specta::specta]
pub async fn business_logo_choose(
    services: State<'_, AppServices>,
    business_version: u32,
) -> Result<Option<BusinessProfileDto>, IpcError> {
    api::business_logo_choose(&services, business_version).await
}

/// Removes the logo from the business and from app data.
#[tauri::command]
#[specta::specta]
pub async fn business_logo_clear(
    services: State<'_, AppServices>,
    business_version: u32,
) -> Result<BusinessProfileDto, IpcError> {
    api::business_logo_clear(&services, business_version).await
}

/// The logo as a `data:image/png;base64,…` URL for the settings preview; `null` when none.
#[tauri::command]
#[specta::specta]
pub async fn business_logo_get(services: State<'_, AppServices>) -> Result<Option<String>, IpcError> {
    api::business_logo_get(&services).await
}

/// Devices attached to this till (DeviceConfigure).
#[tauri::command]
#[specta::specta]
pub async fn devices_list(services: State<'_, AppServices>) -> Result<Vec<DeviceDto>, IpcError> {
    api::devices_list(&services).await
}

/// Adds or changes a device; a printer is used from the next print, a scanner restarts.
#[tauri::command]
#[specta::specta]
pub async fn device_save(
    services: State<'_, AppServices>,
    input: DeviceInputDto,
) -> Result<DeviceDto, IpcError> {
    api::device_save(&services, input).await
}

#[tauri::command]
#[specta::specta]
pub async fn device_remove(services: State<'_, AppServices>, device_id: DeviceId) -> Result<(), IpcError> {
    api::device_remove(&services, device_id).await
}

/// The receipt printer's live state (any signed-in user: the status bar). A printer that
/// pushes its status also sends every change to the window as `printer://status`.
#[tauri::command]
#[specta::specta]
pub async fn printer_status(services: State<'_, AppServices>) -> Result<PrinterStatusDto, IpcError> {
    api::printer_status(&services).await
}

/// Prints a test page on the current printer: ruler, character set, barcode, cut.
#[tauri::command]
#[specta::specta]
pub async fn printer_test(services: State<'_, AppServices>) -> Result<TestPrintDto, IpcError> {
    api::printer_test(&services).await
}

/// Printer models the till knows (Settings → Devices model picker).
#[tauri::command]
#[specta::specta]
pub async fn printer_profiles(services: State<'_, AppServices>) -> Result<Vec<PrinterProfileDto>, IpcError> {
    api::printer_profiles(&services).await
}

/// Finds printers and scanners: serial/USB ports with vendor hints, device files, printer
/// queues, and, when `subnet` is given (a /24 or smaller), network printers on `port`.
#[tauri::command]
#[specta::specta]
pub async fn devices_discover(
    services: State<'_, AppServices>,
    subnet: Option<String>,
    port: Option<u16>,
) -> Result<DiscoveryDto, IpcError> {
    api::devices_discover(&services, subnet, port).await
}

/// The USB HID-POS scanners attached now (Settings → Devices picks one).
#[tauri::command]
#[specta::specta]
pub async fn hid_scanners_list(
    services: State<'_, AppServices>,
) -> Result<Vec<pos_runtime::dto::HidPosDevice>, IpcError> {
    api::hid_scanners_list(&services).await
}

/// The serial and HID-POS scanners set up on this till and how each is doing (any
/// signed-in user: the status bar).
#[tauri::command]
#[specta::specta]
pub async fn scanner_status(services: State<'_, AppServices>) -> Result<Vec<ScannerStatusDto>, IpcError> {
    api::scanner_status(&services).await
}

/// "No sale": opens the cash drawer with a reason. Cashiers need a manager's approval.
#[tauri::command]
#[specta::specta]
pub async fn drawer_open(
    services: State<'_, AppServices>,
    reason: String,
    approval_token_id: Option<pos_domain::ApprovalId>,
) -> Result<(), IpcError> {
    api::drawer_open(&services, reason, approval_token_id).await
}

/// How the customer display is doing (any signed-in user). Its problems never stop a sale.
#[tauri::command]
#[specta::specta]
pub async fn display_status(services: State<'_, AppServices>) -> Result<DisplayStatusDto, IpcError> {
    api::display_status(&services).await
}

/// Shows a test pattern on the customer display (Settings → Devices; audited).
#[tauri::command]
#[specta::specta]
pub async fn display_test(services: State<'_, AppServices>) -> Result<DisplayTestDto, IpcError> {
    api::display_test(&services).await
}

/// How the scale is doing (any signed-in user: the till weighs only when one is set up).
#[tauri::command]
#[specta::specta]
pub async fn scale_status(services: State<'_, AppServices>) -> Result<ScaleStatusDto, IpcError> {
    api::scale_status(&services).await
}

/// Reads the scale once (Settings → Devices → Test scale; audited).
#[tauri::command]
#[specta::specta]
pub async fn scale_test(services: State<'_, AppServices>) -> Result<ScaleTestDto, IpcError> {
    api::scale_test(&services).await
}

/// At payment: the customer display shows the open cart's total due. Never fails because
/// of the display (it may be missing or unplugged).
#[tauri::command]
#[specta::specta]
pub async fn display_show_total(services: State<'_, AppServices>) -> Result<(), IpcError> {
    api::display_show_total(&services).await
}

/// Saves the bundle where the user chooses (null: cancelled; nothing written).
#[tauri::command]
#[specta::specta]
pub async fn diagnostics_export(
    services: State<'_, AppServices>,
) -> Result<Option<DiagnosticsDto>, IpcError> {
    api::diagnostics_export(&services).await
}

/// Sends `amountMinor` of the open cart to the terminal.
#[tauri::command]
#[specta::specta]
pub async fn payment_start(
    services: State<'_, AppServices>,
    cart_id: CartId,
    amount_minor: String,
) -> Result<PaymentAttemptDto, IpcError> {
    api::payment_start(&services, cart_id, amount_minor).await
}

/// Asks the terminal again (the UI calls this while the customer pays).
#[tauri::command]
#[specta::specta]
pub async fn payment_poll(
    services: State<'_, AppServices>,
    attempt_id: PaymentAttemptId,
) -> Result<PaymentAttemptDto, IpcError> {
    api::payment_poll(&services, attempt_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn payment_cancel(
    services: State<'_, AppServices>,
    attempt_id: PaymentAttemptId,
) -> Result<PaymentAttemptDto, IpcError> {
    api::payment_cancel(&services, attempt_id).await
}

/// Settles an attempt whose outcome is unknown, after checking the terminal. A manager's
/// decision: cashiers need an approval.
#[tauri::command]
#[specta::specta]
pub async fn payment_resolve(
    services: State<'_, AppServices>,
    attempt_id: PaymentAttemptId,
    resolution: ResolutionDto,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<PaymentAttemptDto, IpcError> {
    api::payment_resolve(&services, attempt_id, resolution, reason, approval_token_id).await
}

/// Gives back an approved payment whose sale was never completed (cart voided).
#[tauri::command]
#[specta::specta]
pub async fn payment_reverse(
    services: State<'_, AppServices>,
    attempt_id: PaymentAttemptId,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<PaymentAttemptDto, IpcError> {
    api::payment_reverse(&services, attempt_id, reason, approval_token_id).await
}

/// The open cart's card attempts, oldest first (to resume after a restart).
#[tauri::command]
#[specta::specta]
pub async fn payment_attempts(
    services: State<'_, AppServices>,
    cart_id: CartId,
) -> Result<Vec<PaymentAttemptDto>, IpcError> {
    api::payment_attempts(&services, cart_id).await
}

/// Sales, discounts, tax, refunds and net sales per business day and for the range.
#[tauri::command]
#[specta::specta]
pub async fn reports_sales_summary(
    services: State<'_, AppServices>,
    range: DateRangeDto,
) -> Result<SalesSummaryDto, IpcError> {
    api::reports_sales_summary(&services, range).await
}

/// Payments taken and refunded per tender type, split by who confirmed them.
#[tauri::command]
#[specta::specta]
pub async fn reports_tender_mix(
    services: State<'_, AppServices>,
    range: DateRangeDto,
) -> Result<TenderMixDto, IpcError> {
    api::reports_tender_mix(&services, range).await
}

/// The best sellers in the range, returns netted off.
#[tauri::command]
#[specta::specta]
pub async fn reports_top_products(
    services: State<'_, AppServices>,
    range: DateRangeDto,
    by: TopByDto,
    limit: u32,
) -> Result<TopProductsDto, IpcError> {
    api::reports_top_products(&services, range, by, limit).await
}

/// Current stock from the recorded movements; `lowOnly` keeps low and negative items.
#[tauri::command]
#[specta::specta]
pub async fn reports_stock(
    services: State<'_, AppServices>,
    low_only: bool,
) -> Result<StockReportDto, IpcError> {
    api::reports_stock(&services, low_only).await
}

/// Exports a dataset as CSV (RFC 4180, UTF-8 with BOM). Rust asks where to save it with
/// the system dialog and writes the file (the WebView never names a path), then audits it
/// (`report.exported`). `null` when the user cancels: nothing is saved or recorded. Dated
/// datasets need `range`.
#[tauri::command]
#[specta::specta]
pub async fn export_csv(
    services: State<'_, AppServices>,
    dataset: ExportDatasetDto,
    range: Option<DateRangeDto>,
) -> Result<Option<ExportResultDto>, IpcError> {
    api::export_csv(&services, dataset, range).await
}

/// E15-T01 (owner): the audit log, newest first, filtered by action, user and dates.
#[tauri::command]
#[specta::specta]
pub async fn audit_list(
    services: State<'_, AppServices>,
    filter: AuditFilterDto,
    before: Option<String>,
    limit: Option<u32>,
) -> Result<AuditPageDto, IpcError> {
    api::audit_list(&services, filter, before, limit).await
}

/// Sales across every register, from the cloud (E14-T05). Offline, the figures last fetched
/// for the same range and grouping, marked stale; `SYNC_OFFLINE` when there are none, and
/// `SYNC_NOT_LINKED` before this register is linked.
#[tauri::command]
#[specta::specta]
pub async fn reports_cloud_sales(
    services: State<'_, AppServices>,
    range: DateRangeDto,
    group_by: CloudGroupByDto,
) -> Result<CloudSalesReportDto, IpcError> {
    api::reports_cloud_sales(&services, range, group_by).await
}

#[tauri::command]
#[specta::specta]
pub async fn tax_list(services: State<'_, AppServices>) -> Result<Vec<TaxCategoryDto>, IpcError> {
    api::tax_list(&services).await
}

/// What a new product starts as (settings `catalog.default_unit` and
/// `catalog.default_track_stock`), for the editor's blank product. Anyone who sees the catalogue.
#[tauri::command]
#[specta::specta]
pub async fn catalog_new_product_defaults(
    services: State<'_, AppServices>,
) -> Result<NewProductDefaultsDto, IpcError> {
    api::catalog_new_product_defaults(&services).await
}

/// The product list (E06-T06a): one page, by name, with summary columns.
#[tauri::command]
#[specta::specta]
pub async fn product_list(
    services: State<'_, AppServices>,
    filter: ProductFilterDto,
    offset: u32,
    limit: u32,
) -> Result<ProductPageDto, IpcError> {
    api::product_list(&services, filter, offset, limit).await
}

#[tauri::command]
#[specta::specta]
pub async fn product_get(
    services: State<'_, AppServices>,
    product_id: ProductId,
) -> Result<ProductDto, IpcError> {
    api::product_get(&services, product_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn product_create(
    services: State<'_, AppServices>,
    product: ProductInputDto,
) -> Result<ProductDto, IpcError> {
    api::product_create(&services, product).await
}

/// E07-T04: a product for a barcode the till did not know, created from the "not found"
/// prompt. A cashier needs a manager's approval for that barcode (`approvalTokenId`); the
/// product must carry `barcode`.
#[tauri::command]
#[specta::specta]
pub async fn product_create_from_scan(
    services: State<'_, AppServices>,
    product: ProductInputDto,
    barcode: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<ProductDto, IpcError> {
    api::product_create_from_scan(&services, product, barcode, approval_token_id).await
}

/// `baseVersion` is the version the edit started from; a stale edit gives `CONFLICT_VERSION`.
#[tauri::command]
#[specta::specta]
pub async fn product_update(
    services: State<'_, AppServices>,
    product_id: ProductId,
    base_version: u32,
    product: ProductInputDto,
) -> Result<ProductDto, IpcError> {
    api::product_update(&services, product_id, base_version, product).await
}

#[tauri::command]
#[specta::specta]
pub async fn product_archive(
    services: State<'_, AppServices>,
    product_id: ProductId,
    base_version: u32,
) -> Result<ProductDto, IpcError> {
    api::product_archive(&services, product_id, base_version).await
}

/// Barcode first, then SKU (BAR-004). `null` when nothing matches.
#[tauri::command]
#[specta::specta]
pub async fn catalog_lookup_code(
    services: State<'_, AppServices>,
    code: String,
) -> Result<Option<CatalogHitDto>, IpcError> {
    api::catalog_lookup_code(&services, code).await
}

/// Products flagged for quick-select, by name, `limit` (at most 48) per page; `categoryId`
/// narrows to one tab.
#[tauri::command]
#[specta::specta]
pub async fn catalog_quick_select(
    services: State<'_, AppServices>,
    category_id: Option<pos_domain::CategoryId>,
    offset: u32,
    limit: u32,
) -> Result<QuickSelectPageDto, IpcError> {
    api::catalog_quick_select(&services, category_id, offset, limit).await
}

#[tauri::command]
#[specta::specta]
pub async fn catalog_search(
    services: State<'_, AppServices>,
    query: String,
    limit: u32,
) -> Result<Vec<CatalogHitDto>, IpcError> {
    api::catalog_search(&services, query, limit).await
}

/// Every barcode delivery and every typed code (E07-T02). `scanEventId` is minted by the UI
/// per delivery: a repeated delivery is reported as `duplicate` and changes nothing.
#[tauri::command]
#[specta::specta]
pub async fn scan_submit(
    services: State<'_, AppServices>,
    scan_event_id: ScanEventId,
    raw: String,
    source: ScanSourceDto,
) -> Result<ScanOutcomeDto, IpcError> {
    api::scan_submit(&services, scan_event_id, raw, source).await
}

/// An item sold by weight, weighed on the scale (E20-T06): a stable weight becomes a new
/// line's quantity; a moving, zero, negative or out-of-range weight is refused and nothing
/// is added. `scanEventId` is the scan that answered `weigh` (via `scanner`).
/// `typedQtyMilli`: the fallback, a weight typed instead (thousandths of the item's unit);
/// it makes a line of its own too.
#[tauri::command]
#[specta::specta]
pub async fn cart_add_weighed(
    services: State<'_, AppServices>,
    variant_id: VariantId,
    via: WeighViaDto,
    scan_event_id: Option<ScanEventId>,
    typed_qty_milli: Option<String>,
) -> Result<WeighOutcomeDto, IpcError> {
    api::cart_add_weighed(&services, variant_id, via, scan_event_id, typed_qty_milli).await
}

/// Weighs again for a line of an item sold by weight and sets its quantity (the Weigh key).
#[tauri::command]
#[specta::specta]
pub async fn cart_weigh_line(
    services: State<'_, AppServices>,
    line_id: CartLineId,
) -> Result<WeighOutcomeDto, IpcError> {
    api::cart_weigh_line(&services, line_id).await
}

/// The open cart, priced (also after a restart: POS-011).
#[tauri::command]
#[specta::specta]
pub async fn cart_current(services: State<'_, AppServices>) -> Result<CartViewDto, IpcError> {
    api::cart_current(&services).await
}

/// From search or quick-select. `qtyMilli` defaults to the variant's scan quantity.
#[tauri::command]
#[specta::specta]
pub async fn cart_add_variant(
    services: State<'_, AppServices>,
    variant_id: VariantId,
    qty_milli: Option<String>,
    via: AddViaDto,
) -> Result<CartViewDto, IpcError> {
    api::cart_add_variant(&services, variant_id, qty_milli, via).await
}

/// Zero is refused: use `cart_remove_line`.
#[tauri::command]
#[specta::specta]
pub async fn cart_set_quantity(
    services: State<'_, AppServices>,
    line_id: CartLineId,
    qty_milli: String,
) -> Result<CartViewDto, IpcError> {
    api::cart_set_quantity(&services, line_id, qty_milli).await
}

#[tauri::command]
#[specta::specta]
pub async fn cart_remove_line(
    services: State<'_, AppServices>,
    line_id: CartLineId,
) -> Result<CartViewDto, IpcError> {
    api::cart_remove_line(&services, line_id).await
}

/// `discount: null` removes it. Above the cashier limit: a reason, and for a cashier an
/// approval (`APPROVAL_REQUIRED` carries the scope; retry with `approvalTokenId`).
#[tauri::command]
#[specta::specta]
pub async fn cart_set_line_discount(
    services: State<'_, AppServices>,
    line_id: CartLineId,
    discount: Option<DiscountDto>,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, IpcError> {
    api::cart_set_line_discount(&services, line_id, discount, approval_token_id).await
}

/// As `cart_set_line_discount`, for the whole order.
#[tauri::command]
#[specta::specta]
pub async fn cart_set_order_discount(
    services: State<'_, AppServices>,
    discount: Option<DiscountDto>,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, IpcError> {
    api::cart_set_order_discount(&services, discount, approval_token_id).await
}

/// A new unit price for a line, with a reason. A cashier needs an approval.
#[tauri::command]
#[specta::specta]
pub async fn cart_override_price(
    services: State<'_, AppServices>,
    line_id: CartLineId,
    unit_price_minor: String,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, IpcError> {
    api::cart_override_price(&services, line_id, unit_price_minor, reason, approval_token_id).await
}

/// POS-003: `revision` must be the one the cashier saw when confirming.
#[tauri::command]
#[specta::specta]
pub async fn cart_clear(services: State<'_, AppServices>, revision: u32) -> Result<CartViewDto, IpcError> {
    api::cart_clear(&services, revision).await
}

/// Abandons the cart with a reason and returns the next (empty) one. A cashier needs an
/// approval when the cart has lines.
#[tauri::command]
#[specta::specta]
pub async fn cart_void(
    services: State<'_, AppServices>,
    revision: u32,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, IpcError> {
    api::cart_void(&services, revision, reason, approval_token_id).await
}

/// After sign-in: the cart the app was closed with, until it is resumed or discarded.
/// `null` when there is nothing to offer (asked again later, it stays `null`).
#[tauri::command]
#[specta::specta]
pub async fn cart_recovery(services: State<'_, AppServices>) -> Result<Option<RecoveredCartDto>, IpcError> {
    api::cart_recovery(&services).await
}

/// Resume: the recovered cart, priced as items sell now, with changed prices marked.
#[tauri::command]
#[specta::specta]
pub async fn cart_recovery_resume(services: State<'_, AppServices>) -> Result<CartViewDto, IpcError> {
    api::cart_recovery_resume(&services).await
}

/// Discard: empties the recovered cart (needs the right to clear a cart), audited as
/// `cart.recovery_discarded`. `revision` is the one the prompt showed.
#[tauri::command]
#[specta::specta]
pub async fn cart_recovery_discard(
    services: State<'_, AppServices>,
    revision: u32,
) -> Result<CartViewDto, IpcError> {
    api::cart_recovery_discard(&services, revision).await
}

/// POS-012: sets the cart aside (with an optional label, at most 40 characters) and returns
/// a fresh empty one. An empty cart cannot be parked; at most 20 per register.
#[tauri::command]
#[specta::specta]
pub async fn cart_park(
    services: State<'_, AppServices>,
    revision: u32,
    label: Option<String>,
) -> Result<CartViewDto, IpcError> {
    api::cart_park(&services, revision, label).await
}

/// POS-012: the parked carts on this register, oldest first, priced as they sell today.
#[tauri::command]
#[specta::specta]
pub async fn cart_parked_list(services: State<'_, AppServices>) -> Result<Vec<ParkedCartDto>, IpcError> {
    api::cart_parked_list(&services).await
}

/// POS-012: makes a parked cart the current one. The current cart must be empty.
#[tauri::command]
#[specta::specta]
pub async fn cart_resume(
    services: State<'_, AppServices>,
    cart_id: pos_domain::CartId,
) -> Result<CartViewDto, IpcError> {
    api::cart_resume(&services, cart_id).await
}

/// POS-012: voids a parked cart without resuming it, with a reason; a cashier needs a
/// manager's approval (as for voiding a sale). Returns the parked carts left.
#[tauri::command]
#[specta::specta]
pub async fn cart_discard_parked(
    services: State<'_, AppServices>,
    cart_id: pos_domain::CartId,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<Vec<ParkedCartDto>, IpcError> {
    api::cart_discard_parked(&services, cart_id, reason, approval_token_id).await
}

/// Completes the sale (E09-T08): one transaction for the receipt number, sale, tenders,
/// stock and audit, then a fresh cart. The UI shows "completed" only when this returns.
/// `terminal`: approved card-terminal payments to include (E22-T02). Afterwards the cash
/// drawer opens when cash was taken and `drawer.open_on_cash_sale` is on (E20-T05).
#[tauri::command]
#[specta::specta]
pub async fn checkout_complete(
    services: State<'_, AppServices>,
    cart_id: pos_domain::CartId,
    revision: u32,
    tenders: Vec<TenderInputDto>,
    terminal: Option<Vec<TerminalTenderDto>>,
) -> Result<CompletedSaleDto, IpcError> {
    api::checkout_complete(&services, cart_id, revision, tenders, terminal).await
}

/// A sale's receipt as stored at completion, rendered for 58 or 80 mm paper (E13-T03).
/// `saleId: null` is the last sale on this till. `widthMm: null` uses the setting.
#[tauri::command]
#[specta::specta]
pub async fn receipt_get(
    services: State<'_, AppServices>,
    sale_id: Option<pos_domain::SaleId>,
    width_mm: Option<u32>,
) -> Result<ReceiptDto, IpcError> {
    api::receipt_get(&services, sale_id, width_mm).await
}

/// Prints a sale's receipt (the last sale's for `saleId: null`). The first copy is the
/// original; later copies are reprints. Runs after the sale is committed: a printer problem
/// never affects the sale.
#[tauri::command]
#[specta::specta]
pub async fn receipt_print(
    services: State<'_, AppServices>,
    sale_id: Option<pos_domain::SaleId>,
) -> Result<PrintJobDto, IpcError> {
    api::receipt_print(&services, sale_id).await
}

/// Tries a failed print job again (the printer refused it, so nothing was printed).
#[tauri::command]
#[specta::specta]
pub async fn print_job_retry(
    services: State<'_, AppServices>,
    job_id: pos_domain::PrintJobId,
) -> Result<PrintJobDto, IpcError> {
    api::print_job_retry(&services, job_id).await
}

/// The operator's answer to "did it print?" for a job with an unknown outcome. `printed:
/// false` prints a new copy marked REPRINT.
#[tauri::command]
#[specta::specta]
pub async fn print_job_resolve(
    services: State<'_, AppServices>,
    job_id: pos_domain::PrintJobId,
    printed: bool,
) -> Result<PrintJobDto, IpcError> {
    api::print_job_resolve(&services, job_id, printed).await
}

/// Finds a sale by the number on its receipt (typed, or scanned from the receipt's
/// barcode), with what can still be returned per line.
#[tauri::command]
#[specta::specta]
pub async fn return_find(
    services: State<'_, AppServices>,
    receipt_number: String,
) -> Result<ReturnableSaleDto, IpcError> {
    api::return_find(&services, receipt_number).await
}

/// What returning `lines` would refund. Nothing is written.
#[tauri::command]
#[specta::specta]
pub async fn return_preview(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    lines: Vec<ReturnLineInputDto>,
) -> Result<ReturnPlanDto, IpcError> {
    api::return_preview(&services, sale_id, lines).await
}

/// Makes the return (E12-T02): one transaction for the return, refunds, stock, refund
/// receipt and audit. A cashier needs a manager's approval for this sale (APPROVAL_REQUIRED
/// carries the scope) unless the shop turned that off.
#[tauri::command]
#[specta::specta]
pub async fn return_create(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    lines: Vec<ReturnLineInputDto>,
    reason: pos_domain::returns::ReturnReason,
    note: Option<String>,
    refunds: Vec<TenderInputDto>,
    approval_token_id: Option<ApprovalId>,
) -> Result<CompletedReturnDto, IpcError> {
    api::return_create(
        &services,
        sale_id,
        lines,
        reason,
        note,
        refunds,
        approval_token_id,
    )
    .await
}

/// An exchange: the return and the sale of the current cart in one transaction. The
/// returned value pays for the cart (recorded as a cash refund and a cash payment of the same
/// amount); `tenders` is what the customer pays on top, `refunds` what of the returned value
/// is paid back other than as change. Same approval rule as a return.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
#[specta::specta]
pub async fn exchange_complete(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    lines: Vec<ReturnLineInputDto>,
    reason: pos_domain::returns::ReturnReason,
    note: Option<String>,
    refunds: Vec<TenderInputDto>,
    approval_token_id: Option<ApprovalId>,
    cart_id: pos_domain::CartId,
    revision: u32,
    tenders: Vec<TenderInputDto>,
) -> Result<CompletedExchangeDto, IpcError> {
    api::exchange_complete(
        &services,
        sale_id,
        lines,
        reason,
        note,
        refunds,
        approval_token_id,
        cart_id,
        revision,
        tenders,
    )
    .await
}

/// D-02: issues the VAT tax invoice of a sale for a registered buyer (TIN, name, address as
/// on their certificate). One per sale; numbered `YYMMM_<register>_XXXXX`.
#[tauri::command]
#[specta::specta]
pub async fn tax_invoice_issue(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    purchaser_tin: String,
    purchaser_name: String,
    purchaser_address: Vec<String>,
) -> Result<ReceiptDto, IpcError> {
    api::tax_invoice_issue(
        &services,
        sale_id,
        purchaser_tin,
        purchaser_name,
        purchaser_address,
    )
    .await
}

/// A sale's tax invoice as issued, for 58 or 80 mm paper; `null` if none was issued.
#[tauri::command]
#[specta::specta]
pub async fn tax_invoice_get(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    width_mm: Option<u32>,
) -> Result<Option<ReceiptDto>, IpcError> {
    api::tax_invoice_get(&services, sale_id, width_mm).await
}

/// Prints a sale's tax invoice; later copies are marked as copies.
#[tauri::command]
#[specta::specta]
pub async fn tax_invoice_print(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
) -> Result<PrintJobDto, IpcError> {
    api::tax_invoice_print(&services, sale_id).await
}

/// Saves a sale's tax invoice as a PDF (receipt width or A4) where the user chooses.
#[tauri::command]
#[specta::specta]
pub async fn tax_invoice_export_pdf(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
    paper: PdfPaperDto,
) -> Result<Option<SavedFileDto>, IpcError> {
    api::tax_invoice_export_pdf(&services, sale_id, paper).await
}

/// A return's refund receipt as stored, rendered for 58 or 80 mm paper.
#[tauri::command]
#[specta::specta]
pub async fn return_receipt_get(
    services: State<'_, AppServices>,
    return_id: pos_domain::ReturnId,
    width_mm: Option<u32>,
) -> Result<ReceiptDto, IpcError> {
    api::return_receipt_get(&services, return_id, width_mm).await
}

/// Prints a return's refund receipt (later copies are reprints).
#[tauri::command]
#[specta::specta]
pub async fn return_receipt_print(
    services: State<'_, AppServices>,
    return_id: pos_domain::ReturnId,
) -> Result<PrintJobDto, IpcError> {
    api::return_receipt_print(&services, return_id).await
}

/// Saves a sale's receipt (`saleId`) or a return's refund receipt (`returnId`) as a PDF
/// (E13-T04, AT-08: no printer needed). Rust renders it, asks where to save it with the
/// system dialog, and writes the file; the WebView never names a path. `null` when the
/// user cancels the dialog. Audited as `receipt.exported_pdf`.
#[tauri::command]
#[specta::specta]
pub async fn receipt_export_pdf(
    services: State<'_, AppServices>,
    sale_id: Option<pos_domain::SaleId>,
    return_id: Option<pos_domain::ReturnId>,
    paper: PdfPaperDto,
) -> Result<Option<SavedFileDto>, IpcError> {
    api::receipt_export_pdf(&services, sale_id, return_id, paper).await
}

/// Completed sales on this device, newest first, a page at a time. `after` is the previous
/// page's `next`; `limit` defaults to 50 (at most 200).
#[tauri::command]
#[specta::specta]
pub async fn sales_list(
    services: State<'_, AppServices>,
    filter: SalesFilterDto,
    after: Option<String>,
    limit: Option<u32>,
) -> Result<SalesPageDto, IpcError> {
    api::sales_list(&services, filter, after, limit).await
}

/// One completed sale as recorded: lines, discounts, tax, tenders and the returns made since.
#[tauri::command]
#[specta::specta]
pub async fn sales_get(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
) -> Result<SaleDetailDto, IpcError> {
    api::sales_get(&services, sale_id).await
}

/// Posts an opening-stock, goods-received, adjustment or write-off document in one
/// transaction. Receiving needs `InventoryReceive`; adjusting and writing off need
/// `InventoryAdjust`. Posted documents cannot be edited: post a correcting one.
#[tauri::command]
#[specta::specta]
pub async fn inventory_post_document(
    services: State<'_, AppServices>,
    draft: DocumentDraftDto,
) -> Result<PostedDocumentDto, IpcError> {
    api::inventory_post_document(&services, draft).await
}

/// E11-T06: stock balances that differ from the sum of their movements (empty is healthy).
#[tauri::command]
#[specta::specta]
pub async fn stock_verify(services: State<'_, AppServices>) -> Result<Vec<StockDriftDto>, IpcError> {
    api::stock_verify(&services).await
}

/// E11-T06 (owner, diagnostics): recomputes every balance from the movements in one
/// transaction, audited. Returns what was wrong before.
#[tauri::command]
#[specta::specta]
pub async fn stock_rebuild(services: State<'_, AppServices>) -> Result<Vec<StockDriftDto>, IpcError> {
    api::stock_rebuild(&services).await
}

/// E11-T05: stock on hand for every stock-tracked item (OK / Low / Negative), for anyone who
/// can see inventory. `lowOnly` keeps low and negative items.
#[tauri::command]
#[specta::specta]
pub async fn stock_overview(
    services: State<'_, AppServices>,
    low_only: bool,
) -> Result<StockReportDto, IpcError> {
    api::stock_overview(&services, low_only).await
}

/// One posted stock document (goods received, adjustment, write-off, opening stock).
#[tauri::command]
#[specta::specta]
pub async fn stock_document_get(
    services: State<'_, AppServices>,
    document_id: pos_domain::InventoryDocumentId,
) -> Result<StockDocumentDto, IpcError> {
    api::stock_document_get(&services, document_id).await
}

/// E11-T05: one item's stock movements, newest first, with what caused each.
#[tauri::command]
#[specta::specta]
pub async fn stock_history(
    services: State<'_, AppServices>,
    variant_id: VariantId,
    limit: u32,
) -> Result<Vec<StockHistoryDto>, IpcError> {
    api::stock_history(&services, variant_id, limit).await
}

/// Pushes pending events now, with the retry delay reset (E17-T03). Any signed-in user.
#[tauri::command]
#[specta::specta]
pub async fn sync_retry_now(services: State<'_, AppServices>) -> Result<(), IpcError> {
    api::sync_retry_now(&services).await
}

/// Where sync stands. Any signed-in user.
#[tauri::command]
#[specta::specta]
pub async fn sync_status(services: State<'_, AppServices>) -> Result<SyncStatusDto, IpcError> {
    api::sync_status(&services).await
}

/// The owner signs in to the cloud (owner only). The password is passed through once and
/// never stored or logged; the sign-in is kept in memory for `sync_link_complete`.
#[tauri::command]
#[specta::specta]
pub async fn sync_link_start(
    services: State<'_, AppServices>,
    email: String,
    password: String,
) -> Result<LinkOptionsDto, IpcError> {
    api::sync_link_start(&services, email, password).await
}

/// Links this register (owner only), after `sync_link_start`. A link interrupted by a lost
/// connection resumes when this is called again.
#[tauri::command]
#[specta::specta]
pub async fn sync_link_complete(
    services: State<'_, AppServices>,
    mode: LinkMode,
    business_id: Option<String>,
    replace_existing: bool,
) -> Result<LinkResultDto, IpcError> {
    api::sync_link_complete(&services, mode, business_id, replace_existing).await
}

/// Events the cloud refused and open conflicts (E17-T09, owner).
#[tauri::command]
#[specta::specta]
pub async fn sync_repair_queue(services: State<'_, AppServices>) -> Result<RepairQueueDto, IpcError> {
    api::sync_repair_queue(&services).await
}

/// Repair-queue actions (E17-T09, owner): view an event's payload, or export a support file.
#[tauri::command]
#[specta::specta]
pub async fn sync_repair_action(
    services: State<'_, AppServices>,
    action: RepairAction,
    event_id: Option<String>,
) -> Result<RepairActionResultDto, IpcError> {
    api::sync_repair_action(&services, action, event_id).await
}

/// Whether a sale has reached the cloud (AT-13). Any signed-in user: the till shows it after
/// a sale.
#[tauri::command]
#[specta::specta]
pub async fn sale_sync_state(
    services: State<'_, AppServices>,
    sale_id: pos_domain::SaleId,
) -> Result<SaleSyncDto, IpcError> {
    api::sale_sync_state(&services, sale_id).await
}

/// Open conflicts with what differs (E18-T02, ConflictResolve).
#[tauri::command]
#[specta::specta]
pub async fn sync_conflicts_list(services: State<'_, AppServices>) -> Result<Vec<ConflictDto>, IpcError> {
    api::sync_conflicts_list(&services).await
}

/// Resolves a conflict (E18-T02, ConflictResolve). A version conflict takes a choice per
/// differing field; a barcode or SKU conflict takes `identifiers`: `remove` (from this
/// product) or `move` (to this product, from the one holding it).
#[tauri::command]
#[specta::specta]
pub async fn sync_conflict_resolve(
    services: State<'_, AppServices>,
    conflict_id: String,
    choices: Vec<FieldChoiceDto>,
    identifiers: Option<String>,
) -> Result<(), IpcError> {
    api::sync_conflict_resolve(&services, conflict_id, choices, identifiers).await
}

/// Asks for a CSV file, reads it and stages it as an import job. `null` when the user
/// cancels the dialog. The catalogue does not change.
#[tauri::command]
#[specta::specta]
pub async fn import_products_open(
    services: State<'_, AppServices>,
) -> Result<Option<ImportPreviewDto>, IpcError> {
    api::import_products_open(&services).await
}

/// Checks every row with the chosen columns and duplicate policy. Repeatable until committed.
#[tauri::command]
#[specta::specta]
pub async fn import_products_validate(
    services: State<'_, AppServices>,
    job_id: ImportJobId,
    mapping: Vec<MappingEntryDto>,
    on_duplicate: OnDuplicateDto,
) -> Result<ImportSummaryDto, IpcError> {
    api::import_products_validate(&services, job_id, mapping, on_duplicate).await
}

/// Creates and updates the products, 500 per transaction. After an interruption, run it
/// again: rows already committed are not imported twice.
#[tauri::command]
#[specta::specta]
pub async fn import_products_commit(
    services: State<'_, AppServices>,
    job_id: ImportJobId,
) -> Result<ImportCommitDto, IpcError> {
    api::import_products_commit(&services, job_id).await
}

/// How far a running commit has got, for its progress bar. The screen asks every few hundred
/// milliseconds while `import_products_commit` runs.
#[tauri::command]
#[specta::specta]
pub async fn import_products_progress(
    services: State<'_, AppServices>,
    job_id: ImportJobId,
) -> Result<ImportProgressDto, IpcError> {
    api::import_products_progress(&services, job_id).await
}

/// Saves the rows that were not imported (with an `error` column) where the user chooses.
#[tauri::command]
#[specta::specta]
pub async fn import_products_error_report(
    services: State<'_, AppServices>,
    job_id: ImportJobId,
) -> Result<Option<SavedFileDto>, IpcError> {
    api::import_products_error_report(&services, job_id).await
}

/// Abandons an import that has not started committing.
#[tauri::command]
#[specta::specta]
pub async fn import_products_cancel(
    services: State<'_, AppServices>,
    job_id: ImportJobId,
) -> Result<(), IpcError> {
    api::import_products_cancel(&services, job_id).await
}
