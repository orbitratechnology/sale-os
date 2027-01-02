# 07 — Contracts: Operations, Errors, REST API, Sync Events

There are three contract surfaces. Each has one source of truth and is checked in CI:

| Surface | Source of truth | Generated artefact | CI check |
|---|---|---|---|
| Operations of the till | `pos_runtime::api`: one function each | none: the app calls them, so the compiler checks it | `crates/pos-runtime/tests/operations.rs` |
| Cloud REST | `contracts/openapi/pos-cloud.v1.yaml` | Rust DTOs are hand-written in `pos-sync::api` and checked against the spec by `apps/cloud-api/tests/contract*.rs` | The same tests: the document, every route, made-up requests (E16-T06) |
| Sync events | Rust payload types in `pos-sync::events` | `contracts/events/<type>.v<n>.schema.json` (`schemars`) | `xtask gen-schemas --check` and compatibility diff (E17-T01) |

---

## 1. The till's operations

### 1.1 Rules

- Every operation is an async function in `pos_runtime::api`, named by area and verb
  (`api::sale::cart_scan` is `cart_scan` below). The `dispatch` feature gives them their names, for
  the tests that try every operation in every role.
- The **actor is never an argument.** An operation reads the unlocked session, and one that needs
  a session fails with `SESSION_LOCKED` if there is none.
- Amounts and quantities are `Money` and `Quantity`: whole minor units and thousandths (ADR-001,
  -002). As JSON, in the tests, they are integers.
- Every operation returns `Result<T, ApiError>`.
- Text that a person typed is checked for card numbers before the operation runs.
- Files are chosen in the system's dialog, which `pos-runtime` asks for (`FileDialog`); a screen
  never names a path.

### 1.2 Role → permission matrix (enforced by `role_grants`; covered by test E05-T03)

| Permission | Owner | Manager | Cashier | Notes |
|---|:-:|:-:|:-:|---|
| SaleComplete, CartClear, SalesView, CatalogView, InventoryView, CashSessionOpen | ✓ | ✓ | ✓ | |
| CartLineDiscount, CartOrderDiscount | ✓ | ✓ | ✓ | A cashier is limited to `discount.cashier_max_ppm` (default 10%). Above that, `DiscountAboveThreshold` approval is needed. |
| DiscountAboveThreshold, PriceOverride, CartVoid (cart with lines) | ✓ | ✓ | approval | |
| ExternalTenderRecord | ✓ | ✓ | ✓ | Configurable: `payments.cashier_external_tender` |
| ReceiptReprint | ✓ | ✓ | ✓ | Every reprint is audited and marked as a REPRINT copy |
| ReturnCreate | ✓ | ✓ | approval | `returns.cashier_requires_approval` (default true) |
| ReturnApprove | ✓ | ✓ | – | |
| CatalogEdit, CatalogImport, CatalogExport | ✓ | ✓ | – | |
| BarcodeCreateFromScan | ✓ | ✓ | approval | E07-T04: "Ask a manager" from the not-found prompt. The approval covers one product carrying that scanned barcode (`product_create_from_scan`); everything else in the catalogue stays CatalogEdit. |
| InventoryReceive | ✓ | ✓ | – | |
| InventoryAdjust | ✓ | ✓ | – | |
| CashSessionClose, CashSessionViewVariance | ✓ | ✓ | close only (blind count) | With `cash.blind_count` (default true) nobody sees the expected cash of an open drawer |
| CashDrop | ✓ | ✓ | ✓ | Cash to the safe during a session |
| RefundBeyondDrawer | ✓ | ✓ | approval | A cash refund larger than the drawer should hold. Whoever approved the return has approved this |
| PaymentCorrect | ✓ | ✓ | approval | Say that a payment of a finished sale was of another kind, while its drawer is open |
| CashPaidInOut | ✓ | ✓ | approval | Cash put in or paid out without a sale, with a reason |
| ReportsView, ReportsExport | ✓ | ✓ | – | |
| AuditView, SettingsEdit, StaffManage, DeviceLink, SyncManage | ✓ | – | – | |
| ConflictResolve | ✓ | ✓ | – | |
| DeviceConfigure | ✓ | ✓ | – | This till's printers, scanners (serial, USB HID-POS), customer display, scale and terminals; test print, display and scale (ADR-024) |
| DrawerOpen | ✓ | ✓ | approval | "No sale": opens the cash drawer with a reason, audited as `cash_drawer.opened` (E20-T05) |
| DevtoolsUse | debug builds only | | | |

"approval" means the operation fails with `APPROVAL_REQUIRED` unless the call carries a valid
`approvalTokenId` from an approver who holds the permission.

### 1.3 Operations

