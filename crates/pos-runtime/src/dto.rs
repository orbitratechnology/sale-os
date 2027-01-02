//! What the user interface gives and gets (docs/backlog/07-contracts.md §1).
//!
//! Money, quantities and times are the domain's own types (ADR-001, ADR-002, ADR-006).

use crate::ApiError;
use pos_application::cart::CartView;
use pos_application::checkout::CompletedSale;
use pos_application::queries::{
    CatalogHit, MatchedBy, ProductFilter, ProductPage, ProductStatusFilter, TaxCategorySummary,
};
use pos_application::records::StaffRecord;
/// A USB scanner found on this computer.
pub use pos_device_hw::HidPosDevice;
use pos_domain::cart::AddVia;
use pos_domain::catalog::{
    Barcode, BarcodeInput, BarcodeQualifier, Glyph, Look, Product, ProductInput, ProductType, Symbology,
    Tint, Unit, Variant, VariantInput,
};
use pos_domain::pricing::{Discount, DiscountValue, TaxLine, TaxMode};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::{
    CartId, CartLineId, CategoryId, ErrorCode, Money, ProductId, Quantity, RatePpm, Role, SaleId,
    TaxCategoryId, Timestamp, UserId, VariantId,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------- wire conversions ----------

fn invalid(what: &str, value: &str) -> ApiError {
    ApiError::coded(
        ErrorCode::ValidationFailed,
        format!("{what}: {value:?} is not valid"),
    )
}

pub fn rate_in(field: &str, ppm: u32) -> Result<RatePpm, ApiError> {
    RatePpm::new(ppm).map_err(|_| invalid(field, &ppm.to_string()))
}

pub fn version_out(v: u64) -> Result<u32, ApiError> {
    u32::try_from(v).map_err(ApiError::internal)
}

// ---------- bootstrap, setup, session ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub setup_complete: bool,
    pub workspace: Option<WorkspaceDto>,
    pub session: Option<SessionDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDto {
    pub business_name: String,
    pub register_name: String,
    pub register_code: String,
    pub currency_code: String,
    /// Minor-unit digits of the currency, for parsing typed prices.
    pub currency_exponent: u8,
    /// IANA name of the shop's time zone: days and times are the shop's, not the computer's.
    pub timezone: String,
    /// ISO 3166-1 alpha-2: what a phone number looks like there.
    pub country_code: String,
    /// `"sandbox"` until the owner goes live (PRD §7.1).
    pub mode: String,
    /// What the shop sells, as in [`PreferencesDto`]: the sign-in shows it.
    pub shop_kind: String,
    pub brand: BrandDto,
}

/// How the shop presents itself: the sign-in and its customer's screen show it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrandDto {
    /// A colour's name, or `#rrggbb`.
    pub colour: String,
    /// What the customer's screen says while nobody is served; empty: a welcome.
    pub greeting: Vec<String>,
    /// What it shows beside that: `products`, `pictures` or `nothing`.
    pub idle: String,
    pub has_logo: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorkspaceInput {
    pub business_name: String,
    /// What the shop sells, which lays out its checkout; `None`: not said.
    #[serde(default)]
    pub shop_kind: Option<String>,
    /// The shop's colour; `None`: not said.
    #[serde(default)]
    pub colour: Option<String>,
    pub legal_name: Option<String>,
    /// Printed on receipts, one line each.
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub prices_include_tax: bool,
    pub location_name: String,
    pub register_name: String,
    pub owner_name: String,
    pub owner_pin: String,
    pub tax_rates: Vec<TaxRateInput>,
    /// With the setup file chosen before: its country, currency, taxes, settings and products.
    #[serde(default)]
    pub from_setup_file: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedWorkspaceDto {
    /// Sign the owner in with this and the PIN they just chose.
    pub owner_user_id: UserId,
    pub register_code: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxRateInput {
    pub name: String,
    /// Parts per million: 200000 = 20%.
    pub rate_ppm: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDto {
    pub user_id: UserId,
    pub display_name: String,
    pub role: Role,
    /// The PIN was reset by an owner: ask for a new one before anything else.
    pub must_change_pin: bool,
}

// ---------- staff ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffDto {
    pub user_id: UserId,
    pub display_name: String,
    pub role: Role,
    pub active: bool,
    pub must_change_pin: bool,
    /// They have a card to sign in and approve with.
    pub has_card: bool,
    pub version: u32,
}

impl StaffDto {
    pub fn from_record(r: &StaffRecord) -> Result<Self, ApiError> {
        Ok(Self {
            user_id: r.user_id,
            display_name: r.display_name.clone(),
            role: r.role,
            active: r.active,
            must_change_pin: r.must_change_pin,
            has_card: r.card_hash.is_some(),
            version: version_out(r.version)?,
        })
    }
}

/// For the PIN pad: no PIN state, no versions.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInUser {
    pub user_id: UserId,
    pub display_name: String,
    pub role: Role,
    /// They can also use a card.
    pub has_card: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewStaffInput {
    pub display_name: String,
    pub role: Role,
    pub pin: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffUpdateInput {
    pub user_id: UserId,
    pub base_version: u32,
    pub display_name: Option<String>,
    pub role: Option<Role>,
}

// ---------- catalogue ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxCategoryDto {
    pub tax_category_id: TaxCategoryId,
    pub name: String,
    pub is_default: bool,
    pub rates: Vec<TaxRateDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxRateDto {
    pub name: String,
    pub rate_ppm: u32,
}

impl From<TaxCategorySummary> for TaxCategoryDto {
    fn from(c: TaxCategorySummary) -> Self {
        Self {
            tax_category_id: c.tax_category_id,
            name: c.name,
            is_default: c.is_default,
            rates: c
                .rates
                .into_iter()
                .map(|(name, r)| TaxRateDto {
                    name,
                    rate_ppm: r.ppm(),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductDto {
    pub product_id: ProductId,
    pub name: String,
    /// The name in the shop's second language.
    pub other_name: Option<String>,
    pub description: Option<String>,
    pub category_id: Option<CategoryId>,
    pub product_type: ProductType,
    pub unit: Unit,
    pub tax_category_id: TaxCategoryId,
    pub quick_select: bool,
    /// Chosen by hand; `None` is automatic.
    pub icon: Option<Glyph>,
    pub colour: Option<Tint>,
    pub archived: bool,
    pub version: u32,
    pub variants: Vec<VariantDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantDto {
    pub variant_id: VariantId,
    pub is_default: bool,
    pub sku: Option<String>,
    pub options: BTreeMap<String, String>,
    pub price: Money,
    /// In a wholesale sale; `None`: the same.
    pub wholesale_price: Option<Money>,
    pub cost: Option<Money>,
    pub track_stock: bool,
    pub low_stock_threshold: Option<Quantity>,
    pub scan_qty: Quantity,
    pub shelf: Option<String>,
    pub barcodes: Vec<BarcodeDto>,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BarcodeDto {
    /// Canonical form, the lookup key.
    pub value: String,
    /// As entered or scanned.
    pub raw: String,
    pub symbology: Symbology,
    pub qualifier: BarcodeQualifier,
    pub pack_qty: Quantity,
}

impl ProductDto {
    pub fn from_product(p: &Product) -> Result<Self, ApiError> {
        Ok(Self {
            product_id: p.id,
            name: p.name.clone(),
            other_name: p.other_name.clone(),
            description: p.description.clone(),
            category_id: p.category_id,
            product_type: p.product_type,
            unit: p.unit,
            tax_category_id: p.tax_category_id,
            quick_select: p.quick_select,
            icon: p.icon,
            colour: p.colour,
            archived: p.archived,
            version: version_out(p.version)?,
            variants: p.variants.iter().map(VariantDto::from_variant).collect(),
        })
    }
}

impl VariantDto {
    fn from_variant(v: &Variant) -> Self {
        Self {
            variant_id: v.id,
            is_default: v.is_default,
            sku: v.sku.clone(),
            options: v.options.clone(),
            price: v.price,
            wholesale_price: v.wholesale_price,
            cost: v.cost,
            track_stock: v.track_stock,
            low_stock_threshold: v.low_stock_threshold,
            scan_qty: v.scan_qty,
            shelf: v.shelf.clone(),
            barcodes: v.barcodes.iter().map(BarcodeDto::from_barcode).collect(),
            archived: v.archived,
        }
    }
}

impl BarcodeDto {
    fn from_barcode(b: &Barcode) -> Self {
        Self {
            value: b.value.clone(),
            raw: b.raw.clone(),
            symbology: b.symbology,
            qualifier: b.qualifier,
            pack_qty: b.pack_qty,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductInputDto {
    pub name: String,
    #[serde(default)]
    pub other_name: Option<String>,
    pub description: Option<String>,
    pub category_id: Option<CategoryId>,
    pub product_type: ProductType,
    pub unit: Unit,
    pub tax_category_id: TaxCategoryId,
    pub quick_select: bool,
    /// The picture chosen by hand; absent for automatic.
    #[serde(default)]
    pub icon: Option<Glyph>,
    #[serde(default)]
    pub colour: Option<Tint>,
    /// The first variant becomes the default.
    pub variants: Vec<VariantInputDto>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantInputDto {
    /// Set when editing an existing variant.
    pub variant_id: Option<VariantId>,
    pub sku: Option<String>,
    pub options: BTreeMap<String, String>,
    pub price: Money,
    #[serde(default)]
    pub wholesale_price: Option<Money>,
    pub cost: Option<Money>,
    pub track_stock: bool,
    pub low_stock_threshold: Option<Quantity>,
    /// Defaults to one unit.
    pub scan_qty: Option<Quantity>,
    #[serde(default)]
    pub shelf: Option<String>,
    pub barcodes: Vec<BarcodeInputDto>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BarcodeInputDto {
    pub raw: String,
    pub symbology: Option<Symbology>,
    pub qualifier: BarcodeQualifier,
    /// Required for a pack barcode; ignored otherwise.
    pub pack_qty: Option<Quantity>,
}

impl ProductInputDto {
    pub fn into_domain(self) -> Result<ProductInput, ApiError> {
        let variants = self
            .variants
            .into_iter()
            .map(|v| {
                let barcodes = v
                    .barcodes
                    .into_iter()
                    .map(|b| {
                        Ok(BarcodeInput {
                            raw: b.raw,
                            symbology_hint: b.symbology,
                            qualifier: b.qualifier,
                            pack_qty: b.pack_qty.unwrap_or(Quantity::ONE),
                        })
                    })
                    .collect::<Result<_, ApiError>>()?;
                Ok(VariantInput {
                    id: v.variant_id,
                    sku: v.sku,
                    options: v.options,
                    price: v.price,
                    wholesale_price: v.wholesale_price,
                    cost: v.cost,
                    track_stock: v.track_stock,
                    low_stock_threshold: v.low_stock_threshold,
                    scan_qty: v.scan_qty.unwrap_or(Quantity::ONE),
                    shelf: v.shelf,
                    barcodes,
                })
            })
            .collect::<Result<_, ApiError>>()?;
        Ok(ProductInput {
            name: self.name,
            other_name: self.other_name,
            description: self.description,
            category_id: self.category_id,
            product_type: self.product_type,
            unit: self.unit,
            tax_category_id: self.tax_category_id,
            quick_select: self.quick_select,
            icon: self.icon,
            colour: self.colour,
            variants,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogHitDto {
    pub product_id: ProductId,
    pub variant_id: VariantId,
    pub name: String,
    /// Variant options, e.g. "M / Red"; empty for a simple product.
    pub label: String,
    pub sku: Option<String>,
    pub price: Money,
    pub unit: Unit,
    pub track_stock: bool,
    pub scan_qty: Quantity,
    /// `"barcode"`, `"sku"`, `"search"`, or `"similar"`: nothing holds what was typed, and this is
    /// called something like it.
    pub matched_by: String,
    /// Where products are searched or picked (E09-T04): sellable stock on hand at this location, in
    /// thousandths, for stock-tracked items; `null` otherwise.
    pub on_hand: Option<Quantity>,
    /// Where it stands in the shop.
    pub shelf: Option<String>,
    pub look: Look,
}

impl From<CatalogHit> for CatalogHitDto {
    fn from(h: CatalogHit) -> Self {
        Self {
            product_id: h.product_id,
            variant_id: h.variant_id,
            name: h.name,
            label: h.label,
            sku: h.sku,
            price: h.price,
            unit: h.unit,
            track_stock: h.track_stock,
            scan_qty: h.scan_qty,
            matched_by: match h.matched_by {
                MatchedBy::Barcode => "barcode",
                MatchedBy::Sku => "sku",
                MatchedBy::Search => "search",
                MatchedBy::Similar => "similar",
            }
            .into(),
            on_hand: None,
            shelf: h.shelf,
            look: h.look,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProductStatusDto {
    #[default]
    Active,
    Archived,
    All,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductFilterDto {
    /// Name, SKU or barcode; empty for all.
    pub query: String,
    pub status: ProductStatusDto,
    pub track_stock: Option<bool>,
    pub category_id: Option<CategoryId>,
    /// Only products that need restocking (low or negative); absent means no.
    #[serde(default)]
    pub low_stock: bool,
}

impl From<ProductFilterDto> for ProductFilter {
    fn from(f: ProductFilterDto) -> Self {
        Self {
            query: f.query,
            status: match f.status {
                ProductStatusDto::Active => ProductStatusFilter::Active,
                ProductStatusDto::Archived => ProductStatusFilter::Archived,
                ProductStatusDto::All => ProductStatusFilter::All,
            },
            track_stock: f.track_stock,
            category_id: f.category_id,
            low_stock: f.low_stock,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductRowDto {
    pub product_id: ProductId,
    pub name: String,
    pub archived: bool,
    pub version: u32,
    pub variant_count: u32,
    pub sku: Option<String>,
    pub price_min: Money,
    pub price_max: Money,
    pub barcode_count: u32,
    pub track_stock: bool,
    pub quick_select: bool,
    /// Sellable on hand across tracked variants; `null` when nothing tracks stock.
    pub on_hand: Option<Quantity>,
    /// A tracked variant is below zero: show the red "Negative stock" flag (INV-008).
    pub negative_stock: bool,
    /// A tracked variant is at or below its low-stock threshold: an amber "Low stock" flag.
    pub low_stock: bool,
    /// Its last edit here conflicts with the cloud's version (E18): a badge; the till keeps
    /// using the local values.
    pub sync_conflict: bool,
    pub look: Look,
}

/// What a new product starts as.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProductDefaultsDto {
    /// A unit code: `ea`, `kg`, `g`, `l`, `ml`, `m`, `cm`, `box` or `pack`.
    pub unit: String,
    pub track_stock: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductPageDto {
    pub rows: Vec<ProductRowDto>,
    /// Rows matching the filter, across all pages.
    pub total: u32,
}

impl ProductPageDto {
    pub fn from_page(p: ProductPage) -> Result<Self, ApiError> {
        let rows = p
            .rows
            .into_iter()
            .map(|r| {
                Ok(ProductRowDto {
                    product_id: r.product_id,
                    name: r.name,
                    archived: r.archived,
                    version: version_out(r.version)?,
                    variant_count: r.variant_count,
                    sku: r.sku,
                    price_min: r.price_min,
                    price_max: r.price_max,
                    barcode_count: r.barcode_count,
                    track_stock: r.track_stock,
                    quick_select: r.quick_select,
                    on_hand: r.on_hand,
                    negative_stock: r.negative_stock,
                    low_stock: r.low_stock,
                    sync_conflict: r.sync_conflict,
                    look: r.look,
                })
            })
            .collect::<Result<_, ApiError>>()?;
        Ok(Self { rows, total: p.total })
    }
}

// ---------- cart ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CartViewDto {
    pub cart_id: CartId,
    /// Send back with `cart_clear`, `cart_void` and checkout.
    pub revision: u32,
    pub currency_code: String,
    pub currency_exponent: u8,
    pub tax_mode: TaxMode,
    /// Discounts above this rate need a reason, and a cashier needs an approval (E08-T02).
    pub discount_limit_ppm: u32,
    /// Sold at wholesale prices.
    pub wholesale: bool,
    /// The shop charges for service, and whether this sale does.
    pub service_charge_offered: bool,
    pub service_charge_on: bool,
    pub lines: Vec<CartLineDto>,
    pub order_discount: Option<DiscountDto>,
    pub subtotal: Money,
    pub line_discount_total: Money,
    pub order_discount_total: Money,
    /// The service charge and the levy on turnover, where there are any.
    pub charges: Option<pos_domain::sale::SaleCharges>,
    pub tax_total: Money,
    pub tax_breakdown: Vec<TaxLineDto>,
    /// What the customer pays, before cash rounding.
    pub total: Money,
    /// What cash is rounded to; zero: it is not.
    pub cash_step: Money,
    pub item_count: Quantity,
    /// Lines whose catalogue price changed since they were added (POS-011).
    pub repriced_lines: Vec<CartLineId>,
    /// Money already recorded for this cart (`cart_record_payments`).
    pub payments: Vec<TenderInputDto>,
    pub order: OrderDto,
}

/// The order of a restaurant or a cafe that a cart is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderDto {
    pub table: Option<String>,
    pub takeaway: bool,
    pub number: Option<u32>,
    /// The kitchen has been told something.
    pub sent: bool,
    /// What it has not heard yet: so many changes, and the lines that are new or different.
    pub unsent: u32,
    pub unsent_lines: Vec<CartLineId>,
    /// The guests have a bill, and it still says what the order costs.
    pub bill: Option<BillGivenDto>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillGivenDto {
    Right,
    /// Something changed since.
    Old,
}

impl OrderDto {
    pub fn from_domain(
        order: &pos_domain::order::Order,
        unsent: &[pos_domain::order::Change],
        total: Money,
    ) -> Self {
        Self {
            table: order.table.clone(),
            takeaway: order.takeaway,
            number: order.number,
            sent: !order.sent.is_empty(),
            unsent: u32::try_from(unsent.len()).unwrap_or(u32::MAX),
            unsent_lines: unsent
                .iter()
                .filter(|c| !c.cancelled)
                .map(|c| c.dish.line)
                .collect(),
            bill: order.bill.map(|said| {
                if said == total {
                    BillGivenDto::Right
                } else {
                    BillGivenDto::Old
                }
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CartLineDto {
    pub look: Look,
    pub line_id: CartLineId,
    pub variant_id: VariantId,
    pub product_id: ProductId,
    pub name: String,
    pub label: String,
    pub sku: Option<String>,
    pub unit: Unit,
    pub quantity: Quantity,
    /// The unit price charged: the override if any, else the catalogue price.
    pub unit_price: Money,
    pub price_overridden: bool,
    pub line_discount: Option<DiscountDto>,
    /// The deals that discount this line, by name.
    pub deal: Option<String>,
    pub gross: Money,
    /// This line's discount plus its share of the order discount.
    pub discount: Money,
    /// What its own discount, or its deal, takes off.
    pub own_discount: Money,
    pub tax: Money,
    /// After its discounts, with its tax, without its part of the charges.
    pub total: Money,
    /// `"scan"`, `"search"`, `"quick_select"` or `"manual_code"`.
    pub added_via: String,
    /// E11-T04: set when the cart holds more of this item than is in stock: what is on hand
    /// (may be 0 or negative). A hint; selling anyway is the negative-stock policy's call.
    pub only_in_stock: Option<Quantity>,
    /// BAR-009: `"weight"` or `"price"` when the line came from a scale label (its quantity
    /// cannot be changed).
    pub scale_label: Option<String>,
    /// It sells for less than it cost, by this much. For managers to see.
    pub below_cost: Option<Money>,
    /// "No onion".
    pub note: Option<String>,
    /// The item it goes on, if it is an extra. It stands right under it.
    pub extra_of: Option<CartLineId>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxLineDto {
    pub name: String,
    pub rate_ppm: u32,
    pub taxable: Money,
    pub tax: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DiscountDto {
    Percent { rate_ppm: u32, reason: Option<String> },
    Fixed { amount: Money, reason: Option<String> },
}

impl DiscountDto {
    fn from_domain(d: &Discount) -> Self {
        match &d.value {
            DiscountValue::Percent(r) => Self::Percent {
                rate_ppm: r.ppm(),
                reason: d.reason.clone(),
            },
            DiscountValue::Fixed(m) => Self::Fixed {
                amount: *m,
                reason: d.reason.clone(),
            },
        }
    }

    pub fn into_domain(self) -> Result<Discount, ApiError> {
        let (value, reason) = match self {
            Self::Percent { rate_ppm, reason } => {
                (DiscountValue::Percent(rate_in("ratePpm", rate_ppm)?), reason)
            }
            Self::Fixed { amount, reason } => (DiscountValue::Fixed(amount), reason),
        };
        Ok(Discount {
            value,
            reason: reason.map(|r| r.trim().to_owned()).filter(|r| !r.is_empty()),
            authorized_by: None,
        })
    }
}

fn tax_line(t: &TaxLine) -> TaxLineDto {
    TaxLineDto {
        name: t.name.clone(),
        rate_ppm: t.rate.ppm(),
        taxable: t.taxable,
        tax: t.tax,
    }
}

fn via(v: &AddVia) -> &'static str {
    match v {
        AddVia::Scan { .. } => "scan",
        AddVia::Search => "search",
        AddVia::QuickSelect => "quick_select",
        AddVia::ManualCode => "manual_code",
    }
}

impl CartViewDto {
    pub fn from_view(v: &CartView) -> Result<Self, ApiError> {
        let lines = v
            .cart
            .lines
            .iter()
            .map(|l| {
                let p = v
                    .priced
                    .lines
                    .iter()
                    .find(|p| p.line_id == l.id)
                    .ok_or_else(|| ApiError::internal("priced line missing"))?;
                let discount = p
                    .line_discount
                    .checked_add(p.order_discount_alloc)
                    .map_err(|e| ApiError::from_error(&e))?;
                Ok(CartLineDto {
                    look: l.variant.look,
                    line_id: l.id,
                    variant_id: l.variant.variant_id,
                    product_id: l.variant.product_id,
                    name: l.variant.name.clone(),
                    label: l.variant.label.clone(),
                    sku: l.variant.sku.clone(),
                    unit: l.variant.unit,
                    quantity: l.quantity,
                    unit_price: v.cart.unit_price(l),
                    price_overridden: l.price_override.is_some(),
                    scale_label: l.label.map(|x| {
                        match x {
                            pos_domain::cart::CartLabel::Weight => "weight",
                            pos_domain::cart::CartLabel::Price { .. } => "price",
                        }
                        .to_owned()
                    }),
                    line_discount: l.line_discount.as_ref().map(DiscountDto::from_domain),
                    deal: p.deal.clone(),
                    gross: p.gross,
                    discount,
                    own_discount: p.line_discount,
                    tax: p.tax,
                    total: p.own_total,
                    added_via: via(&l.added_via).into(),
                    only_in_stock: v.short_stock.get(&l.variant.variant_id).copied(),
                    below_cost: pos_application::cart::below_cost(l, p),
                    note: l.note.clone(),
                    extra_of: l.extra_of,
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        // An extra is part of its item.
        let items = v
            .cart
            .lines
            .iter()
            .filter(|l| l.extra_of.is_none())
            .try_fold(Quantity::ZERO, |acc, l| acc.checked_add(l.quantity))
            .map_err(|e| ApiError::from_error(&e))?;
        let charges = pos_domain::sale::SaleCharges {
            service_rate: v.priced.charges.service,
            service: v.priced.service_charge_total,
            levy_rate: v.priced.charges.levy,
            levy: v.priced.levy_total,
        };
        Ok(Self {
            cart_id: v.cart.id,
            revision: version_out(v.cart.revision)?,
            currency_code: v.settings.currency.code.to_string(),
            currency_exponent: v.settings.currency.exponent,
            tax_mode: v.settings.tax_mode,
            discount_limit_ppm: v.settings.discount_limit_ppm,
            wholesale: v.cart.wholesale,
            service_charge_offered: v.settings.charges.service.ppm() > 0,
            service_charge_on: !v.cart.no_service_charge,
            lines,
            order_discount: v.cart.order_discount.as_ref().map(DiscountDto::from_domain),
            subtotal: v.priced.subtotal,
            line_discount_total: v.priced.line_discount_total,
            order_discount_total: v.priced.order_discount_total,
            charges: Some(charges).filter(|c| !c.service.is_zero() || !c.levy.is_zero()),
            tax_total: v.priced.tax_total,
            tax_breakdown: v.priced.tax_breakdown.iter().map(tax_line).collect(),
            total: v.priced.total,
            cash_step: v.settings.cash_rounding.unwrap_or(Money::ZERO),
            item_count: items,
            repriced_lines: v.repriced_lines.clone(),
            payments: v
                .cart
                .payments
                .iter()
                .map(|p| TenderInputDto {
                    kind: p.kind,
                    amount: p.amount,
                    reference: p.reference.clone(),
                })
                .collect(),
            order: OrderDto::from_domain(&v.cart.order, &v.cart.unsent(), v.priced.total),
        })
    }
}

/// How a code reached `scan_submit`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanSourceDto {
    Scanner,
    Manual,
}

/// `cart_add_variant`'s `via`: scans go through `scan_submit` instead.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AddViaDto {
    Search,
    QuickSelect,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ScanOutcomeDto {
    /// A new line.
    Added {
        cart: CartViewDto,
        line_id: CartLineId,
        hint: Option<String>,
    },
    /// An existing line's quantity went up (BAR-005).
    Incremented {
        cart: CartViewDto,
        line_id: CartLineId,
        hint: Option<String>,
    },
    /// This delivery was already processed; the cart is unchanged.
    Duplicate { cart: CartViewDto },
    /// Nothing matches. The cart is unchanged (BAR-006). `hint` explains a likely set-up
    /// problem: `keyboard_layout:<layout>` or `check_digit`.
    NotFound { code: String, hint: Option<String> },
    /// An item sold by weight while a scale is set up (E20-T06): the cart is unchanged; weigh
    /// it with `cart_add_weighed` (same `scanEventId`), or type its weight.
    Weigh {
        variant_id: VariantId,
        name: String,
        unit: pos_domain::catalog::Unit,
    },
}

/// How a weighed item was chosen (`cart_add_weighed`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WeighViaDto {
    Search,
    QuickSelect,
    /// A scan that answered `weigh`: pass its `scanEventId`.
    Scanner,
    /// A typed code that answered `weigh`.
    Manual,
}

/// What a weighing did (`cart_add_weighed`, `cart_weigh_line`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum WeighOutcomeDto {
    /// The line now holds the weight.
    Weighed {
        cart: Box<CartViewDto>,
        line_id: CartLineId,
        /// The stable weight in grams, exact decimal text (`1234.5`).
        weight_grams: String,
    },
    /// Nothing changed. `reason`: `no_scale`, `unstable`, `zero`, `negative`, `overload`,
    /// `underload` or `failed` (then `trouble` says why).
    Refused {
        reason: String,
        trouble: Option<pos_device_ports::Trouble>,
    },
}

/// The scan hint as the UI receives it.
pub fn scan_hint(h: &Option<pos_application::scan::ScanHint>) -> Option<String> {
    h.as_ref().map(|h| match h {
        pos_application::scan::ScanHint::KeyboardLayout(l) => format!("keyboard_layout:{l}"),
        pos_application::scan::ScanHint::CheckDigitFailed => "check_digit".to_owned(),
    })
}

// ---------- checkout ----------

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderInputDto {
    pub kind: TenderKind,
    /// Cash: what the customer handed over. Other tenders: the amount charged.
    pub amount: Money,
    /// External tenders: the terminal's approval code or a transfer reference. Never a card number.
    pub reference: Option<String>,
}

impl TenderInputDto {
    pub fn into_domain(self) -> Result<TenderInput, ApiError> {
        Ok(TenderInput {
            kind: self.kind,
            amount: self.amount,
            external_reference: self.reference,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedSaleDto {
    pub sale_id: SaleId,
    pub receipt_number: String,
    pub total: Money,
    pub tendered: Money,
    pub change: Money,
    pub rounding: Money,
    pub currency_exponent: u8,
    /// `"sandbox"` or `"live"`.
    pub mode: String,
    /// The sale is in the outbox, waiting for the cloud link (Stage 3).
    pub sync_pending: bool,
    /// Items this sale took below zero stock (allowed and flagged).
    pub negative_stock_items: u32,
    /// Print the receipt right away (`receipt.auto_print`).
    pub auto_print: bool,
    /// The cash drawer after the sale: `opened`, `none` (not needed or no drawer) or
    /// `failed` (the sale is complete either way).
    pub drawer: String,
    /// Its table or its number, in a restaurant or a cafe.
    pub order: Option<pos_domain::sale::SaleOrder>,
}

impl CompletedSaleDto {
    pub fn from_completed(c: &CompletedSale) -> Self {
        Self {
            sale_id: c.sale.id,
            receipt_number: c.receipt_number.clone(),
            total: c.sale.total,
            tendered: c.sale.tendered_total,
            change: c.sale.change,
            rounding: c.sale.rounding,
            order: c.sale.order.clone(),
            currency_exponent: c.sale.currency.exponent,
            mode: c.sale.mode.as_str().into(),
            sync_pending: c.outbox_sequence > 0,
            negative_stock_items: u32::try_from(c.negative_stock.len()).unwrap_or(u32::MAX),
            auto_print: c.auto_print,
            drawer: "none".into(),
        }
    }
}

// ---------- receipts ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptDto {
    pub receipt_number: String,
    /// 32 (58 mm paper) or 48 (80 mm).
    pub columns: u32,
    /// Exactly what the printer prints, line by line.
    pub lines: Vec<ReceiptLineDto>,
    pub sandbox: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptLineDto {
    pub text: String,
    pub bold: bool,
    /// The receipt number, printed as a scannable barcode where the printer can.
    pub barcode: bool,
}

impl ReceiptDto {
    pub fn from_rendered(r: &pos_application::receipts::RenderedReceipt) -> Self {
        Self {
            receipt_number: r.document.meta.receipt_number.clone(),
            columns: u32::try_from(r.columns).unwrap_or(48),
            lines: r
                .lines
                .iter()
                .map(|l| ReceiptLineDto {
                    text: l.text.clone(),
                    bold: l.style == pos_receipts::text::Style::Bold,
                    barcode: l.style == pos_receipts::text::Style::Barcode,
                })
                .collect(),
            sandbox: r.document.sandbox,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintJobDto {
    pub job_id: pos_domain::PrintJobId,
    /// `completed`, `failed` (the printer refused it; retry is safe) or `unknown` (no
    /// answer: ask the operator whether it printed).
    pub status: String,
    pub reprint: bool,
    /// For `failed`: `paper_out`, `cover_open`, `disconnected` or `rejected`.
    pub error_code: Option<String>,
    pub attempts: u32,
}

impl PrintJobDto {
    pub fn from_record(j: &pos_application::records::PrintJobRecord) -> Self {
        Self {
            job_id: j.job_id,
            status: j.status.as_str().into(),
            reprint: j.reprint,
            error_code: j.last_error_code.clone(),
            attempts: j.attempt_count,
        }
    }
}

// ---------- returns (E12) ----------

/// A sale found for a return: per line, what was sold and what can still come back.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnableSaleDto {
    pub sale_id: SaleId,
    pub receipt_number: String,
    /// `"sandbox"` or `"live"`.
    pub mode: String,
    pub currency_exponent: u8,
    pub lines: Vec<ReturnableLineDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnableLineDto {
    pub look: Look,
    pub sale_line_id: pos_domain::SaleLineId,
    pub line_no: u32,
    pub name: String,
    pub label: String,
    pub unit: Unit,
    /// Whether returning it can put stock back (false for services).
    pub track_stock: bool,
    pub sold: Quantity,
    pub returned: Quantity,
    pub available: Quantity,
    /// What the customer paid for the whole line, after discounts.
    pub total: Money,
}

impl ReturnableSaleDto {
    pub fn from_sale(s: &pos_domain::returns::ReturnableSale) -> Self {
        Self {
            sale_id: s.sale_id,
            receipt_number: s.receipt_number.clone(),
            mode: s.mode.as_str().into(),
            currency_exponent: s.currency.exponent,
            lines: s
                .lines
                .iter()
                .map(|l| ReturnableLineDto {
                    look: l.look,
                    sale_line_id: l.sale_line_id,
                    line_no: l.line_no,
                    name: l.name.clone(),
                    label: l.variant_label.clone(),
                    unit: l.unit,
                    track_stock: l.track_stock,
                    sold: l.quantity,
                    returned: l.returned,
                    available: l.available(),
                    total: l.total,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnLineInputDto {
    pub sale_line_id: pos_domain::SaleLineId,
    pub quantity: Quantity,
    pub disposition: pos_domain::returns::Disposition,
}

impl ReturnLineInputDto {
    pub fn into_domain(self) -> Result<pos_domain::returns::ReturnLineRequest, ApiError> {
        Ok(pos_domain::returns::ReturnLineRequest {
            sale_line_id: self.sale_line_id,
            quantity: self.quantity,
            disposition: self.disposition,
        })
    }
}

/// What a return would refund, before it is made.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnPlanDto {
    pub subtotal: Money,
    pub tax: Money,
    pub total: Money,
    /// What cash is rounded to; zero: it is not.
    pub cash_step: Money,
    pub lines: Vec<PlannedReturnLineDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedReturnLineDto {
    pub sale_line_id: pos_domain::SaleLineId,
    pub name: String,
    pub quantity: Quantity,
    pub refund: Money,
    /// What will happen to the goods (a service line is always `no_stock_change`).
    pub disposition: pos_domain::returns::Disposition,
}

impl ReturnPlanDto {
    pub fn from_plan(p: &pos_domain::returns::ReturnPlan, cash_step: Option<Money>) -> Self {
        Self {
            subtotal: p.subtotal,
            tax: p.tax,
            total: p.total,
            cash_step: cash_step.unwrap_or(Money::ZERO),
            lines: p
                .lines
                .iter()
                .map(|l| PlannedReturnLineDto {
                    sale_line_id: l.sale_line_id,
                    name: l.name.clone(),
                    quantity: l.quantity,
                    refund: l.refund,
                    disposition: l.disposition,
                })
                .collect(),
        }
    }
}

/// An exchange's two records.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedExchangeDto {
    #[serde(rename = "return")]
    pub ret: CompletedReturnDto,
    pub sale: CompletedSaleDto,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedReturnDto {
    pub return_id: pos_domain::ReturnId,
    pub return_number: String,
    pub original_receipt_number: String,
    /// What was given back: rounded, where it was all cash.
    pub total: Money,
    pub currency_exponent: u8,
    /// Whether a manager approved it.
    pub approved: bool,
}

impl CompletedReturnDto {
    pub fn from_completed(c: &pos_application::returns::CompletedReturn) -> Self {
        Self {
            return_id: c.ret.id,
            return_number: c.return_number.clone(),
            original_receipt_number: c.ret.original_receipt_number.clone(),
            total: Money::from_minor(c.ret.total.minor() + c.ret.rounding.minor()),
            currency_exponent: c.ret.currency.exponent,
            approved: c.ret.approver.is_some(),
        }
    }
}

// ---------- sales history (E12-T03) ----------

#[derive(Clone, Debug, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SalesFilterDto {
    /// Business dates, `YYYY-MM-DD`, inclusive.
    pub from: Option<String>,
    pub to: Option<String>,
    /// A receipt number, or just its digits.
    pub receipt: Option<String>,
    pub cashier_user_id: Option<UserId>,
    pub tender: Option<TenderKind>,
}

impl SalesFilterDto {
    pub fn into_filter(self) -> Result<pos_application::queries::SalesFilter, ApiError> {
        let date =
            |field: &str, v: Option<String>| -> Result<Option<pos_domain::time::BusinessDate>, ApiError> {
                match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    None => Ok(None),
                    Some(s) => s.parse().map(Some).map_err(|_| invalid(field, s)),
                }
            };
        Ok(pos_application::queries::SalesFilter {
            from: date("from", self.from)?,
            to: date("to", self.to)?,
            receipt: self.receipt,
            cashier: self.cashier_user_id,
            tender: self.tender,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleRowDto {
    pub sale_id: SaleId,
    pub receipt_number: String,
    pub local_time: String,
    pub business_date: String,
    pub cashier_name: String,
    /// `"sandbox"` or `"live"`.
    pub mode: String,
    pub currency_exponent: u8,
    pub total: Money,
    pub item_count: Quantity,
    pub tenders: Vec<TenderKind>,
    pub refunded: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SalesPageDto {
    pub rows: Vec<SaleRowDto>,
    /// Pass back as `after` for the next page; `null` on the last page.
    pub next: Option<String>,
}

impl SalesPageDto {
    pub fn from_page(p: &pos_application::records::SalesPage) -> Self {
        Self {
            rows: p
                .rows
                .iter()
                .map(|r| SaleRowDto {
                    sale_id: r.sale_id,
                    receipt_number: r.receipt_number.clone(),
                    local_time: r.local_time.clone(),
                    business_date: r.business_date.clone(),
                    cashier_name: r.cashier_name.clone(),
                    mode: r.mode.as_str().into(),
                    currency_exponent: r.currency_exponent,
                    total: r.total,
                    item_count: r.item_count,
                    tenders: r.tenders.clone(),
                    refunded: r.refunded,
                })
                .collect(),
            next: p.next.as_ref().map(|c| c.encode()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleDetailDto {
    pub sale_id: SaleId,
    pub receipt_number: String,
    pub local_time: String,
    pub business_date: String,
    pub cashier_name: String,
    pub approver_name: Option<String>,
    pub mode: String,
    pub currency_code: String,
    pub currency_exponent: u8,
    pub tax_mode: TaxMode,
    pub subtotal: Money,
    pub line_discount_total: Money,
    pub order_discount_total: Money,
    pub charges: Option<pos_domain::sale::SaleCharges>,
    pub wholesale: bool,
    /// Its table, its number, or that it was taken away.
    pub order: Option<pos_domain::sale::SaleOrder>,
    pub tax_total: Money,
    pub rounding: Money,
    pub total: Money,
    pub tendered: Money,
    pub change: Money,
    pub tax_breakdown: Vec<TaxLineDto>,
    pub lines: Vec<SaleDetailLineDto>,
    pub tenders: Vec<SaleTenderDto>,
    pub returns: Vec<SaleReturnDto>,
    /// Its payments can still be corrected: the drawer they are in is not counted yet.
    pub correctable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleDetailLineDto {
    pub look: Look,
    pub line_no: u32,
    pub name: String,
    /// The name in the shop's second language.
    pub other_name: Option<String>,
    pub label: String,
    pub sku: Option<String>,
    pub unit: Unit,
    pub quantity: Quantity,
    pub unit_price: Money,
    pub price_overridden: bool,
    pub gross: Money,
    /// The line's discount plus its share of the order discount.
    pub discount: Money,
    /// The deals in that discount, by name.
    pub deal: Option<String>,
    pub tax: Money,
    pub total: Money,
    pub returned: Quantity,
    pub note: Option<String>,
    /// It went on the item above it.
    pub extra: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleTenderDto {
    pub tender_id: pos_domain::TenderId,
    /// What it counts as.
    pub kind: TenderKind,
    /// What was recorded with the sale, where that was wrong, and who corrected it.
    pub recorded_as: Option<TenderKind>,
    pub corrected_by: Option<String>,
    pub amount: Money,
    pub received: Option<Money>,
    pub change: Money,
    pub status: String,
    /// `"operator"`: recorded by staff. `"provider"`: confirmed by a payment integration.
    pub confirmation_source: String,
    pub reference: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleReturnDto {
    pub return_id: pos_domain::ReturnId,
    pub return_number: String,
    pub local_time: String,
    pub reason: String,
    pub total: Money,
    pub refunds: Vec<TenderKind>,
}

impl SaleDetailDto {
    pub fn from_detail(d: &pos_application::records::SaleDetail, correctable: bool) -> Self {
        Self {
            correctable,
            sale_id: d.sale_id,
            receipt_number: d.receipt_number.clone(),
            local_time: d.local_time.clone(),
            business_date: d.business_date.clone(),
            cashier_name: d.cashier_name.clone(),
            approver_name: d.approver_name.clone(),
            mode: d.mode.as_str().into(),
            currency_code: d.currency.code.as_str().into(),
            currency_exponent: d.currency.exponent,
            tax_mode: if d.prices_include_tax {
                TaxMode::Inclusive
            } else {
                TaxMode::Exclusive
            },
            subtotal: d.subtotal,
            line_discount_total: d.line_discounts,
            order_discount_total: d.order_discount,
            charges: d.charges.clone(),
            wholesale: d.wholesale,
            order: d.order.clone(),
            tax_total: d.tax_total,
            rounding: d.rounding,
            total: d.total,
            tendered: d.tendered,
            change: d.change,
            tax_breakdown: d
                .tax_breakdown
                .iter()
                .map(|t| TaxLineDto {
                    name: t.name.clone(),
                    rate_ppm: t.rate_ppm,
                    taxable: t.taxable,
                    tax: t.tax,
                })
                .collect(),
            lines: d
                .lines
                .iter()
                .map(|l| SaleDetailLineDto {
                    look: l.look,
                    line_no: l.line_no,
                    name: l.name.clone(),
                    other_name: l.other_name.clone(),
                    deal: l.deal.clone(),
                    label: l.variant_label.clone(),
                    sku: l.sku.clone(),
                    unit: l.unit,
                    quantity: l.quantity,
                    unit_price: l.unit_price,
                    price_overridden: l.price_overridden,
                    gross: l.gross,
                    discount: l.discount,
                    tax: l.tax,
                    // Beside the item, without its part of the charges, which have rows of their own.
                    total: Money::from_minor(l.total.minor() - l.service_charge.minor() - l.levy.minor()),
                    returned: l.returned,
                    note: l.note.clone(),
                    extra: l.extra,
                })
                .collect(),
            tenders: d
                .tenders
                .iter()
                .map(|t| SaleTenderDto {
                    tender_id: t.tender_id,
                    kind: t.kind,
                    recorded_as: t.was.as_ref().map(|(kind, _)| *kind).filter(|k| *k != t.kind),
                    corrected_by: t.was.as_ref().map(|(_, who)| who.clone()),
                    amount: t.amount,
                    received: t.received,
                    change: t.change,
                    status: t.status.clone(),
                    confirmation_source: t.confirmation_source.clone(),
                    reference: t.reference.clone(),
                })
                .collect(),
            returns: d
                .returns
                .iter()
                .map(|r| SaleReturnDto {
                    return_id: r.return_id,
                    return_number: r.return_number.clone(),
                    local_time: r.local_time.clone(),
                    reason: r.reason.clone(),
                    total: r.total,
                    refunds: r.refunds.clone(),
                })
                .collect(),
        }
    }
}

// ---------- cash sessions (E15-T02) ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashSessionDto {
    pub cash_session_id: pos_domain::CashSessionId,
    /// `R01-Z-0001`.
    pub number: String,
    pub open: bool,
    pub opened_by_name: String,
    pub opened_local: String,
    pub opening_float: Money,
    pub business_date: String,
    pub closed_by_name: Option<String>,
    pub closed_local: Option<String>,
    pub currency_exponent: u8,
}

impl CashSessionDto {
    pub fn from_record(r: &pos_application::records::CashSessionRecord) -> Self {
        Self {
            cash_session_id: r.id,
            number: r.number.clone(),
            open: r.open,
            opened_by_name: r.opened_by_name.clone(),
            opened_local: r.opened_local.clone(),
            opening_float: r.opening_float,
            business_date: r.business_date.clone(),
            closed_by_name: r.closed_by_name.clone(),
            closed_local: r.closed_local.clone(),
            currency_exponent: r.currency_exponent,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderTotalDto {
    pub kind: TenderKind,
    pub count: u32,
    pub amount: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTotalsDto {
    pub sales_count: u32,
    pub sales_total: Money,
    pub tax_total: Money,
    pub discount_total: Money,
    pub rounding_total: Money,
    /// Amounts applied to sales by tender kind (cash net of change).
    pub tenders: Vec<TenderTotalDto>,
    pub returns_count: u32,
    pub refunds_total: Money,
    pub refunds: Vec<TenderTotalDto>,
    /// Cash moved without a sale, by kind.
    pub movements: Vec<pos_domain::cash::MovementTotal>,
}

impl SessionTotalsDto {
    pub fn from_totals(t: &pos_domain::cash::SessionTotals) -> Self {
        let list = |v: &[pos_domain::cash::TenderTotal]| {
            v.iter()
                .map(|t| TenderTotalDto {
                    kind: t.kind,
                    count: t.count,
                    amount: t.amount,
                })
                .collect()
        };
        Self {
            sales_count: t.sales_count,
            sales_total: t.sales_total,
            tax_total: t.tax_total,
            discount_total: t.discount_total,
            rounding_total: t.rounding_total,
            tenders: list(&t.tenders),
            returns_count: t.returns_count,
            refunds_total: t.refunds_total,
            refunds: list(&t.refunds),
            movements: t.movements.clone(),
        }
    }
}

/// Cash that was moved without a sale.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashMovementDto {
    pub movement_id: pos_domain::CashMovementId,
    pub kind: pos_domain::cash::MovementKind,
    pub amount: Money,
    pub reason: Option<String>,
    pub made_by_name: String,
    /// RFC 3339.
    pub made_at: String,
}

/// The drawer as the till sees it. Totals and expected cash are `null` for a role that may
/// not see the variance, and for everyone where counts are blind.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashStateDto {
    pub session: Option<CashSessionDto>,
    /// Sales need an open session right now (live mode with the setting on).
    pub required: bool,
    /// Nobody sees the expected cash before the drawer is closed (`cash.blind_count`).
    pub blind: bool,
    pub totals: Option<SessionTotalsDto>,
    pub expected: Option<Money>,
    /// Oldest first.
    pub movements: Vec<CashMovementDto>,
    /// The ways to pay other than cash that were used since it was opened: what there is to check
    /// against the card machine and the bank's app. No amounts: counts are blind.
    pub to_check: Vec<TenderKind>,
}

impl CashStateDto {
    pub fn from_state(s: &pos_application::cash::CashState) -> Self {
        Self {
            session: s.session.as_ref().map(CashSessionDto::from_record),
            required: s.required,
            blind: s.blind,
            totals: s.totals.as_ref().map(SessionTotalsDto::from_totals),
            expected: s.expected,
            to_check: s.to_check.clone(),
            movements: s
                .movements
                .iter()
                .map(|(m, name)| CashMovementDto {
                    movement_id: m.id,
                    kind: m.kind,
                    amount: m.amount,
                    reason: m.reason.clone(),
                    made_by_name: name.clone(),
                    made_at: m.made_at.to_rfc3339(),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedCashDto {
    pub session: CashSessionDto,
    pub counted: Money,
    /// `null` for a blind count.
    pub expected: Option<Money>,
    pub variance: Option<Money>,
    pub totals: Option<SessionTotalsDto>,
    /// The card machine and the bank's app beside the till; empty for a blind count.
    pub checked: Vec<pos_domain::cash::CheckedTotal>,
}

/// A total read off the card machine or in the bank's app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadTotalDto {
    pub kind: TenderKind,
    pub total: Money,
}

impl ClosedCashDto {
    pub fn from_closed(c: &pos_application::cash::ClosedCash) -> Self {
        Self {
            session: CashSessionDto::from_record(&c.session),
            counted: c.counted,
            expected: c.expected,
            variance: c.variance,
            totals: c.totals.as_ref().map(SessionTotalsDto::from_totals),
            checked: c.checked.clone(),
        }
    }
}

// ---------- inventory documents (E11-T02/T03) ----------

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentLineInputDto {
    pub variant_id: VariantId,
    /// Milli-units. Signed only for a count correction or "other" adjustment.
    pub quantity: Quantity,
    pub unit_cost: Option<Money>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDraftDto {
    pub doc_type: pos_domain::stock_docs::DocumentType,
    pub reason: Option<pos_domain::stock_docs::AdjustReason>,
    pub supplier_name: Option<String>,
    pub reference: Option<String>,
    pub note: Option<String>,
    pub lines: Vec<DocumentLineInputDto>,
}

impl DocumentDraftDto {
    pub fn into_domain(self) -> Result<pos_domain::stock_docs::DocumentDraft, ApiError> {
        Ok(pos_domain::stock_docs::DocumentDraft {
            doc_type: self.doc_type,
            reason: self.reason,
            supplier_name: self.supplier_name,
            reference: self.reference,
            note: self.note,
            lines: self
                .lines
                .into_iter()
                .map(|l| {
                    Ok(pos_domain::stock_docs::DocumentLine {
                        variant_id: l.variant_id,
                        quantity: l.quantity,
                        unit_cost: l.unit_cost,
                    })
                })
                .collect::<Result<_, ApiError>>()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostedDocumentDto {
    pub document_id: pos_domain::InventoryDocumentId,
    /// `R01-IN-000001`.
    pub document_no: String,
    pub doc_type: pos_domain::stock_docs::DocumentType,
    /// Stock movements written (a damage adjustment writes two per line).
    pub movement_count: u32,
}

impl PostedDocumentDto {
    pub fn from_posted(p: &pos_application::stock::PostedDocument) -> Self {
        Self {
            document_id: p.doc.id,
            document_no: p.document_no.clone(),
            doc_type: p.doc.plan.doc_type,
            movement_count: u32::try_from(p.doc.plan.movements.len()).unwrap_or(u32::MAX),
        }
    }
}

// ---------- stock projection (E11-T06) ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockDriftDto {
    pub location_id: pos_domain::LocationId,
    /// Empty when the location is not known on this device.
    pub location_name: String,
    pub variant_id: VariantId,
    /// Product name and variant label; empty when the item is not in this device's catalogue.
    pub item_name: String,
    pub sku: Option<String>,
    /// `sellable` or `damaged`.
    pub bucket: String,
    /// What the stock figure says.
    pub recorded: Quantity,
    /// The sum of the item's recorded movements: what a rebuild sets it to.
    pub from_movements: Quantity,
}

impl StockDriftDto {
    pub fn list(d: &[pos_application::records::StockDrift]) -> Vec<Self> {
        d.iter()
            .map(|d| Self {
                location_id: d.location_id,
                location_name: d.location_name.clone(),
                variant_id: d.variant_id,
                item_name: d.item_name.clone(),
                sku: d.sku.clone(),
                bucket: d.bucket.clone(),
                recorded: d.recorded,
                from_movements: d.from_movements,
            })
            .collect()
    }
}

// ---------- reports (E14) ----------

/// Business dates, `YYYY-MM-DD`, inclusive.
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DateRangeDto {
    pub from: String,
    pub to: String,
}

impl DateRangeDto {
    pub fn parse(
        &self,
    ) -> Result<(pos_domain::time::BusinessDate, pos_domain::time::BusinessDate), ApiError> {
        Ok((
            self.from
                .trim()
                .parse()
                .map_err(|_| invalid("from", &self.from))?,
            self.to.trim().parse().map_err(|_| invalid("to", &self.to))?,
        ))
    }
}

/// Where the numbers come from (PRD §15): `"device"` until the cloud link (Stage 3).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportScopeDto {
    pub scope: String,
    pub as_of: Timestamp,
}

impl ReportScopeDto {
    pub fn device(now: pos_domain::Timestamp) -> Self {
        Self {
            scope: "device".into(),
            as_of: now,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SalesFiguresDto {
    pub sales_count: u32,
    pub gross: Money,
    pub line_discounts: Money,
    pub order_discounts: Money,
    pub discounts: Money,
    /// Less what returns gave back of them; part of the sales total and of the net.
    pub service_charge: Money,
    pub levy: Money,
    pub tax: Money,
    pub rounding: Money,
    pub sales_total: Money,
    pub returns_count: u32,
    pub refunds: Money,
    pub refunded_tax: Money,
    pub net_incl_tax: Money,
    pub net_excl_tax: Money,
}

impl SalesFiguresDto {
    fn from_figures(f: &pos_application::reports::SalesFigures) -> Self {
        Self {
            sales_count: f.sales_count,
            gross: f.gross,
            line_discounts: f.line_discounts,
            order_discounts: f.order_discounts,
            discounts: f.discounts(),
            service_charge: f.service_charge,
            levy: f.levy,
            tax: f.tax,
            rounding: f.rounding,
            sales_total: f.sales_total,
            returns_count: f.returns_count,
            refunds: f.refunds,
            refunded_tax: f.refunded_tax,
            net_incl_tax: f.net_incl_tax(),
            net_excl_tax: f.net_excl_tax(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayFiguresDto {
    pub date: String,
    pub figures: SalesFiguresDto,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SalesSummaryDto {
    pub days: Vec<DayFiguresDto>,
    pub total: SalesFiguresDto,
    /// Gross is tax-inclusive when true.
    pub prices_include_tax: bool,
    pub currency_exponent: u8,
    pub scope: ReportScopeDto,
}

impl SalesSummaryDto {
    pub fn from_summary(s: &pos_application::reports::SalesSummary, now: pos_domain::Timestamp) -> Self {
        Self {
            days: s
                .days
                .iter()
                .map(|d| DayFiguresDto {
                    date: d.date.to_string(),
                    figures: SalesFiguresDto::from_figures(&d.figures),
                })
                .collect(),
            total: SalesFiguresDto::from_figures(&s.total),
            prices_include_tax: s.prices_include_tax,
            currency_exponent: s.currency_exponent,
            scope: ReportScopeDto::device(now),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderMixRowDto {
    pub kind: TenderKind,
    /// `"operator"` (recorded by staff) or `"provider"` (confirmed by a payment integration).
    pub confirmation_source: String,
    pub count: u32,
    pub taken: Money,
    pub refund_count: u32,
    pub refunded: Money,
    pub net: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderMixDto {
    pub rows: Vec<TenderMixRowDto>,
    pub scope: ReportScopeDto,
}

impl TenderMixDto {
    pub fn from_rows(rows: &[pos_application::reports::TenderMixRow], now: pos_domain::Timestamp) -> Self {
        Self {
            rows: rows
                .iter()
                .map(|r| TenderMixRowDto {
                    kind: r.kind,
                    confirmation_source: r.confirmation_source.clone(),
                    count: r.count,
                    taken: r.taken,
                    refund_count: r.refund_count,
                    refunded: r.refunded,
                    net: r.net(),
                })
                .collect(),
            scope: ReportScopeDto::device(now),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TopByDto {
    Quantity,
    Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopProductDto {
    pub look: Look,
    pub variant_id: VariantId,
    pub name: String,
    pub label: String,
    pub quantity: Quantity,
    pub value: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopProductsDto {
    pub rows: Vec<TopProductDto>,
    pub scope: ReportScopeDto,
}

impl TopProductsDto {
    pub fn from_rows(rows: &[pos_application::reports::TopProductRow], now: pos_domain::Timestamp) -> Self {
        Self {
            rows: rows
                .iter()
                .map(|r| TopProductDto {
                    look: r.look,
                    variant_id: r.variant_id,
                    name: r.name.clone(),
                    label: r.label.clone(),
                    quantity: r.quantity,
                    value: r.value,
                })
                .collect(),
            scope: ReportScopeDto::device(now),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockRowDto {
    pub look: Look,
    pub variant_id: VariantId,
    pub name: String,
    pub label: String,
    pub sku: Option<String>,
    pub shelf: Option<String>,
    pub unit: Unit,
    pub sellable: Quantity,
    pub damaged: Quantity,
    pub low_stock_threshold: Option<Quantity>,
    /// `"ok"`, `"low"` or `"negative"`.
    pub status: String,
    pub last_movement_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockReportDto {
    pub rows: Vec<StockRowDto>,
    pub scope: ReportScopeDto,
}

impl StockReportDto {
    pub fn from_rows(rows: &[pos_application::reports::StockRow], now: pos_domain::Timestamp) -> Self {
        Self {
            rows: rows
                .iter()
                .map(|r| StockRowDto {
                    look: r.look,
                    variant_id: r.variant_id,
                    name: r.name.clone(),
                    label: r.label.clone(),
                    sku: r.sku.clone(),
                    shelf: r.shelf.clone(),
                    unit: r.unit,
                    sellable: r.sellable,
                    damaged: r.damaged,
                    low_stock_threshold: r.low_stock_threshold,
                    status: r.status.as_str().into(),
                    last_movement_at: r.last_movement_at,
                })
                .collect(),
            scope: ReportScopeDto::device(now),
        }
    }
}

// ---------- receipt PDF (E13-T04) ----------

/// `receipt`: the receipt as printed, on the till's paper width; `a4`: an A4 page.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfPaperDto {
    Receipt,
    A4,
}

impl PdfPaperDto {
    pub fn into_domain(self) -> pos_application::receipts::PdfPaper {
        match self {
            PdfPaperDto::Receipt => pos_application::receipts::PdfPaper::Receipt,
            PdfPaperDto::A4 => pos_application::receipts::PdfPaper::A4,
        }
    }
}

/// A file saved where the user chose.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFileDto {
    pub path: String,
    pub file_name: String,
}

// ---------- CSV exports (E14-T04) ----------

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportDatasetDto {
    Transactions,
    Tenders,
    Returns,
    Products,
    Stock,
    SalesSummary,
    TenderMix,
    TopProducts,
    Vat,
    TaxInvoices,
}

impl ExportDatasetDto {
    pub fn into_domain(self) -> pos_application::export::Dataset {
        use pos_application::export::Dataset as D;
        match self {
            Self::Transactions => D::Transactions,
            Self::Tenders => D::Tenders,
            Self::Returns => D::Returns,
            Self::Products => D::Products,
            Self::Stock => D::Stock,
            Self::SalesSummary => D::SalesSummary,
            Self::TenderMix => D::TenderMix,
            Self::TopProducts => D::TopProducts,
            Self::Vat => D::Vat,
            Self::TaxInvoices => D::TaxInvoices,
        }
    }
}

/// The VAT of a period by rate, and the tax invoices issued in it (REP-009).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VatReportDto {
    pub scope: ReportScopeDto,
    pub currency_exponent: u8,
    /// Off: the shop is not registered for VAT now.
    pub registered: bool,
    /// The highest rate first.
    pub rows: Vec<VatRowDto>,
    /// Sold without any tax, less what came back of it.
    pub untaxed: Money,
    /// All of the rows together, what has two taxes counted once; it has no name and no rate.
    pub total: VatRowDto,
    pub invoices: Vec<TaxInvoiceRowDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VatRowDto {
    pub name: String,
    pub rate_ppm: u32,
    /// Excluding the tax.
    pub taxable: Money,
    pub tax: Money,
    pub refunded_taxable: Money,
    pub refunded_tax: Money,
    /// Both of them: what the buyers got back.
    pub refunded: Money,
    pub net_taxable: Money,
    pub net_tax: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxInvoiceRowDto {
    pub sale_id: SaleId,
    pub number: String,
    pub issued_on: String,
    pub purchaser_tin: String,
    pub purchaser_name: String,
    pub receipt_number: String,
    /// Excluding VAT.
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    /// Brought back since: the buyer is owed a credit note for it.
    pub refunded_vat: Money,
}

impl VatReportDto {
    pub fn from_report(
        r: pos_application::reports::VatReport,
        now: pos_domain::Timestamp,
    ) -> Result<Self, ApiError> {
        use pos_application::reports::VatRow;
        let less = |a: Money, b: Money| a.checked_sub(b).map_err(|e| ApiError::from_error(&e));
        let plus = |a: Money, b: Money| a.checked_add(b).map_err(|e| ApiError::from_error(&e));
        let sum = |of: fn(&VatRow) -> Money| {
            Money::checked_sum(r.rows.iter().map(of)).map_err(|e| ApiError::from_error(&e))
        };
        let total = VatRow {
            name: String::new(),
            rate_ppm: 0,
            taxable: r.taxable,
            tax: sum(|v| v.tax)?,
            refunded_taxable: r.refunded_taxable,
            refunded_tax: sum(|v| v.refunded_tax)?,
        };
        let row = |v: VatRow| -> Result<VatRowDto, ApiError> {
            Ok(VatRowDto {
                net_taxable: less(v.taxable, v.refunded_taxable)?,
                net_tax: less(v.tax, v.refunded_tax)?,
                refunded: plus(v.refunded_taxable, v.refunded_tax)?,
                name: v.name,
                rate_ppm: v.rate_ppm,
                taxable: v.taxable,
                tax: v.tax,
                refunded_taxable: v.refunded_taxable,
                refunded_tax: v.refunded_tax,
            })
        };
        Ok(Self {
            scope: ReportScopeDto::device(now),
            currency_exponent: r.currency_exponent,
            registered: r.registered,
            untaxed: less(r.untaxed, r.refunded_untaxed)?,
            total: row(total)?,
            rows: r.rows.into_iter().map(row).collect::<Result<_, _>>()?,
            invoices: r
                .invoices
                .into_iter()
                .map(|i| TaxInvoiceRowDto {
                    sale_id: i.sale_id,
                    number: i.number,
                    issued_on: i.issued_on.to_string(),
                    purchaser_tin: i.purchaser_tin,
                    purchaser_name: i.purchaser_name,
                    receipt_number: i.receipt_number,
                    value: i.value,
                    vat: i.vat,
                    total: i.total,
                    refunded_vat: i.refunded_vat,
                })
                .collect(),
        })
    }
}

/// What to order (INV-012).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToOrderDto {
    pub scope: ReportScopeDto,
    /// The most urgent first.
    pub rows: Vec<ToOrderRowDto>,
    /// Everyone something is to be ordered from, whoever was asked for.
    pub suppliers: Vec<String>,
    /// What the rows cost about, where the shop knows what things cost.
    pub cost: Option<Money>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToOrderRowDto {
    pub variant_id: VariantId,
    pub look: Look,
    pub name: String,
    pub label: String,
    pub sku: Option<String>,
    pub shelf: Option<String>,
    /// Who it last came from.
    pub supplier: Option<String>,
    pub unit: Unit,
    pub on_hand: Quantity,
    /// Rounded for reading: "14", "0.3".
    pub a_week: String,
    /// Whole days until there is none; `null` where it does not sell.
    pub days_left: Option<u32>,
    pub order: Quantity,
    pub cost: Option<Money>,
}

impl ToOrderDto {
    pub fn from_list(l: pos_application::ordering::ToOrder, now: pos_domain::Timestamp) -> Self {
        Self {
            scope: ReportScopeDto::device(now),
            cost: l.cost,
            suppliers: l.suppliers,
            rows: l
                .rows
                .into_iter()
                .map(|r| ToOrderRowDto {
                    cost: r.cost(),
                    on_hand: r.item.selling.on_hand,
                    a_week: pos_application::ordering::a_week(r.advice.a_week.milli()),
                    days_left: r.advice.days_left,
                    order: r.advice.order,
                    variant_id: r.item.variant_id,
                    look: r.item.look,
                    name: r.item.name,
                    label: r.item.label,
                    sku: r.item.sku,
                    shelf: r.item.shelf,
                    supplier: r.item.supplier,
                    unit: r.item.unit,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResultDto {
    /// Where the file was saved.
    pub path: String,
    pub file_name: String,
    pub rows: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockHistoryDto {
    pub movement_id: pos_domain::MovementId,
    pub local_time: String,
    pub movement_type: String,
    /// `sellable` or `damaged`.
    pub bucket: String,
    pub delta: Quantity,
    /// `sale`, `return` or `inventory_document`.
    pub source_type: String,
    pub source_id: String,
    /// The receipt, return or document number.
    pub source_number: String,
    pub actor_name: String,
}

impl StockHistoryDto {
    pub fn list(rows: &[pos_application::records::StockHistoryRow]) -> Vec<Self> {
        rows.iter()
            .map(|r| Self {
                movement_id: r.movement_id,
                local_time: r.local_time.clone(),
                movement_type: r.movement_type.clone(),
                bucket: r.bucket.clone(),
                delta: r.delta,
                source_type: r.source_type.clone(),
                source_id: r.source_id.clone(),
                source_number: r.source_number.clone(),
                actor_name: r.actor_name.clone(),
            })
            .collect()
    }
}

/// A posted stock document, opened from a history row or an audit entry.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockDocumentDto {
    pub document_id: pos_domain::InventoryDocumentId,
    pub document_no: String,
    /// `opening`, `receipt`, `adjustment` or `write_off`.
    pub doc_type: String,
    pub reason: Option<String>,
    pub supplier_name: Option<String>,
    pub reference: Option<String>,
    pub note: Option<String>,
    pub local_time: String,
    pub actor_name: String,
    pub approver_name: Option<String>,
    pub lines: Vec<StockDocumentLineDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockDocumentLineDto {
    pub look: Look,
    pub variant_id: VariantId,
    pub name: String,
    pub sku: Option<String>,
    pub movement_type: String,
    /// `sellable` or `damaged`.
    pub bucket: String,
    pub delta: Quantity,
    pub unit_cost: Option<Money>,
}

impl StockDocumentDto {
    pub fn from_view(d: pos_application::records::StockDocumentView) -> Self {
        Self {
            document_id: d.document_id,
            document_no: d.document_no,
            doc_type: d.doc_type,
            reason: d.reason,
            supplier_name: d.supplier_name,
            reference: d.reference,
            note: d.note,
            local_time: d.local_time,
            actor_name: d.actor_name,
            approver_name: d.approver_name,
            lines: d
                .lines
                .into_iter()
                .map(|l| StockDocumentLineDto {
                    look: l.look,
                    variant_id: l.variant_id,
                    name: l.name,
                    sku: l.sku,
                    movement_type: l.movement_type,
                    bucket: l.bucket,
                    delta: l.delta,
                    unit_cost: l.unit_cost,
                })
                .collect(),
        }
    }
}

// ---------- audit viewer (E15-T01) ----------

#[derive(Clone, Debug, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditFilterDto {
    /// An exact action (`sale.completed`) or a group ending in `.` (`cart.`).
    pub action: Option<String>,
    pub user_id: Option<UserId>,
    /// Business dates, `YYYY-MM-DD`, inclusive.
    pub from: Option<String>,
    pub to: Option<String>,
}

impl AuditFilterDto {
    pub fn into_filter(self) -> Result<pos_application::audit_log::AuditFilter, ApiError> {
        let date =
            |field: &str, v: Option<String>| -> Result<Option<pos_domain::time::BusinessDate>, ApiError> {
                match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    None => Ok(None),
                    Some(s) => s.parse().map(Some).map_err(|_| invalid(field, s)),
                }
            };
        Ok(pos_application::audit_log::AuditFilter {
            action: self.action,
            user: self.user_id,
            from: date("from", self.from)?,
            to: date("to", self.to)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditRowDto {
    pub audit_id: String,
    pub local_time: String,
    pub action: String,
    pub actor_name: Option<String>,
    pub approver_name: Option<String>,
    pub entity_type: String,
    pub entity_id: String,
    /// A receipt, return, document or session number, a staff or product name.
    pub entity_label: Option<String>,
    /// The details as recorded (JSON).
    pub metadata: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditPageDto {
    pub rows: Vec<AuditRowDto>,
    pub next: Option<String>,
}

impl AuditPageDto {
    pub fn from_page(p: pos_application::audit_log::AuditPage) -> Self {
        Self {
            rows: p
                .rows
                .into_iter()
                .map(|r| AuditRowDto {
                    audit_id: r.audit_id,
                    local_time: r.local_time,
                    action: r.action,
                    actor_name: r.actor_name,
                    approver_name: r.approver_name,
                    entity_type: r.entity_type,
                    entity_id: r.entity_id,
                    entity_label: r.entity_label,
                    metadata: r.metadata,
                })
                .collect(),
            next: p.next,
        }
    }
}

// ---------- settings (E04-T03) ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SettingKindDto {
    Bool,
    Int {
        min: i32,
        max: i32,
    },
    /// Parts per million (100000 = 10%).
    Ppm,
    /// One of these JSON values.
    Choice {
        options: Vec<serde_json::Value>,
    },
    Lines {
        max_lines: u32,
        max_chars: u32,
    },
    /// The shop's payment QR code, or `null`.
    PaymentCode,
    /// Product ids in an order made elsewhere: not shown with the settings.
    Products,
    /// A category's id, or `null`.
    Category,
    /// A colour's name, or `#rrggbb`.
    Colour,
    /// Another rate from a day on: `{"ppm": 25000, "from": "2027-01-01"}`, or `null`.
    RateChange,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingDto {
    pub key: String,
    pub group: String,
    pub label: String,
    pub help: String,
    pub kind: SettingKindDto,
    pub value: serde_json::Value,
    /// Pass back as `baseVersion` when changing it.
    pub version: u32,
}

impl SettingDto {
    pub fn from_value(v: &pos_application::settings::SettingValue) -> Result<Self, ApiError> {
        use pos_application::settings::SettingKind as K;
        let d = v.def;
        Ok(Self {
            key: d.key.into(),
            group: d.group.into(),
            label: d.label.into(),
            help: d.help.into(),
            kind: match d.kind {
                K::PaymentCode => SettingKindDto::PaymentCode,
                K::Products { .. } => SettingKindDto::Products,
                K::Category => SettingKindDto::Category,
                K::RateChange => SettingKindDto::RateChange,
                K::Colour => SettingKindDto::Colour,
                K::Bool => SettingKindDto::Bool,
                K::Int { min, max } => SettingKindDto::Int {
                    min: i32::try_from(min).map_err(ApiError::internal)?,
                    max: i32::try_from(max).map_err(ApiError::internal)?,
                },
                K::Ppm => SettingKindDto::Ppm,
                K::Choice(o) => SettingKindDto::Choice {
                    options: o
                        .iter()
                        .map(|json| serde_json::from_str(json))
                        .collect::<Result<_, _>>()
                        .map_err(ApiError::internal)?,
                },
                K::Lines { max_lines, max_chars } => SettingKindDto::Lines {
                    max_lines: u32::try_from(max_lines).map_err(ApiError::internal)?,
                    max_chars: u32::try_from(max_chars).map_err(ApiError::internal)?,
                },
            },
            value: v.value.clone(),
            version: version_out(v.version)?,
        })
    }
}

/// What the till needs from the settings, for anyone signed in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesDto {
    /// What the shop sells: `"other"`, `"cafe"`, `"restaurant"`, `"grocery"`, `"fashion"`,
    /// `"beauty"`, `"hardware"` or `"services"`.
    pub shop_kind: String,
    /// `"Enter"`, `"Tab"` or `"none"`.
    pub scanner_suffix: String,
    pub scanner_max_key_gap_ms: u32,
    /// 0: never lock.
    pub lock_timeout_secs: u32,
    /// Beep with a not-found or refusal message (E07-T04).
    pub error_sound: bool,
    /// The shop's payment QR code (`pos_domain::payment_qr`).
    pub payment_qr: Option<String>,
    /// Ask when more than this many of an item are typed; 0: never.
    pub ask_above_quantity: u32,
    /// Tables, takeaway, notes, extras and the kitchen: a restaurant or a cafe, or switched on.
    pub orders: bool,
    /// A printer makes tickets for the kitchen or the bar.
    pub kitchen: bool,
    pub tables: Vec<String>,
    /// Notes to choose from.
    pub notes: Vec<String>,
    /// The category of the products that go on other items.
    pub extras_category: Option<CategoryId>,
}

// ---------- categories and tax configuration (E06-T05) ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryDto {
    pub category_id: CategoryId,
    pub parent_id: Option<CategoryId>,
    pub name: String,
    pub archived: bool,
    pub version: u32,
    /// Chosen by hand; `None` is automatic.
    pub icon: Option<Glyph>,
    pub colour: Option<Tint>,
}

impl CategoryDto {
    pub fn from_record(r: &pos_application::records::CategoryRecord) -> Result<Self, ApiError> {
        Ok(Self {
            category_id: r.category_id,
            parent_id: r.parent_id,
            name: r.name.clone(),
            archived: r.archived,
            version: version_out(r.version)?,
            icon: r.icon,
            colour: r.colour,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxRateConfigDto {
    pub tax_rate_id: pos_domain::TaxRateId,
    pub name: String,
    pub rate_ppm: u32,
    /// Business date, inclusive; `null`: always.
    pub from: Option<String>,
    /// Business date, exclusive; `null`: open.
    pub to: Option<String>,
    pub archived: bool,
    pub version: u32,
}

impl TaxRateConfigDto {
    pub fn from_record(r: &pos_application::records::TaxRateRecord) -> Result<Self, ApiError> {
        Ok(Self {
            tax_rate_id: r.tax_rate_id,
            name: r.name.clone(),
            rate_ppm: r.rate.ppm(),
            from: r.effective_from.map(|d| d.to_string()),
            to: r.effective_to.map(|d| d.to_string()),
            archived: r.archived,
            version: version_out(r.version)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxCategoryConfigDto {
    pub tax_category_id: TaxCategoryId,
    pub name: String,
    pub is_default: bool,
    pub rate_ids: Vec<pos_domain::TaxRateId>,
    pub archived: bool,
    pub version: u32,
}

impl TaxCategoryConfigDto {
    pub fn from_record(r: &pos_application::records::TaxCategoryRecord) -> Result<Self, ApiError> {
        Ok(Self {
            tax_category_id: r.tax_category_id,
            name: r.name.clone(),
            is_default: r.is_default,
            rate_ids: r.rate_ids.clone(),
            archived: r.archived,
            version: version_out(r.version)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxConfigDto {
    pub rates: Vec<TaxRateConfigDto>,
    pub categories: Vec<TaxCategoryConfigDto>,
}

pub fn opt_date(field: &str, v: Option<String>) -> Result<Option<pos_domain::time::BusinessDate>, ApiError> {
    match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => s.parse().map(Some).map_err(|_| invalid(field, s)),
    }
}

// ---------- business profile (E04-T03) ----------

/// The business details printed on receipts and this till's name. Country, time zone,
/// currency and tax mode are shown but fixed after setup.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusinessProfileDto {
    pub name: String,
    pub legal_name: Option<String>,
    pub tax_registration_no: Option<String>,
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub register_name: String,
    pub register_code: String,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub prices_include_tax: bool,
    pub business_version: u32,
    pub register_version: u32,
    /// A logo is set (SET-001); `business_logo_get` returns it.
    pub has_logo: bool,
}

impl BusinessProfileDto {
    pub fn from_view(v: &pos_application::config::ProfileView) -> Result<Self, ApiError> {
        let b = &v.business;
        Ok(Self {
            name: b.name.clone(),
            legal_name: b.legal_name.clone(),
            tax_registration_no: b.tax_registration_no.clone(),
            address_lines: v.address_lines(),
            phone: b.phone.clone(),
            email: b.email.clone(),
            register_name: v.register.name.clone(),
            register_code: v.register.code.clone(),
            country_code: b.country_code.clone(),
            timezone: b.timezone.clone(),
            currency_code: b.currency.code.to_string(),
            prices_include_tax: b.prices_include_tax,
            business_version: version_out(b.version)?,
            register_version: version_out(v.register.version)?,
            has_logo: b.logo_path.is_some(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusinessProfileInputDto {
    pub name: String,
    pub legal_name: Option<String>,
    pub tax_registration_no: Option<String>,
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub register_name: String,
}

impl BusinessProfileInputDto {
    pub fn into_domain(self) -> pos_domain::catalog::config::BusinessProfile {
        pos_domain::catalog::config::BusinessProfile {
            name: self.name,
            legal_name: self.legal_name,
            tax_registration_no: self.tax_registration_no,
            address_lines: self.address_lines,
            phone: self.phone,
            email: self.email,
            register_name: self.register_name,
        }
    }
}

// ---------- products CSV import (E06-T07) ----------

/// The file column (0-based) chosen for a meaning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingEntryDto {
    pub column: pos_domain::catalog::import::Column,
    pub index: u32,
}

pub fn mapping_out(m: &pos_domain::catalog::import::Mapping) -> Vec<MappingEntryDto> {
    m.iter()
        .map(|(c, i)| MappingEntryDto {
            column: *c,
            index: u32::try_from(*i).unwrap_or(u32::MAX),
        })
        .collect()
}

pub fn mapping_in(m: Vec<MappingEntryDto>) -> pos_domain::catalog::import::Mapping {
    m.into_iter().map(|e| (e.column, e.index as usize)).collect()
}

/// The file as read: its columns, the first rows, and the suggested mapping.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewDto {
    pub job_id: pos_domain::ImportJobId,
    pub file_name: String,
    /// `utf8`, `utf8_bom` or `windows1252`.
    pub encoding: String,
    pub delimiter: String,
    pub header: Vec<String>,
    pub sample: Vec<Vec<String>>,
    pub total_rows: u32,
    pub mapping: Vec<MappingEntryDto>,
}

impl ImportPreviewDto {
    pub fn from_preview(p: pos_application::import::ImportPreview) -> Self {
        Self {
            job_id: p.job_id,
            file_name: p.file_name,
            encoding: serde_json::to_value(p.encoding)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            delimiter: if p.delimiter == '\t' {
                "tab".into()
            } else {
                p.delimiter.to_string()
            },
            header: p.header,
            sample: p.sample,
            total_rows: p.total_rows,
            mapping: mapping_out(&p.mapping),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnDuplicateDto {
    Skip,
    Update,
    Error,
}

impl OnDuplicateDto {
    pub fn into_domain(self) -> pos_application::import::OnDuplicate {
        match self {
            OnDuplicateDto::Skip => pos_application::import::OnDuplicate::Skip,
            OnDuplicateDto::Update => pos_application::import::OnDuplicate::Update,
            OnDuplicateDto::Error => pos_application::import::OnDuplicate::Error,
        }
    }
}

/// A row that will not be imported, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProblemDto {
    /// Line of the file (the header is line 1).
    pub line: u32,
    /// `error`, `duplicate_in_file` or `duplicate_existing`.
    pub status: String,
    pub errors: Vec<pos_domain::catalog::import::RowError>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummaryDto {
    pub total_rows: u32,
    pub valid_rows: u32,
    pub error_rows: u32,
    pub duplicate_rows: u32,
    pub skipped_rows: u32,
    pub products_to_create: u32,
    pub products_to_update: u32,
    /// Categories the shop does not have yet: the import makes them.
    pub new_categories: Vec<String>,
    /// Rows that set the opening stock.
    pub stock_rows: u32,
    /// Rows with a stock figure for something whose stock the shop counts already: left out.
    pub stock_kept: u32,
    /// The first 200 problems; the error report has them all.
    pub problems: Vec<ImportProblemDto>,
}

impl ImportSummaryDto {
    pub fn from_summary(s: pos_application::import::ImportSummary) -> Self {
        Self {
            total_rows: s.total_rows,
            valid_rows: s.valid_rows,
            error_rows: s.error_rows,
            duplicate_rows: s.duplicate_rows,
            skipped_rows: s.skipped_rows,
            products_to_create: s.products_to_create,
            products_to_update: s.products_to_update,
            new_categories: s.new_categories,
            stock_rows: s.stock_rows,
            stock_kept: s.stock_kept,
            problems: s
                .problems
                .into_iter()
                .map(|p| ImportProblemDto {
                    line: p.line,
                    status: p.status.code().to_owned(),
                    errors: p.errors,
                })
                .collect(),
        }
    }
}

/// A commit's progress: rows written of rows to write.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgressDto {
    pub rows_done: u32,
    pub rows_total: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCommitDto {
    pub products_created: u32,
    pub products_updated: u32,
    pub rows_committed: u32,
    pub categories_created: u32,
    pub stock_set: u32,
    pub stock_kept: u32,
}

/// How a consolidated report is grouped (E14-T05).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudGroupByDto {
    Day,
    Register,
    Tender,
}

impl From<CloudGroupByDto> for pos_sync::reports::GroupBy {
    fn from(g: CloudGroupByDto) -> Self {
        match g {
            CloudGroupByDto::Day => Self::Day,
            CloudGroupByDto::Register => Self::Register,
            CloudGroupByDto::Tender => Self::Tender,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudReportRowDto {
    /// The date, the register's id or the tender kind.
    pub key: String,
    pub label: String,
    pub sales_count: u32,
    /// What the sales came to (after discounts, with tax).
    pub sales: Money,
    pub tax: Money,
    pub discount: Money,
    pub returns_count: u32,
    pub refunds: Money,
    pub net: Money,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRegisterDto {
    pub code: String,
    pub name: String,
    /// RFC 3339.
    pub last_ack_at: Option<String>,
    pub pending_known: bool,
    pub current: bool,
}

/// All registers, from the cloud (E14-T05, PRD §15). `freshness` is `fully_synchronized`,
/// `partial` (`unsyncedRegisters` may hold data these figures lack; `lastSyncedAt` is the
/// oldest of their last confirmations) or `stale` (the cloud was out of reach: these are the
/// figures fetched at `fetchedAt`; `staleReason` says why).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSalesReportDto {
    pub group_by: String,
    pub from: String,
    pub to: String,
    pub currency_exponent: u8,
    pub rows: Vec<CloudReportRowDto>,
    pub total: CloudReportRowDto,
    pub freshness: String,
    pub unsynced_registers: u32,
    pub last_synced_at: Option<String>,
    pub stale_reason: Option<String>,
    /// RFC 3339: when the cloud made the report, and when this register fetched it.
    pub as_of: String,
    pub fetched_at: String,
    pub registers: Vec<CloudRegisterDto>,
}

impl CloudSalesReportDto {
    pub fn from_report(r: &pos_application::cloud_reports::CloudSalesReport) -> Self {
        use pos_application::cloud_reports::Freshness;
        let n = |v: i64| u32::try_from(v).unwrap_or(0);
        let row = |x: &pos_sync::reports::SalesReportRow| CloudReportRowDto {
            key: x.key.clone(),
            label: x.label.clone(),
            sales_count: n(x.sales_count),
            sales: Money::from_minor(x.gross_minor),
            tax: Money::from_minor(x.tax_minor),
            discount: Money::from_minor(x.discount_minor),
            returns_count: n(x.returns_count),
            refunds: Money::from_minor(x.refunds_minor),
            net: Money::from_minor(x.net_minor),
        };
        let rows = &r.report.rows;
        let sum = |f: fn(&pos_sync::reports::SalesReportRow) -> i64| rows.iter().map(f).sum::<i64>();
        let total = CloudReportRowDto {
            key: "total".into(),
            label: "Total".into(),
            sales_count: n(sum(|x| x.sales_count)),
            sales: Money::from_minor(sum(|x| x.gross_minor)),
            tax: Money::from_minor(sum(|x| x.tax_minor)),
            discount: Money::from_minor(sum(|x| x.discount_minor)),
            returns_count: n(sum(|x| x.returns_count)),
            refunds: Money::from_minor(sum(|x| x.refunds_minor)),
            net: Money::from_minor(sum(|x| x.net_minor)),
        };
        let (freshness, unsynced, last_synced, stale_reason) = match &r.freshness {
            Freshness::FullySynchronized => ("fully_synchronized", 0, None, None),
            Freshness::Partial {
                unsynced,
                last_synced,
            } => ("partial", *unsynced, last_synced.clone(), None),
            Freshness::Stale { reason } => {
                let c = &r.report.completeness;
                (
                    "stale",
                    c.unsynced(),
                    c.last_synced().map(str::to_owned),
                    Some(reason.as_str().to_owned()),
                )
            }
        };
        Self {
            group_by: serde_json::to_value(r.report.group_by)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            from: r.report.from.clone(),
            to: r.report.to.clone(),
            currency_exponent: r.report.currency_exponent,
            rows: rows.iter().map(row).collect(),
            total,
            freshness: freshness.into(),
            unsynced_registers: u32::try_from(unsynced).unwrap_or(u32::MAX),
            last_synced_at: last_synced,
            stale_reason,
            as_of: r.report.as_of.clone(),
            fetched_at: r.fetched_at.to_rfc3339(),
            registers: r
                .report
                .completeness
                .registers
                .iter()
                .map(|c| CloudRegisterDto {
                    code: c.code.clone(),
                    name: c.name.clone(),
                    last_ack_at: c.last_ack_at.clone(),
                    pending_known: c.pending_known,
                    current: c.current,
                })
                .collect(),
        }
    }
}

// ---------- deals ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DealDto {
    pub deal_id: pos_domain::DealId,
    pub name: String,
    pub offer: pos_domain::deals::Offer,
    pub items: Vec<DealItemDto>,
    pub first_day: Option<pos_domain::BusinessDate>,
    pub last_day: Option<pos_domain::BusinessDate>,
    pub active: bool,
    /// Some way of using it sells for less than the goods cost.
    pub below_cost: bool,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DealItemDto {
    pub product_id: ProductId,
    /// How many a set holds; 1 in the other deals.
    pub quantity: u32,
    /// Empty when the product is not on this till.
    pub name: String,
    pub look: Look,
}

/// What a deal shall be. `items`: any of the products, or what a set holds.
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DealInputDto {
    pub name: String,
    pub offer: pos_domain::deals::Offer,
    pub items: Vec<pos_domain::deals::DealItem>,
    pub first_day: Option<pos_domain::BusinessDate>,
    pub last_day: Option<pos_domain::BusinessDate>,
    pub active: bool,
}

impl DealInputDto {
    pub fn into_domain(self) -> pos_domain::deals::DealInput {
        pos_domain::deals::DealInput {
            name: self.name,
            offer: self.offer,
            items: self.items,
            first_day: self.first_day,
            last_day: self.last_day,
            active: self.active,
        }
    }
}

impl DealDto {
    pub fn from_deal(
        d: &pos_domain::deals::Deal,
        products: &BTreeMap<ProductId, pos_application::config::DealProduct>,
    ) -> Result<Self, ApiError> {
        let worth = |id| products.get(&id).map(|p| p.worth).unwrap_or_default();
        Ok(Self {
            below_cost: d.sells_below_cost(worth),
            deal_id: d.id,
            name: d.name.clone(),
            offer: d.offer,
            items: d
                .items
                .iter()
                .map(|i| {
                    let (name, look) = products.get(&i.product_id).map_or_else(
                        || (String::new(), Look::from_name("")),
                        |p| (p.name.clone(), p.look),
                    );
                    DealItemDto {
                        product_id: i.product_id,
                        quantity: i.quantity,
                        name,
                        look,
                    }
                })
                .collect(),
            first_day: d.first_day,
            last_day: d.last_day,
            active: d.active,
            version: version_out(d.version)?,
        })
    }
}
