//! Read ports implemented by `pos-local-db` (docs/backlog/06 §9).

use crate::records::{StaffRecord, ThrottleRecord};
use pos_domain::UserId;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct QueryError(pub String);

impl From<QueryError> for crate::context::AppError {
    fn from(e: QueryError) -> Self {
        crate::context::AppError::Query(e.0)
    }
}

#[async_trait::async_trait]
pub trait StaffQueries: Send + Sync {
    async fn staff(&self, user_id: UserId) -> Result<Option<StaffRecord>, QueryError>;
    /// Active staff, owners first, then by name.
    async fn active_staff(&self) -> Result<Vec<StaffRecord>, QueryError>;
    /// Everyone, including deactivated staff, active first, for staff management.
    async fn all_staff(&self) -> Result<Vec<StaffRecord>, QueryError>;
    async fn throttle(&self, user_id: UserId) -> Result<Option<ThrottleRecord>, QueryError>;
}

#[async_trait::async_trait]
pub trait SetupQueries: Send + Sync {
    /// `None` until setup has completed on this installation.
    async fn device_identity(&self) -> Result<Option<crate::records::DeviceIdentity>, QueryError>;
    /// The register this installation is bound to, `None` before setup.
    async fn register_context(&self) -> Result<Option<crate::context::RegisterContext>, QueryError>;
    /// What the shell shows before sign-in (`app_bootstrap_state`), `None` before setup.
    async fn workspace_summary(&self) -> Result<Option<WorkspaceSummary>, QueryError>;
    /// `cash.require_session_for_sale` (default true). Applies to live mode only: practice
    /// (sandbox) sales never need a drawer session.
    async fn cash_session_required(&self) -> Result<bool, QueryError>;
    /// `cash.blind_count` (default true): nobody sees the expected cash of an open drawer.
    async fn blind_count(&self) -> Result<bool, QueryError>;
    /// `payments.cashier_external_tender` (default true): may a cashier record card,
    /// transfer, QR and other external payments.
    async fn cashier_external_tender(&self) -> Result<bool, QueryError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub business_name: String,
    pub register_name: String,
    pub register_code: String,
    pub currency_code: String,
    /// Minor-unit digits of the currency (ISO 4217), for parsing typed prices.
    pub currency_exponent: u8,
    /// IANA name of the shop's time zone.
    pub timezone: String,
    /// ISO 3166-1 alpha-2.
    pub country_code: String,
    pub mode: crate::records::RegisterMode,
    /// `business.kind`.
    pub shop_kind: String,
    pub brand: Brand,
}

/// How the shop presents itself, before anyone has signed in and on its customer's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brand {
    /// `brand.colour`.
    pub colour: String,
    /// `display.greeting`.
    pub greeting: Vec<String>,
    /// `display.idle`.
    pub idle: String,
    pub has_logo: bool,
}

/// A tax category with its active rates, for the product editor (`tax_list`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaxCategorySummary {
    pub tax_category_id: pos_domain::TaxCategoryId,
    pub name: String,
    pub is_default: bool,
    /// `(name, rate)` of the linked active rates, by name.
    pub rates: Vec<(String, pos_domain::RatePpm)>,
}

/// A sellable variant found by barcode, SKU or search (BAR-004, POS-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogHit {
    pub product_id: pos_domain::ProductId,
    pub variant_id: pos_domain::VariantId,
    pub name: String,
    pub label: String,
    pub sku: Option<String>,
    pub price: pos_domain::Money,
    pub unit: pos_domain::catalog::Unit,
    pub track_stock: bool,
    /// Quantity one scan adds: the pack quantity for a pack barcode, else the scan unit.
    pub scan_qty: pos_domain::Quantity,
    pub shelf: Option<String>,
    pub matched_by: MatchedBy,
    pub look: pos_domain::catalog::Look,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MatchedBy {
    Barcode,
    Sku,
    Search,
    /// Nothing holds what was typed; this is called something like it (CAT-012).
    Similar,
}