| Operation | Permission | Input → Output | Task |
|---|---|---|---|
| `app_bootstrap_state` | none | `→ { setupComplete, mode, linkState, register?, business? }` | E04-T01 |
| `setup_create_workspace` | none (only while setup is incomplete) | `{ business, location, register, owner:{name,pin}, taxDefaults } → WorkspaceDto` | E04-T01 |
| `setup_set_mode` | SettingsEdit | `{ mode:'sandbox'\|'live' } → ()` | E04-T02 |
| `auth_list_users` | none | `→ [{ userId, displayName, role }]` (active users only) | E05-T02 |
| `auth_login` | none | `{ userId, pin } → SessionDto` | E05-T02 |
| `auth_logout` / `auth_lock` | session | `→ ()` | E05-T05 |
| `auth_unlock` | none | `{ pin } → SessionDto` (the same user, or a manager who takes over) | E05-T05 |
| `auth_request_approval` | session | `{ approverUserId, pin, scope } → { approvalTokenId, expiresAt }` | E05-T04 |
| `staff_list` / `staff_create` / `staff_update` / `staff_deactivate` / `staff_reactivate` / `staff_reset_pin` | StaffManage | … | E05-T01 |
| `categories_list` / `category_save` / `category_archive` | CatalogView / CatalogEdit | Tree at most 3 levels, no cycles (`VALIDATION_FAILED`, `details.field = parent`); archiving needs no active subcategories; versioned | E06-T05 |
| `tax_config_get` / `tax_rate_save` / `tax_rate_archive` / `tax_category_save` | SettingsEdit (owner) | Rates with `from` (inclusive) / `to` (exclusive) business dates; same-name active rates may not overlap; a used rate cannot be archived (`details.value` lists the categories); exactly one default category (setting a new default moves the flag) | E06-T05 |
| `settings_get` / `settings_update` | session / SettingsEdit | `{ key, value, baseVersion }` | E04-T03 |
| `business_get` / `business_update` | session / SettingsEdit | | E04-T03 |
| `tax_list` / `tax_rate_upsert` / `tax_category_upsert` | CatalogView / SettingsEdit | | E06-T05 |
| `category_list` / `category_upsert` / `category_archive` | CatalogView / CatalogEdit | | E06-T05 |
| `product_list` | CatalogView | `{ filter, page } → Paged<ProductRow>` | E06-T06a |
| `product_get` | CatalogView | `{ productId } → ProductDto` | E06-T02 |
| `product_create` / `product_update` | CatalogEdit | `{ product, baseVersion? } → ProductDto` | E06-T02 |
| `product_create_from_scan` | CatalogEdit, or a BarcodeCreateFromScan approval for `barcode` | `{ product, barcode, approvalTokenId? } → ProductDto` (the product must carry `barcode`) | E07-T04 |
| `product_archive` | CatalogEdit | `{ productId, baseVersion } → ()` | E06-T02 |
| `catalog_lookup_code` | CatalogView | `{ code } → { kind:'barcode'\|'sku', variant } \| null` | E06-T04 |
| `catalog_search` | CatalogView | `{ query, limit } → [SearchHit]` | E06-T04 |
| `catalog_shelf` | CatalogView | `{shelf, offset, limit} → {categories, quick, total, products}` | E09-T04 |
| `product_photo_get` / `_set` / `_clear` | CatalogView / CatalogEdit | the photo stays on this till: a 320 px square JPEG | CAT-010 |
| `product_photos_match` | CatalogEdit | `{files} → [product or null]`, by barcode, SKU or name | CAT-010 |
| `business_logo_get` / `_colour` | anyone | the logo as a `data:` URL, and the colour there is most of in it (`#rrggbb`); `null` without one | SET-001 |
| `business_logo_choose` / `_clear` | SettingsEdit | `{businessVersion} → profile`; kept in the database, so that backups have it | SET-001 |
| `display_pictures_list` / `display_picture_get` | anyone | the shop's own pictures for its customer's screen, whole, at most 1920 px | ADR-042 |
| `display_picture_add` / `_remove` | SettingsEdit | `{image}` / `{id}`; ten at most, on this till only | ADR-042 |
| `stock_suppliers` | InventoryView | who goods came from, the latest first, at most 12 | E11 |
| `import_products_open` | CatalogImport | `→ { jobId, fileName, encoding, delimiter, header, sample, totalRows, mapping } \| null`: Rust opens the system "Open" dialog and reads the file ; null when cancelled | E06-T07 |
| `import_products_validate` | CatalogImport | `{ jobId, mapping: [{ column, index }], onDuplicate: skip\|update\|error } → { totalRows, validRows, errorRows, duplicateRows, skippedRows, productsToCreate, productsToUpdate, problems: [{ line, status, messages }] }` (first 200 problems); repeatable until committed | E06-T07 |
| `import_products_commit` | CatalogImport | `{ jobId } → { productsCreated, productsUpdated, rowsCommitted }`; 500 products per transaction, each with one `catalog.import_committed` audit row; run again to resume | E06-T07 |
| `import_products_error_report` | CatalogImport | `{ jobId } → { path, fileName } \| null`: the rows not imported with an `error` column, saved through the system dialog | E06-T07 |
| `import_products_cancel` | CatalogImport | `{ jobId } → ()` before committing | E06-T07 |
| `scan_submit` | SaleComplete | `{ scanEventId, raw, source, symbologyHint? } → ScanOutcome` (`Added{line} \| Incremented{line} \| NotFound{code} \| Duplicate \| Invalid{reason} \| Weigh{variant}`; `Weigh`: an item sold by weight while a scale is set up, recorded but not added) | E07-T02, E20-T06 |
| `cart_current` | session | `→ CartView` (cart and `PricedCart`) | E09-T01 |
| `cart_add_variant` | SaleComplete | `{ variantId, qty?, via } → CartView` | E09-T01 |
| `cart_add_weighed` / `cart_weigh_line` | SaleComplete | `{ variantId, via, scanEventId?, typedQty? }` / `{ lineId }` → `Weighed{cart, lineId, weightGrams} \| Refused{reason, message}`: a stable weight above zero from the scale (or a typed one) as a line of its own / the line's new quantity; `reason`: `no_scale`, `unstable`, `zero`, `negative`, `overload`, `underload`, `failed` | E20-T06 |
| `cart_set_quantity` / `cart_remove_line` | SaleComplete | `→ CartView` | E09-T01 |
| `cart_set_line_discount` / `cart_set_order_discount` | CartLineDiscount / CartOrderDiscount (+ approval) | `{ …, discount (with `reason` above the limit), approvalTokenId? } → CartView` | E08-T02 |
| `cart_override_price` | PriceOverride (+ approval) | `{ lineId, unitPrice, reason, approvalTokenId? } → CartView` | E08-T02 |
| `cart_clear` | CartClear | `{ revision } → CartView` | E09-T01 |
| `cart_void` | CartVoid | `{ reason, revision } → ()` | E12-T04 |
| `cart_recovery_state` / `cart_discard_recovered` | session | `→ { recovered: CartView? }` | E09-T02 |
| `checkout_complete` | SaleComplete (+ ExternalTenderRecord when needed) | `{ cartId, revision, tenders:[TenderInput] } → CompletedSaleDto` | E09-T08 |
| `sales_list` / `sales_get` | SalesView | `{ filter: { from?, to?, receipt?, cashierUserId?, tender? }, after?, limit? } → { rows, next? }`; `{ saleId } → SaleDetailDto`. Finding by receipt number is the `receipt` filter (full number or its digits), and `return_find` for returns, so there is no separate `sales_find_by_receipt` | E12-T03 |
| `return_preview` | ReturnCreate | `{ saleId, lines } → ReturnPlanDto` | E12-T01 |
| `return_create` | ReturnCreate (+ approval) | `ReturnRequest → ReturnDto` | E12-T02 |
| `exchange_complete` | ReturnCreate (+ approval), SaleComplete (+ ExternalTenderRecord when needed) | `{ saleId, lines, reason, note?, refunds, approvalTokenId?, cartId, revision, tenders } → { return: ReturnDto, sale: CompletedSaleDto }`: the return and the sale of the cart in one transaction; the returned value is a cash refund and a cash payment of the same amount | E12-T02 |
| `tax_invoice_issue` / `tax_invoice_get` | SaleComplete / SalesView | D-02 (Sri Lanka): `{ saleId, purchaserTin, purchaserName, purchaserAddress[] } → ReceiptDto` (one per sale, numbered `YYMMM_<register>_XXXXX`; audited `tax_invoice.issued`); `{ saleId, widthMm? } → ReceiptDto \| null` | D-02 |
| `tax_invoice_print` / `tax_invoice_export_pdf` | SalesView | `{ saleId } → PrintJobDto`; `{ saleId, paper } → { path, fileName } \| null` | D-02 |
| `inventory_overview` / `inventory_history` | InventoryView | | E11-T05 |
| `inventory_post_document` | InventoryReceive (opening/receipt) / InventoryAdjust (adjustment/write_off) | `InventoryDocumentDraft → DocumentDto` | E11-T02/T03 |
| `cash_session_current` / `cash_session_open` / `cash_session_close` | see matrix | | E15-T02 |
| `cash_session_z_get` / `cash_session_z_print` | CashSessionViewVariance | `{ sessionId? }` (null: the last closed session) | E15-T02 |
| `cash_session_z_export_pdf` | CashSessionViewVariance | `{ sessionId?, paper: receipt\|a4 } → { path, fileName } \| null` (null: the user cancelled the save dialog); audited `receipt.exported_pdf` | E15-T02, E13-T04 |
| `stock_document_get` | InventoryView | `{ documentId } → { documentNo, docType, reason?, supplierName?, reference?, note?, localTime, actorName, approverName?, lines[] }` | E11-T05 |
| `stock_overview` / `stock_history` | InventoryView | `{ lowOnly }` → the stock report rows; `{ variantId, limit }` → movements newest first with type, delta, bucket, source number, user, time | E11-T05 |
| `settings_get` / `settings_update` | SettingsEdit (owner) | `→ [{ key, group, label, help, kind, value, version }]`; `{ key, value, baseVersion } → setting` (unknown key or wrong type: `VALIDATION_FAILED`; stale version: `CONFLICT_VERSION`). Registry and defaults: docs/settings.md (generated) | E04-T03 |
| `business_profile_get` / `business_profile_update` | SettingsEdit (owner) | `→ BusinessProfileDto` (name, legal name, tax registration no., address lines, phone, email, this till's name; country, time zone, currency and tax mode read-only); `{ input, businessVersion, registerVersion } → BusinessProfileDto`. Only what changed is written; `business.updated` (audit metadata: the names of the changed fields) and `register.upserted` (audit `register.updated` from/to). Invalid input: `VALIDATION_FAILED` with `details.field` (and `details.value` = the maximum length) | E04-T03 |
| `app_preferences` / `auth_lock` | session | Scanner suffix and key gap, idle-lock seconds; `auth_lock` ends the session for inactivity (`auth.session_locked`) | E04-T03 |
| `audit_list` | AuditView (owner) | `{ filter: { action? (exact, or a group ending in `.`), userId? (actor or approver), from?, to? (business dates) }, before?, limit? } → { rows: [{ localTime, action, actorName, approverName, entityType, entityId, entityLabel, metadata }], next }` | E15-T01 |
| `stock_verify` | InventoryView | `→ [{ locationId, locationName, variantId, itemName, sku, bucket, recorded, fromMovements }]` (empty is healthy) | E11-T06 |
| `stock_rebuild` | SettingsEdit (owner) | `→` the drift that was repaired; audited `inventory.projection_rebuilt` | E11-T06 |
| `receipt_get_document` | SalesView | `{ source, id } → ReceiptDocument` | E13-T03 |
| `receipt_export_pdf` | SalesView | `{ saleId \| returnId, paper: receipt\|a4 } → { path, fileName } \| null` (null: the user cancelled the save dialog); audited `receipt.exported_pdf` | E13-T04 |
| `receipt_print` / `receipt_reprint` | SalesView / ReceiptReprint | `{ receiptId } → PrintJobDto` | E13-T06 |
| `print_jobs_active` / `print_job_resolve_unknown` | session | `{ jobId, outcome:'printed'\|'not_printed' } → ()` | E13-T06 |
| `reports_sales_summary` / `reports_tender_mix` / `reports_top_products` / `reports_stock` | ReportsView | `{ range: { from, to } }` (+ `by`, `limit` for top products; `lowOnly` for stock) → … + `scope: { scope: 'device', asOf }`. The `scope: 'cloud'` argument arrives with Stage 3. Definitions: docs/reporting-definitions.md | E14 |
| `reports_vat` | ReportsView | `{ range } → { registered, rows: [{ name, ratePpm, taxable, tax, refunded…, net… }], total, untaxed, invoices[] }` | REP-009 |
| `reports_to_order` | ReportsView | `{ what: { lookBackWeeks, coverWeeks, supplier? } } → { rows, suppliers, cost? }`, the most urgent first | INV-012 |
| `to_order_print` / `to_order_save` | ReportsView / ReportsExport | `{ what } → { result: printed \| failed \| uncertain }`; `{ what, file: pdf \| csv } → { path, fileName } \| null`; audited `report.exported` | INV-012 |
| `export_csv` | ReportsExport / CatalogExport (products, stock) | `{ dataset, range? } → { path, fileName, rows } \| null`: Rust asks where to save with the system dialog and writes the file (null: cancelled; nothing saved or audited); audited `report.exported` with the saved file's name | E14-T04 |
| `audit_list` | AuditView | | E15-T01 |
| `sync_status` | session | `→ SyncStatusDto { linkState, pending, rejected, conflicts, lastPushOkAt, lastPullOkAt, lastError?, clockSkewWarning }` | E17-T09 |
| `sync_link_start` / `sync_link_complete` | DeviceLink | Owner email + password → link result | E17-T08 |
| `sync_retry_now` | session | | E17-T03 |
| `shop_status` | DeviceLink (owner) | `→ { part: alone \| main \| joined, mayBeMain, inACloud, shop, tills[], invitation?, problem?, sentAway, addresses[] }` | SYN-012 |
| `shop_make_main` / `shop_leave` | DeviceLink (owner) | `() → ()`; then the app starts again. Leaving keeps everything | SYN-012 |
| `shop_invite` / `shop_take_back` / `shop_send_away` | DeviceLink (owner), on the main till | `→ { code, scan, until }`; `() → ()`; `{ deviceId } → status` | SYN-012 |
| `shop_join` | DeviceLink (owner); anyone where no shop is set up | `{ code }`, typed or scanned `→ { shop, registerCode, again }`; then the app starts again. `SYNC_OFFLINE`: no main till found; `AUTH_CREDENTIALS_INVALID`: the code; `SYNC_JOIN_NOT_ALLOWED`: own sales or products; `SYNC_REGISTER_IN_USE`: a copy of a till that is there | SYN-012, SYN-013 |
| `sync_conflicts_list` / `sync_conflict_resolve` | ConflictResolve | `{ conflictId, choice: per-field 'local'\|'server'\|value } → ()` | E18-T02 |
| `sync_repair_queue` / `sync_repair_action` | SyncManage | | E17-T09 |
| `backup_now` / `backup_list` / `backup_restore` | SettingsEdit (owner) | `backup_restore { backupId, confirmLoss, recoveryKey? }`: the key only for a backup from before a new one (`oldKey`) | E19-T03, BAK-008 |
| `security_recovery_key` / `security_key_sheet_print` | SettingsEdit (owner) | `→ { groups[8], number, text, ask[2] }`; `{ words: { title, about, steps[] } } → Printed`, `DEVICE_UNAVAILABLE` without a real printer | BAK-007 |
| `security_recovery_key_confirmed` | SettingsEdit (owner) | `{ parts: [{ group, typed }] } → BackupStatus`; two groups or more, a wrong one is in `details.value` | BAK-007 |
| `security_recovery_key_change` | SettingsEdit (owner), with their PIN once more | `{ pin }`; then the app starts again | BAK-008 |
| `backup_add_folder` / `backup_add_drive` / `backup_remove_place` / `backup_copy_now` / `backup_check_place` | SettingsEdit (owner) | `{ driveId }` or `{ placeId } → BackupStatus` with `places[]`, `drives[]`, `safeAt?`, `daysWithout?`; the check answers whether the copy is whole | BAK-004, BAK-005 |
| `backup_drive_sign_in` / `backup_drive_signed_in` | SettingsEdit (owner) | `{ company: google \| microsoft, placeId? } → { company, page, userCode, minutes }`; `→ waiting \| declined \| expired \| done`, asked again while it waits | BAK-011 |
| `backup_remind_after` / `backup_save_copy` | SettingsEdit (owner) | `{ days }`; `{ backupId? } → name?` | BAK-005, BAK-006 |
| `recover_ways` / `recover_look_here` / `recover_choose_folder` / `recover_choose_file` | nobody signed in; only where no shop is set up or the data is damaged | `→ { possible, here, cloud }`; `→ [{ id, createdAt, sizeKb, sales? }]` | BAK-002 |
| `recover_drive_sign_in` / `recover_drive_signed_in` | the same | `{ company }`; `→ { answer, found[] }` | BAK-011 |
| `recover_check` / `recover_here` | the same, with the recovery key unless the device has it | `{ backupId, recoveryKey?, shopCode? } → { business, register, code, sales, lastReceipt?, lastSaleAt?, needsCloud, part }`; then the app starts again as that till. `shopCode`: from the main till, for one that had joined it | BAK-002, SYN-013 |
| `repair_offer` / `repair_check` / `repair` | the data is damaged; `repair` with the PIN of an owner in the backup | `→ { till, salesSince, whole }`; `{ backupId, recoveryKey?, pin } → { salesBack, whole }` | BAK-003 |
| `shop_setup_save` | SettingsEdit (owner) | `{ costs } → { path, fileName, products, photos } \| null`: Rust asks where to save (ZIP) and writes how the shop is set up, for another shop ([setup-file.md](../setup-file.md), ADR-044). `costs`: with what the goods cost. Audited `data.setup_saved` |
| `shop_setup_open` / `shop_setup_forget` | nobody signed in; only where no shop is set up | `→ { answer: ready\|notOurs\|newer\|damaged\|tooLarge, shop } \| null`: Rust asks for the file, reads and checks all of it and keeps it for `setup_create_workspace` with `fromSetupFile`; `forget` lets go of it |
| `data_export_full` | SettingsEdit (owner) | `{ password? } → { path, fileName, tables, rows } \| null`: Rust asks where to save (ZIP) and writes every table as CSV plus `manifest.json` (`docs/export-format.md`); no PIN hashes; audited `data.exported` (null: cancelled) | E19-T04 |
| `diagnostics_export` | session | `{} → { path, fileName, files, integrityOk, stockDrift } \| null`: Rust asks where to save the ZIP (null: cancelled) | E19-T07 |
| `dev_scanner_*`, `dev_printer_*`, `dev_payment_*`, `dev_network_*` | DevtoolsUse (debug builds) | Scenario controls | E07-T03, E13-T06, E10-T02, E17-T10 |

## 2. Error model

```rust
// The till's operations
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    pub correlation_id: String, // the same as in the log
    pub details: Option<Box<ErrorDetails>>,
}
```

```json
// REST: RFC 9457 problem+json
{ "type": "https://errors.sale-os.dev/SYNC_OUT_OF_ORDER", "title": "Event out of order", "status": 409,
  "code": "SYNC_OUT_OF_ORDER", "detail": "Expected local_sequence 41, got 43", "expected": 41 }
```

`message` is for logs. The UI maps `code` to localized, actionable copy: what happened, plus
the action available (PRD §5.1).

| Code | Meaning | UI action |
|---|---|---|
| `SESSION_LOCKED` | No unlocked session | Show the lock screen |
| `AUTH_PIN_INVALID` | Wrong PIN (`details.remainingAttempts`) | Retry |
| `AUTH_LOCKED_OUT` | Throttled (`details.retryAt`) | Countdown |
| `AUTH_CARD_UNKNOWN` | A staff card nobody active has | Use the PIN |
| `PERMISSION_DENIED` | The role lacks the permission | Explain; offer manager sign-in |
| `APPROVAL_REQUIRED` | Approval needed (`details.permission`, `details.scope`) | Open the `ApprovalDialog` |
| `APPROVAL_INVALID` | Token expired, already used, or out of scope | Re-request |
| `VALIDATION_FAILED` | Field errors (`details.fields`) | Inline errors |
| `CATALOG_DUPLICATE_BARCODE` | `details.owner` | Link to the owning product |
| `CATALOG_DUPLICATE_SKU` | | |
| `CATALOG_NOT_FOUND` | | |
| `SCAN_NOT_FOUND` | Unknown code (BAR-006) | Search / create product (if permitted) |
| `SCAN_INVALID` | Malformed input | Re-scan |
| `CART_REVISION_MISMATCH` | The UI is stale | Refresh the cart and show it again |
| `CART_EMPTY` | | |
| `CART_HAS_PAYMENTS` | Clear, void or park while money is recorded for the cart | Finish the sale, or remove the payment |
| `PRICING_DISCOUNT_EXCEEDS` | | |
| `TENDER_INSUFFICIENT` | `details.remaining` | |
| `TENDER_CHANGE_FROM_NON_CASH` | | |
| `TENDER_OVERPAY_NON_CASH` | | |
| `STOCK_NEGATIVE_BLOCKED` | Policy is Block (`details.variants`) | |
| `RETURN_QTY_EXCEEDS` | `details.available` | |
| `RETURN_REFUND_MISMATCH` | | |
| `CASH_NOT_IN_DRAWER` | | |
| `CASH_SESSION_REQUIRED` | Sale attempted without an open session (if the setting is on) | Open a session |
| `CASH_SESSION_ALREADY_OPEN` | | |
| `PRINT_ADAPTER_UNAVAILABLE` | | Offer PDF instead |
| `PRINT_UNKNOWN_OUTCOME` | | Ask: printed or not? Explicit reprint |
| `STORE_BUSY` | Retryable | Automatic retry ×3, then show |
| `STORE_IO` | Disk or permission error | Diagnostics; the sale is NOT saved |
| `STORE_CORRUPT` | Integrity failure | Stop and guide to restore |
| `STORE_SCHEMA_TOO_NEW` | The database was written by a newer app version (downgrade guard, E02-T02) | Update the app. The file is not modified. |
| `SYNC_NOT_LINKED` | | Link wizard |
| `SYNC_DEVICE_REVOKED` | | Contact owner; local-only mode |
| `SYNC_UPGRADE_REQUIRED` | `details.minVersion` | Update prompt |
| `SYNC_OUT_OF_ORDER` | Server answer (REST only) | Automatic resend |
| `CONFLICT_VERSION` | Master data conflict | Conflict UI |
| `INTERNAL` | A bug | Diagnostics bundle |

## 3. Cloud REST API v1

- Base URL: `https://api.<domain>/v1`. TLS only, HSTS.
- Authentication:
  - The device uses a Bearer access JWT (ADR-013).
  - The owner uses a Bearer user JWT, only for `/auth/*`, `/businesses`, `/devices/register`
    and `/devices/*/revoke`.
- The tenant always comes from the token claims. **No `business_id` in a request body is
  trusted** (PRD §10.2).
- Every request is validated against `X-App-Version`. The server answers `426` with
  `SYNC_UPGRADE_REQUIRED` when the version is below the policy minimum (E19-T09).

| Method & path | Auth | Request → Response | Notes |
|---|---|---|---|
| `GET /v1/health` | none | `→ { status, version }` | |
| `GET /v1/version-policy` | none | `→ { minSupported, latest, updateUrl }` | |
| `POST /v1/auth/signup` | none | `{ email, password } → { accountId }` | Rate-limited |
| `POST /v1/auth/login` | none | `{ email, password } → { userAccessToken, expiresIn }` | |
| `POST /v1/businesses` | user | `{ businessId, name, countryCode, timezone, currencyCode, currencyExponent, pricesIncludeTax } → 201 BusinessDto` | Client-generated ID. Idempotent when the same owner sends the same ID. `409` when another account owns that ID. |
| `GET /v1/businesses` | user | `→ [BusinessDto]` | For the "join existing" path (D-10) |
| `POST /v1/devices/register` | user | `{ businessId, registerId, registerName, registerCode, locationId, locationName, installationId, appVersion, osInfo, replaceExisting } → { deviceId, accessToken, refreshToken, expiresIn }` | The user must be an owner of the business (else `404 NOT_FOUND`, the same as no such business). Creates the location and register if missing. A device already active on the register: `409 SYNC_REGISTER_IN_USE` unless `replaceExisting` (the owner confirmed), which revokes it. |
| `POST /v1/auth/device/refresh` | refresh token | `{ refreshToken } → { accessToken, refreshToken, expiresIn }` | Rotation. Reuse ⇒ the device is revoked (`401 SYNC_DEVICE_REVOKED`). |
| `POST /v1/devices/{deviceId}/revoke` | user | `→ 204` | |
| `GET /v1/devices` | user | `→ [DeviceDto]` | |
| `GET /v1/sync/bootstrap?page=` | device | `→ { snapshotCursor, entities:{ business, locations, registers, settings, staff, taxRates, taxCategories, categories, products }, nextPage?, stock? }` | Paged by about 2,000 aggregates. `snapshotCursor` is the change_log position taken at the start of the snapshot. `stock` is on the first page: all there is at exactly that position, with the asking register's events up to `ackSequence` in it (SYN-013). |
| `GET /v1/sync/changes?cursor=&limit=` | device | `→ { changes:[Change], nextCursor, hasMore }` | `Change = { serverSeq, aggregateType, aggregateId, version?, kind, originRegisterId?, snapshot }` |
| `POST /v1/sync/events` | device | `PushRequest → PushResponse` (see below) | Up to 200 events or 2 MB per request |
| `GET /v1/sync/ack` | device | `→ { registerId, ackSequence, serverTime }` | `registerId` comes from the token. The query parameter in the PRD is dropped as redundant. |
| `GET /v1/catalog/products?businessId=&query=&page=&pageSize=` | user | `→ { items:[{ productId, version, product }], page, pageSize, total }` | Admin read-only in the MVP. Archived products included; `query` matches part of a name or SKU, or a whole barcode. `404` for a business the account does not belong to (E16-T06) |
| `GET /v1/stock/below-zero?businessId=` | user | `→ { items:[{ locationId, variantId, onHandMilli, product?, since?, registerCode? }] }` | What is below zero now, the furthest first, at most 200 |
| `POST /v1/catalog/products` | user | `{ product, expectedVersion } → ProductDto \| 409 CONFLICT_VERSION` | Present in the PRD. Implemented through the same applier as device events (origin = cloud). P1 UI. |
| `GET /v1/reports/sales?from=&to=&groupBy=day\|register\|tender` | user or device | `→ { groupBy, from, to, currencyCode, currencyExponent, rows, asOf, completeness:{ registers:[{ registerId, code, name, lastAckAt, pendingKnown, current }] } }` (device: its own business; user: `businessId` required, member only, else 404) | `completeness` drives the "fully synchronized vs last-synced" label (PRD §15). `current`: heard from within 5 min with nothing unsent, from the `unsent` count each register sends with `GET /v1/sync/changes` (E14-T05) |

**As built (E17-T07):**
- **`Change`** also carries `eventType` and `schemaVersion`; `snapshot` is that event's payload.
- **Bootstrap** answers `{ snapshotCursor, entities: [{ aggregateType, aggregateId, eventType, schemaVersion, version, snapshot }], nextPage? }`: one ordered list instead of a map per type. References come first (business, locations, registers, tax rates and categories, categories, settings, staff, products), and the page size is 2,000 by default.
- **Cursors and tokens:** the cursor is `v1:<serverSeq>`. Page tokens are opaque, and a bad one gets `422`.

### Push contract

**As built (E17-T04):** `ackSequence` is read after the batch, so it is always a committed
position. A `duplicate` repeats the first outcome's fields and adds `originalStatus`
(`applied`, `conflict` or `rejected`). `rejected: EVENT_VERSION_UNSUPPORTED` and
`rejected: EVENT_ID_REUSED` are neither recorded nor acknowledged, and stop the batch; every
other rejection is recorded and acknowledged. Result codes are listed in `pos_sync::codes`.

```json
// POST /v1/sync/events
{
  "registerId": "0190f0c2-…",          // must equal token claim, else 403
  "events": [
    {
      "eventId": "0190f0d9-…",
      "businessId": "…", "locationId": "…", "registerId": "…",
      "localSequence": 41,
      "eventType": "sale.completed",
      "schemaVersion": 1,
      "aggregateType": "sale", "aggregateId": "…",
      "baseVersion": null,
      "occurredAt": "2026-11-05T09:14:03.120Z",
      "payload": { … }
    }
  ]
}
// 200
{
  "ackSequence": 41,
  "serverTime": "2026-11-05T09:20:00.004Z",
  "results": [
    { "eventId": "…", "localSequence": 41, "status": "applied", "serverSeq": 99812 },
    // status ∈ applied | duplicate | conflict | rejected | out_of_order
    // conflict: { serverVersion, serverSnapshot, reason }   rejected: { code, detail }
  ]
}
```

## 4. Sync event catalogue (`pos-sync::events`)

### Envelope (all events)

`eventId, businessId, locationId, registerId, localSequence, eventType, schemaVersion,
aggregateType, aggregateId, baseVersion?, occurredAt, payload` (PRD §11.3).

**As built (E17-T01):** the envelope, the push request and response, and every payload are
typed in `pos-sync` (`envelope`, `events`). Their JSON Schemas are generated into
`contracts/events/current/` (`cargo xtask gen-schemas`); the last released set is in
`contracts/events/released/`, and `cargo xtask schema-compat` (CI) fails on a breaking change
made without a new `schemaVersion` (a field removed or newly required, a type or an enum's
values changed). `occurredAt` is RFC 3339 UTC with milliseconds. Inside payloads, amounts are
integer minor units, quantities milli-units, rates ppm and timestamps epoch milliseconds.
Field names are camelCase, except these nested names that are snake_case in v1:
`taxLines[].tax_rate_id` / `taxBreakdown[].tax_rate_id`, `tenders[].external_reference`
(and refunds), `discount.authorized_by`, and the stock-movement `source` (`type`,
`sale_id`, `line_id`, `return_id`, `document_id`). A result status `transient` (with `code`,
e.g. `ORIGINAL_SALE_PENDING`) is added beside the five listed below.

### Versioning rules (E17-T01)

- **Adding** an optional payload field is a minor change. The schema version stays the same,
  and older servers ignore the field.
- **Removing or renaming** a field, or changing its meaning, creates a new `schemaVersion`.
  The server keeps appliers for the previous version, or an upcaster, for at least 2 app
  releases.
- If the server receives a `schemaVersion` above what it supports, it answers `rejected` with
  `EVENT_VERSION_UNSUPPORTED`. The client then shows "update the server/app" guidance and
  **keeps the event**. Unknown versions are never silently dropped.

### Master-data events (versioned aggregates, ADR-011)

| Event type | Aggregate | Payload (summary) |
|---|---|---|
| `business.updated` v1 | business | Full profile snapshot |
| `location.upserted` v1 | location | Snapshot |
| `register.upserted` v1 | register | Snapshot |
| `setting.updated` v1 | setting (key) | `{ key, value }` |
| `staff.upserted` v1 | staff_user | `{ userId, displayName, role, pinHash, status }` |
| `tax_rate.upserted` v1 | tax_rate | Snapshot |
| `tax_category.upserted` v1 | tax_category | Snapshot including `rateIds` |
| `category.upserted` v1 | category | Snapshot |
| `product.upserted` v1 | product | Full aggregate: product, variants[], barcodes[], status. An archive is an upsert with `status = archived`. |
| `deal.upserted` v1 | deal | Name, offer (`for_price`, `buy_get` or `set`), products, first and last day, `active`. A deal that is switched off is an upsert with `active = false`. |

### Fact events (immutable, never conflict; validated, may be `rejected`)

| Event type | Payload (summary) |
|---|---|
| `sale.completed` v1 | The whole sale snapshot: header, lines (with snapshots and tax lines), tenders, stock movements, receipt number, mode. Since 2026-12-31 also, where there are any: a line's `note` and `extraOf`, and the `order` (number, table, takeaway) of a restaurant (ADR-035). **Self-contained.** The server never looks up current prices (PRD §8.3). |
| `tender.status_changed` v1 | `{ tenderId, saleId, from, to, source, detail }` |
| `return.completed` v1 | Return header, lines, refunds, stock movements, original sale ID |
| `inventory.document_posted` v1 | Document header and movements |
| `cash_session.opened` v1 / `cash_session.closed` v1 | Session fields |
| `sale.payment_corrected` v1 | A payment of a finished sale that was of another kind: from, to, the whole amount, reference, who, approver. Aggregate: its sale |
| `tax_invoice.issued` v1 | The invoice (buyer's TIN, name, address, who, when), its number, value of supply, VAT and total, and the whole document as printed. Checked against its sale. Aggregate: its sale |
| `cash_session.movement` v1 | Cash to the safe, in or out: kind, amount, reason, who, approver. Aggregate: its session |
| `audit.recorded` v1 | Standalone audit entries that are not embedded in another fact (login failures, lockouts, approvals, reprints, voids, exports) |

Server-side validation for facts (they are `rejected` if any check fails):

- The schema validates.
- The referenced register and location belong to the principal.
- `verify_snapshot` totals match.
- Quantities are positive.
- Tender sum = total.
- For returns: the original sale exists, or is pending from the same register (if it is
  missing, the server answers `transient: ORIGINAL_SALE_PENDING`). Over-return across
  registers is **accepted and flagged**, not rejected. It is a business fact that already
  happened.

## 5. Audit actions (catalogue, E15-T01)

```text
auth.login, auth.login_failed, auth.locked_out, auth.logout, auth.session_locked, auth.approval_granted,
staff.created, staff.updated, staff.deactivated, staff.reactivated, staff.pin_reset, staff.card_given, staff.card_removed,
settings.updated, settings.display_pictures, business.created, business.updated, location.upserted, register.updated, mode.changed,
catalog.product_created, catalog.product_updated, catalog.barcode_added, catalog.product_archived, catalog.product_photo, catalog.import_committed, catalog.category_saved, catalog.deal_saved,
tax.config_updated,
cart.cleared, cart.voided, cart.parked, cart.resumed, cart.parked_discarded, cart.price_overridden, cart.discount_applied, cart.wholesale_set, cart.service_charge_set, cart.payments_recorded, cart.recovered, cart.recovery_discarded, cart.split, cart.bill_printed, kitchen.cancelled,
sale.completed, tender.recorded_external, tender.status_changed,
return.completed, refund.recorded, tax_invoice.issued,
inventory.opening_posted, inventory.receipt_posted, inventory.adjustment_posted, inventory.write_off_posted, inventory.negative_flagged, inventory.projection_rebuilt,
receipt.reprinted, receipt.exported_pdf, print.unknown_resolved,
device.saved, device.removed, device.test_printed, device.test_displayed, device.test_weighed, cash_drawer.opened,
sale.payment_corrected, cash_session.opened, cash_session.closed, cash_session.dropped, cash_session.paid_in, cash_session.paid_out,
report.exported, data.exported, data.setup_saved, backup.created, backup.copied, backup.restored, backup.event_restored, security.recovery_key_viewed, security.recovery_key_printed, security.recovery_key_changed,
sync.linked, sync.device_revoked, sync.conflict_resolved, sync.event_rejected
```