#[async_trait::async_trait]
pub trait CatalogQueries: Send + Sync {
    /// `catalog.default_unit` and `catalog.default_track_stock`: what a new product starts as.
    async fn new_product_defaults(&self) -> Result<NewProductDefaults, QueryError>;
    async fn product(
        &self,
        id: pos_domain::ProductId,
    ) -> Result<Option<pos_domain::catalog::Product>, QueryError>;
    /// Owner of an active barcode (canonical value), if any.
    async fn barcode_owner(&self, value: &str) -> Result<Option<pos_domain::ProductId>, QueryError>;
    /// Owner of an active SKU (case-insensitive), if any.
    async fn sku_owner(&self, sku: &str) -> Result<Option<pos_domain::ProductId>, QueryError>;
    /// Barcode first, then SKU (`catalog_lookup_code`). Active products only.
    async fn lookup_code(&self, raw: &str) -> Result<Option<CatalogHit>, QueryError>;
    /// The first of these canonical barcode values that an active product carries, with its
    /// position in `values` (E21-T01: scan decoding candidates, most specific first).
    async fn lookup_barcodes(&self, values: &[String]) -> Result<Option<(usize, CatalogHit)>, QueryError>;
    /// Name / SKU / barcode search with prefix matching, best matches first.
    async fn search(&self, query: &str, limit: u32) -> Result<Vec<CatalogHit>, QueryError>;
    /// Active tax categories, default first, then by name.
    async fn tax_categories(&self) -> Result<Vec<TaxCategorySummary>, QueryError>;
    /// One page of the product list (E06-T06a), by name.
    async fn list_products(
        &self,
        filter: &ProductFilter,
        offset: u32,
        limit: u32,
    ) -> Result<ProductPage, QueryError>;
    /// One page of the items beside the bill (POS-002): active products on that shelf, by name
    /// (quick items in their own order), each with its active variants.
    async fn shelf(&self, on: Shelf, offset: u32, limit: u32) -> Result<ShelfPage, QueryError>;
    /// The quick items as they stand beside the bill, and the version of the stored order
    /// (0: never stored, they stand by name).
    async fn quick_order(&self) -> Result<(Vec<pos_domain::ProductId>, u64), QueryError>;
    /// This till's photo of a product (a small square JPEG), if it has one.
    async fn product_photo(&self, id: pos_domain::ProductId) -> Result<Option<Vec<u8>>, QueryError>;
}

/// What the items beside the bill show.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Shelf {
    /// Products marked as quick items.
    #[default]
    Quick,
    All,
    /// A category and everything below it.
    Category(pos_domain::CategoryId),
}

/// A page of products to pick from, with the shelves to choose between.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShelfPage {
    /// Top-level categories with something to sell in them.
    pub categories: Vec<ShelfCategory>,
    /// How many products are marked as quick items.
    pub quick: u32,
    /// How many products there are to sell, on every shelf together.
    pub all: u32,
    /// Products on this shelf, all pages.
    pub total: u32,
    pub products: Vec<ShelfProduct>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfCategory {
    pub category_id: pos_domain::CategoryId,
    pub name: String,
    pub look: pos_domain::catalog::Look,
    /// How many products are in it and below it.
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfProduct {
    pub product_id: pos_domain::ProductId,
    pub name: String,
    pub look: pos_domain::catalog::Look,
    /// At least one; more than one opens the variant picker.
    pub variants: Vec<CatalogHit>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProductStatusFilter {
    #[default]
    Active,
    Archived,
    All,
}

/// Product list filters. Empty `query` matches everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProductFilter {
    /// Name, SKU or barcode (the search index).
    pub query: String,
    pub status: ProductStatusFilter,
    /// `Some(true)`: only products with a stock-tracked variant.
    pub track_stock: Option<bool>,
    pub category_id: Option<pos_domain::CategoryId>,
    /// Only products with a tracked variant that needs restocking: at or below its low-stock
    /// threshold, or below zero (the stock report's "Low" and "Negative").
    pub low_stock: bool,
}

/// What a new product starts as (settings `catalog.default_unit`, `catalog.default_track_stock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewProductDefaults {
    pub unit: pos_domain::catalog::Unit,
    pub track_stock: bool,
}

impl Default for NewProductDefaults {
    fn default() -> Self {
        Self {
            unit: pos_domain::catalog::Unit::Ea,
            track_stock: true,
        }
    }
}

/// A product list row: one per product, summarising its active variants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductRow {
    pub product_id: pos_domain::ProductId,
    pub name: String,
    pub archived: bool,
    pub version: u64,
    pub variant_count: u32,
    /// The default variant's SKU.
    pub sku: Option<String>,
    pub price_min: pos_domain::Money,
    pub price_max: pos_domain::Money,
    pub barcode_count: u32,
    pub track_stock: bool,
    pub quick_select: bool,
    /// Sellable stock on hand across the product's tracked variants (E11-T04); `None` when
    /// none of them tracks stock.
    pub on_hand: Option<pos_domain::Quantity>,
    /// Some tracked variant is below zero (INV-008): shown as a red "Negative stock" flag.
    pub negative_stock: bool,
    /// Some tracked variant is at or below its low-stock threshold (and not below zero).
    pub low_stock: bool,
    /// An edit here conflicts with the cloud's version (E18): the local values are used
    /// until it is resolved.
    pub sync_conflict: bool,
    pub look: pos_domain::catalog::Look,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductPage {
    pub rows: Vec<ProductRow>,
    /// Rows matching the filter, across all pages.
    pub total: u32,
}

/// A cart line as stored: the variant is re-read from the catalogue on load, so a recovered
/// cart is priced against the current catalogue (POS-011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCartLine {
    pub line_id: pos_domain::CartLineId,
    pub variant_id: pos_domain::VariantId,
    pub quantity: pos_domain::Quantity,
    pub price_override: Option<pos_domain::Money>,
    pub line_discount: Option<pos_domain::pricing::Discount>,
    pub added_via: pos_domain::cart::AddVia,
    /// BAR-009: set by a scale label.
    pub label: Option<pos_domain::cart::CartLabel>,
    pub note: Option<String>,
    pub extra_of: Option<pos_domain::CartLineId>,
    /// The catalogue price when the line was last saved (E09-T02); `None` before 0019.
    pub price_seen: Option<pos_domain::Money>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCart {
    pub cart_id: pos_domain::CartId,
    pub revision: u64,
    pub opened_by: pos_domain::UserId,
    pub order_discount: Option<pos_domain::pricing::Discount>,
    pub wholesale: bool,
    pub no_service_charge: bool,
    pub payments: Vec<pos_domain::cart::RecordedPayment>,
    pub order: pos_domain::order::Order,
    pub lines: Vec<StoredCartLine>,
}

/// A parked cart with who parked it, when, and the label they gave (POS-012).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedCart {
    pub cart: StoredCart,
    pub label: Option<String>,
    /// When its first item was put on it.
    pub opened_at: pos_domain::Timestamp,
    pub parked_at: pos_domain::Timestamp,
    pub parked_by: pos_domain::UserId,
    pub parked_by_name: String,
}

/// How this business prices (from `businesses`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingSettings {
    pub tax_mode: pos_domain::pricing::TaxMode,
    pub currency: pos_domain::Currency,
    pub timezone: String,
    /// `discount.cashier_max_ppm`: above this, a discount needs `DiscountAboveThreshold`
    /// (E08-T02). Default 10%.
    pub discount_limit_ppm: u32,
    /// `charges.service_ppm` and `charges.levy_ppm`.
    pub charges: pos_domain::pricing::Charges,
    /// `charges.service_change` and `charges.levy_change`.
    pub charge_changes: pos_domain::pricing::ChargeChanges,
    /// `cash.rounding_increment`; `None`: cash is not rounded.
    pub cash_rounding: Option<pos_domain::Money>,
    /// `discount.below_cost_needs_manager`.
    pub below_cost_needs_manager: bool,
    /// `prices.wholesale_needs_manager`.
    pub wholesale_needs_manager: bool,
    /// Every deal that is switched on, of any day.
    pub deals: Vec<pos_domain::deals::Deal>,
}

impl PricingSettings {
    /// How a payment is settled: the tax mode and what cash is rounded to.
    pub fn policy(&self) -> pos_domain::pricing::PricingPolicy {
        let mut policy = pos_domain::pricing::PricingPolicy::new(self.tax_mode);
        policy.cash_rounding_increment = self.cash_rounding;
        policy
    }

    /// How `cart` is priced on `day`: with the shop's charges, and the deals of that day unless it
    /// is sold at wholesale prices.
    pub fn policy_for(
        &self,
        cart: &pos_domain::cart::Cart,
        day: pos_domain::BusinessDate,
    ) -> pos_domain::pricing::PricingPolicy {
        let mut policy = self.policy();
        policy.charges = self.charges.on(day, &self.charge_changes);
        if cart.no_service_charge {
            policy.charges.service = pos_domain::RatePpm::ZERO;
        }
        if !cart.wholesale {
            policy.deals = self.deals.iter().filter(|d| d.holds(day)).cloned().collect();
        }
        policy
    }
}

#[async_trait::async_trait]
pub trait CartQueries: Send + Sync {
    /// The register's open cart, if any (at most one, enforced by a unique index).
    async fn open_cart(&self, register: pos_domain::RegisterId) -> Result<Option<StoredCart>, QueryError>;
    /// The register's parked carts, oldest first (POS-012).
    async fn parked_carts(&self, register: pos_domain::RegisterId) -> Result<Vec<ParkedCart>, QueryError>;
    /// The sale a cart was completed as, if it was: its `sale.completed` payload, its receipt
    /// number and that event's place in the outbox.
    async fn sale_of_cart(
        &self,
        cart: pos_domain::CartId,
    ) -> Result<Option<(serde_json::Value, String, u64)>, QueryError>;
    /// A variant ready for the cart, with its tax rates resolved for `date`. Returned even
    /// if since archived, so a recovered cart can still show (and remove) it.
    async fn sellable(
        &self,
        variant: pos_domain::VariantId,
        date: pos_domain::BusinessDate,
    ) -> Result<Option<pos_domain::cart::SellableVariant>, QueryError>;
    /// What a bill is priced by, every deal included: where only the day is needed, ask for the
    /// [`Self::timezone`].
    async fn pricing_settings(&self) -> Result<PricingSettings, QueryError>;
    async fn timezone(&self) -> Result<String, QueryError>;
    /// `scanner.variable_measure_rules`: the shop's scale/price label rules, one per line.
    async fn scan_rules(&self) -> Result<Vec<String>, QueryError>;
}

/// Stock reads for selling (E11-T04).
#[async_trait::async_trait]
pub trait StockQueries: Send + Sync {
    /// `inventory.allow_negative`: true (the default) sells anyway and flags it.
    async fn negative_stock_policy(&self) -> Result<pos_domain::inventory::NegativeStockPolicy, QueryError>;
    /// Sellable on-hand quantity per variant at `location` (missing = never moved = 0).
    async fn on_hand(
        &self,
        location: pos_domain::LocationId,
        variants: &[pos_domain::VariantId],
    ) -> Result<std::collections::BTreeMap<pos_domain::VariantId, pos_domain::Quantity>, QueryError>;
    /// The movements of one variant, newest first (E11-T05).
    /// Who goods came from, the latest first: at most `limit`.
    async fn suppliers(&self, limit: u32) -> Result<Vec<String>, QueryError>;
    async fn stock_history(
        &self,
        variant: pos_domain::VariantId,
        limit: u32,
    ) -> Result<Vec<crate::records::StockHistoryRow>, QueryError>;
    /// One posted stock document with its movements; `None` if there is no such document.
    async fn stock_document(
        &self,
        document: pos_domain::InventoryDocumentId,
    ) -> Result<Option<crate::records::StockDocumentView>, QueryError>;
    /// Every balance that differs from the sum of its movements (E11-T06 verify).
    async fn stock_drift(&self) -> Result<Vec<crate::records::StockDrift>, QueryError>;
    /// Damaged on-hand quantity per variant at `location` (what a write-off can take).
    async fn damaged_on_hand(
        &self,
        location: pos_domain::LocationId,
        variants: &[pos_domain::VariantId],
    ) -> Result<std::collections::BTreeMap<pos_domain::VariantId, pos_domain::Quantity>, QueryError>;
}

pub use pos_receipts::Names;

/// What a receipt says about the shop, the till and who served (E13-T02).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptInfo {
    pub business_name: String,
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    /// `None` while the business is not registered for VAT (`tax.registered` off).
    pub tax_registration_no: Option<String>,
    /// `tax.registered`: the business charges VAT and may issue tax invoices (D-02).
    pub tax_registered: bool,
    /// `receipt.header_lines` / `receipt.footer_lines` settings.
    pub header_lines: Vec<String>,
    pub footer_lines: Vec<String>,
    /// `receipt.names`: which of a product's two names are printed.
    pub names: Names,
    pub register_name: String,
    pub register_code: String,
    pub cashier_name: String,
    /// `receipt.paper_width_mm`: 58 or 80.
    pub paper_width_mm: u32,
    /// `receipt.auto_print`: print as soon as a sale completes.
    pub auto_print: bool,
}

#[async_trait::async_trait]
pub trait ReceiptQueries: Send + Sync {
    async fn receipt_info(
        &self,
        register: pos_domain::RegisterId,
        cashier: pos_domain::UserId,
    ) -> Result<ReceiptInfo, QueryError>;
    /// The stored document of a sale's receipt, as JSON text.
    async fn sale_receipt(
        &self,
        sale: pos_domain::SaleId,
    ) -> Result<Option<(pos_domain::ReceiptId, String)>, QueryError>;
    /// The stored document of a return's refund receipt, as JSON text.
    async fn return_receipt(
        &self,
        ret: pos_domain::ReturnId,
    ) -> Result<Option<(pos_domain::ReceiptId, String)>, QueryError>;
    /// The stored tax invoice of a sale (D-02), if one was issued: its document as JSON text.
    async fn tax_invoice_receipt(
        &self,
        sale: pos_domain::SaleId,
    ) -> Result<Option<(pos_domain::ReceiptId, String)>, QueryError>;
    /// The most recent sale on this register, for "last receipt".
    async fn last_sale(
        &self,
        register: pos_domain::RegisterId,
    ) -> Result<Option<pos_domain::SaleId>, QueryError>;
}

/// Print queue reads (E13-T06).
#[async_trait::async_trait]
pub trait PrintQueries: Send + Sync {
    async fn print_job(
        &self,
        job: pos_domain::PrintJobId,
    ) -> Result<Option<crate::records::PrintJobRecord>, QueryError>;
    /// Jobs for a receipt, oldest first.
    async fn receipt_jobs(
        &self,
        receipt: pos_domain::ReceiptId,
    ) -> Result<Vec<crate::records::PrintJobRecord>, QueryError>;
    /// Receipts that are not on paper, or nobody knows, as their newest job left them, made since
    /// `since`, oldest first.
    async fn open_receipts(
        &self,
        since: pos_domain::Timestamp,
    ) -> Result<Vec<crate::printing::WaitingReceipt>, QueryError>;
    /// A receipt's stored document (JSON text).
    async fn receipt_document(&self, receipt: pos_domain::ReceiptId) -> Result<Option<String>, QueryError>;
}

/// Reads for returns (E12).
#[async_trait::async_trait]
pub trait ReturnQueries: Send + Sync {
    /// A sale with, per line, what was sold and what has already been returned.
    async fn returnable_sale(
        &self,
        sale: pos_domain::SaleId,
    ) -> Result<Option<pos_domain::returns::ReturnableSale>, QueryError>;
    /// A sale by its receipt number (typed or scanned from the receipt's barcode).
    async fn sale_by_receipt(&self, receipt_number: &str) -> Result<Option<pos_domain::SaleId>, QueryError>;
    /// `returns.cashier_requires_approval` (default true).
    async fn cashier_returns_need_approval(&self) -> Result<bool, QueryError>;
    /// What the register's open drawer should hold; `None`: none is open.
    async fn cash_in_drawer(
        &self,
        register: pos_domain::RegisterId,
    ) -> Result<Option<pos_domain::Money>, QueryError>;
}

/// Sales history filters (E12-T03). Dates are business dates, inclusive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SalesFilter {
    pub from: Option<pos_domain::time::BusinessDate>,
    pub to: Option<pos_domain::time::BusinessDate>,
    /// A full receipt number (any case), or just its digits ("123" finds R01-000123).
    pub receipt: Option<String>,
    pub cashier: Option<pos_domain::UserId>,
    pub tender: Option<pos_domain::settlement::TenderKind>,
}

/// Reads for sales history and sale detail (E12-T03).
#[async_trait::async_trait]
pub trait SalesQueries: Send + Sync {
    /// Newest first, `limit` rows after `after`.
    async fn list_sales(
        &self,
        filter: &SalesFilter,
        after: Option<&crate::records::SalesCursor>,
        limit: u32,
    ) -> Result<crate::records::SalesPage, QueryError>;
    async fn sale_detail(
        &self,
        sale: pos_domain::SaleId,
    ) -> Result<Option<crate::records::SaleDetail>, QueryError>;
}

/// Cash session reads (E15-T02).
#[async_trait::async_trait]
pub trait CashQueries: Send + Sync {
    /// The register's open session, if any.
    async fn open_cash_session(
        &self,
        register: pos_domain::RegisterId,
    ) -> Result<Option<crate::records::CashSessionRecord>, QueryError>;
    async fn cash_session(
        &self,
        id: pos_domain::CashSessionId,
    ) -> Result<Option<crate::records::CashSessionRecord>, QueryError>;
    /// What has been recorded in the session so far (the same reading the close uses).
    async fn cash_session_totals(
        &self,
        id: pos_domain::CashSessionId,
    ) -> Result<pos_domain::cash::SessionTotals, QueryError>;
    /// The register's most recently closed session.
    /// The cash moved in a session without a sale, oldest first, with who did it.
    async fn cash_movements(
        &self,
        id: pos_domain::CashSessionId,
    ) -> Result<Vec<(pos_domain::cash::CashMovement, String)>, QueryError>;
    async fn last_closed_cash_session(
        &self,
        register: pos_domain::RegisterId,
    ) -> Result<Option<pos_domain::CashSessionId>, QueryError>;
    /// The stored Z summary of a closed session.
    async fn cash_session_receipt(
        &self,
        id: pos_domain::CashSessionId,
    ) -> Result<Option<(pos_domain::ReceiptId, String)>, QueryError>;
}
