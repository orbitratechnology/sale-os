//! The shop setup file: how a shop is set up, for the next shop to start with (ADR-044,
//! `docs/setup-file.md`).
//!
//! It holds what someone chose and nothing that happened: the kind of shop, its settings, taxes,
//! categories, products and deals. What belongs to one shop alone stays out: who it is, who works
//! there, what it sold, and above all its bank's QR code, or the money of one shop would go to
//! another.
//!
//! Nothing in it has an id. Things name each other by their place in the file's lists, and get ids
//! of their own in the new shop.

use crate::config::ConfigQueries;
use crate::context::{AppError, CommandContext};
use crate::queries::{CatalogQueries, ProductFilter, ProductStatusFilter};
use crate::records::{CategoryRecord, TaxCategoryRecord, TaxRateRecord};
use crate::settings::{self, EXTRAS_CATEGORY, QUICK_ORDER, SettingsQueries};
use pos_domain::catalog::config::{MAX_CATEGORY_DEPTH, RatePeriod, check_rate_period, clean_name};
use pos_domain::catalog::look::known;
use pos_domain::catalog::{
    BarcodeInput, BarcodeQualifier, Glyph, Product, ProductInput, ProductType, Symbology, Tint, Unit,
    Variant, VariantInput,
};
use pos_domain::deals::{Deal, DealInput, DealItem, Offer};
use pos_domain::{
    BusinessDate, BusinessId, CategoryId, Currency, DealId, ErrorCode, HasErrorCode, IdGenerator, Money,
    Permission, ProductId, Quantity, RatePpm, TaxCategoryId, TaxRateId, Timestamp, geo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// What the file says it is.
pub const FORMAT: &str = "sale-os-setup";
/// The form of the file. One with a higher number is from a newer Sale OS.
pub const FORMAT_VERSION: u32 = 1;

pub const MOST_PRODUCTS: usize = 50_000;
const MOST_VARIANTS: usize = 200_000;
const MOST_CATEGORIES: usize = 5_000;
const MOST_RATES: usize = 200;
const MOST_DEALS: usize = 5_000;

/// The place of something in the file's list of its kind.
pub type At = u32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShopSetup {
    pub format: String,
    pub format_version: u32,
    /// The app that wrote it.
    pub app_version: String,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub prices_include_tax: bool,
    /// Those that go along ([`travels`]), as they are stored.
    pub settings: BTreeMap<String, Value>,
    pub tax_rates: Vec<SetupRate>,
    pub tax_categories: Vec<SetupTaxCategory>,
    /// A category stands after the one it is in.
    pub categories: Vec<SetupCategory>,
    pub products: Vec<SetupProduct>,
    /// The quick items in their order, where someone arranged them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_order: Option<Vec<At>>,
    /// The category whose products go on other items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras_category: Option<At>,
    pub deals: Vec<SetupDeal>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupRate {
    pub name: String,
    pub rate_ppm: u32,
    pub from: Option<BusinessDate>,
    pub to: Option<BusinessDate>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupTaxCategory {
    pub name: String,
    pub is_default: bool,
    pub rates: Vec<At>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupCategory {
    pub name: String,
    pub parent: Option<At>,
    pub sort_order: i64,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub icon: Option<Glyph>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub colour: Option<Tint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupProduct {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub category: Option<At>,
    pub product_type: ProductType,
    pub unit: Unit,
    pub tax_category: At,
    pub quick: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub icon: Option<Glyph>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub colour: Option<Tint>,
    /// The first is the default one.
    pub variants: Vec<SetupVariant>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupVariant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
    pub price: Money,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wholesale_price: Option<Money>,
    /// Only where the owner chose to have it in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Money>,
    pub track_stock: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_stock_threshold: Option<Quantity>,
    pub scan_qty: Quantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shelf: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub barcodes: Vec<SetupBarcode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupBarcode {
    pub code: String,
    pub symbology: Symbology,
    pub qualifier: BarcodeQualifier,
    pub pack_qty: Quantity,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupDeal {
    pub name: String,
    pub offer: Offer,
    pub items: Vec<SetupDealItem>,
    pub first_day: Option<BusinessDate>,
    pub last_day: Option<BusinessDate>,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupDealItem {
    pub product: At,
    pub quantity: u32,
}

/// Whether a setting goes along in the file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Travels {
    Yes,
    /// It names products or a category, which have a field of their own in the file.
    ByPlace,
    /// It says something of this shop alone.
    No,
}

/// Every setting is in one of these lists, or it is not known here (a test sees to it).
pub fn travels(key: &str) -> Option<Travels> {
    Some(match key {
        QUICK_ORDER | EXTRAS_CATEGORY => Travels::ByPlace,
        // The bank's code, and lines people fill with the shop's name, address and telephone.
        settings::PAYMENT_QR
        | settings::DISPLAY_GREETING
        | "receipt.header_lines"
        | "receipt.footer_lines" => Travels::No,
        settings::SHOP_KIND
        | settings::BRAND_COLOUR
        | settings::DISPLAY_IDLE
        | "cart.ask_above_quantity"
        | "inventory.allow_negative"
        | "catalog.default_unit"
        | "catalog.default_track_stock"
        | "cash.require_session_for_sale"
        | "cash.blind_count"
        | "cash.rounding_increment"
        | "drawer.open_on_cash_sale"
        | "discount.cashier_max_ppm"
        | "discount.below_cost_needs_manager"
        | "prices.wholesale_needs_manager"
        | "returns.cashier_requires_approval"
        | "payments.cashier_external_tender"
        | "security.lock_timeout_secs"
        | "receipt.paper_width_mm"
        | "receipt.auto_print"
        | "receipt.names"
        | "scanner.variable_measure_rules"
        | "scanner.suffix"
        | "scanner.max_key_gap_ms"
        | "scanner.error_sound"
        | "tax.registered"
        | "charges.service_ppm"
        | "charges.service_change"
        | "charges.levy_ppm"
        | "charges.levy_change"
        | "orders.mode"
        | "orders.tables"
        | "orders.notes"
        | "orders.send_when_paid" => Travels::Yes,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SetupFileError {
    #[error("this is not a shop setup file")]
    NotOurs,
    #[error("the setup file is from a newer version of the app")]
    Newer,
    #[error("the setup file is damaged: {0}")]
    Damaged(String),
    #[error("the setup file is too large")]
    TooLarge,
}

impl HasErrorCode for SetupFileError {
    fn error_code(&self) -> ErrorCode {
        ErrorCode::ValidationFailed
    }
}

fn damaged(why: impl std::fmt::Display) -> SetupFileError {
    SetupFileError::Damaged(why.to_string())
}

/// A file that was read, with the photos of its products by their place.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupFile {
    pub setup: ShopSetup,
    pub photos: BTreeMap<At, Vec<u8>>,
}

/// What a file would bring, for someone to look at before anything is made.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub products: u32,
    pub photos: u32,
    pub categories: u32,
    pub deals: u32,
    pub tax_rates: u32,
    /// What goods cost is in it.
    pub costs: bool,
}

/// What is written for a new shop.
#[derive(Clone, Debug)]
pub(crate) struct Brought {
    pub settings: BTreeMap<String, Value>,
    pub rates: Vec<TaxRateRecord>,
    pub tax_categories: Vec<TaxCategoryRecord>,
    pub categories: Vec<CategoryRecord>,
    pub products: Vec<Product>,
    pub deals: Vec<Deal>,
}

impl ShopSetup {
    /// Reads the file's `setup.json`.
    pub fn from_json(json: &[u8]) -> Result<Self, SetupFileError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Says {
            format: String,
            format_version: u32,
        }
        // What it says it is comes first: a newer file has fields this version does not know.
        let says: Says = serde_json::from_slice(json).map_err(|_| SetupFileError::NotOurs)?;
        if says.format != FORMAT {
            return Err(SetupFileError::NotOurs);
        }
        if says.format_version > FORMAT_VERSION {
            return Err(SetupFileError::Newer);
        }
        serde_json::from_slice(json).map_err(damaged)
    }

    fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).and_then(Value::as_str)
    }

    pub fn shop_kind(&self) -> Option<&str> {
        self.setting(settings::SHOP_KIND)
    }

    pub fn colour(&self) -> Option<&str> {
        self.setting(settings::BRAND_COLOUR)
    }

    /// Makes of it what a new shop starts with, each thing checked as if someone had typed it.
    pub(crate) fn brought(
        &self,
        ids: &dyn IdGenerator,
        business_id: BusinessId,
        now: Timestamp,
    ) -> Result<Brought, SetupFileError> {
        if self.products.len() > MOST_PRODUCTS
            || self.products.iter().map(|p| p.variants.len()).sum::<usize>() > MOST_VARIANTS
            || self.categories.len() > MOST_CATEGORIES
            || self.tax_rates.len() > MOST_RATES
            || self.tax_categories.len() > MOST_RATES
            || self.deals.len() > MOST_DEALS
        {
            return Err(SetupFileError::TooLarge);
        }
        if !geo::is_country_code(&self.country_code) {
            return Err(damaged("its country"));
        }
        pos_domain::time::parse_time_zone(&self.timezone).map_err(damaged)?;
        Currency::from_iso(&self.currency_code).map_err(damaged)?;

        let rates = self.rates(ids, business_id, now)?;
        let tax_categories = self.tax_groups(ids, business_id, now, &rates)?;
        let categories = self.tree(ids, business_id, now)?;
        let products = self.goods(ids, &tax_categories, &categories)?;
        let deals = self.offers(ids, &products)?;
        let settings = self.chosen(&products, &categories)?;
        Ok(Brought {
            settings,
            rates,
            tax_categories,
            categories,
            products,
            deals,
        })
    }

    fn rates(
        &self,
        ids: &dyn IdGenerator,
        business_id: BusinessId,
        now: Timestamp,
    ) -> Result<Vec<TaxRateRecord>, SetupFileError> {
        let mut periods: Vec<RatePeriod> = Vec::new();
        let mut out = Vec::new();
        for r in &self.tax_rates {
            let record = TaxRateRecord {
                tax_rate_id: TaxRateId::generate(ids),
                business_id,
                name: clean_name(&r.name).map_err(damaged)?,
                rate: RatePpm::new(r.rate_ppm).map_err(damaged)?,
                effective_from: r.from,
                effective_to: r.to,
                archived: false,
                version: 1,
                created_at: now,
                updated_at: now,
            };
            let period = RatePeriod {
                id: record.tax_rate_id,
                name: record.name.clone(),
                from: r.from,
                to: r.to,
            };
            check_rate_period(&periods, &period).map_err(damaged)?;
            periods.push(period);
            out.push(record);
        }
        Ok(out)
    }

    fn tax_groups(
        &self,
        ids: &dyn IdGenerator,
        business_id: BusinessId,
        now: Timestamp,
        rates: &[TaxRateRecord],
    ) -> Result<Vec<TaxCategoryRecord>, SetupFileError> {
        if self.tax_categories.iter().filter(|c| c.is_default).count() != 1 {
            return Err(damaged("there must be one default tax category"));
        }
        self.tax_categories
            .iter()
            .map(|c| {
                let mut rate_ids = c
                    .rates
                    .iter()
                    .map(|at| there(rates, *at).map(|r| r.tax_rate_id))
                    .collect::<Result<Vec<_>, _>>()?;
                rate_ids.sort();
                rate_ids.dedup();
                Ok(TaxCategoryRecord {
                    tax_category_id: TaxCategoryId::generate(ids),
                    business_id,
                    name: clean_name(&c.name).map_err(damaged)?,
                    is_default: c.is_default,
                    rate_ids,
                    archived: false,
                    version: 1,
                    created_at: now,
                    updated_at: now,
                })
            })
            .collect()
    }

    fn tree(
        &self,
        ids: &dyn IdGenerator,
        business_id: BusinessId,
        now: Timestamp,
    ) -> Result<Vec<CategoryRecord>, SetupFileError> {
        let mut out: Vec<CategoryRecord> = Vec::with_capacity(self.categories.len());
        let mut depth: Vec<usize> = Vec::with_capacity(self.categories.len());
        for c in &self.categories {
            // The one it is in comes before it, so none can be inside itself.
            let parent = c.parent.map(|at| there(&out, at)).transpose()?;
            let level = match c.parent {
                None => 1,
                Some(at) => there(&depth, at)? + 1,
            };
            if level > MAX_CATEGORY_DEPTH {
                return Err(damaged("categories go too deep"));
            }
            let record = CategoryRecord {
                category_id: CategoryId::generate(ids),
                business_id,
                parent_id: parent.map(|p| p.category_id),
                name: clean_name(&c.name).map_err(damaged)?,
                sort_order: c.sort_order,
                icon: c.icon,
                colour: c.colour,
                archived: false,
                version: 1,
                created_at: now,
                updated_at: now,
            };
            out.push(record);
            depth.push(level);
        }
        Ok(out)
    }

    fn goods(
        &self,
        ids: &dyn IdGenerator,
        tax_categories: &[TaxCategoryRecord],
        categories: &[CategoryRecord],
    ) -> Result<Vec<Product>, SetupFileError> {
        // A code belongs to one product of the shop (CAT-004).
        let (mut codes, mut skus) = (HashSet::new(), HashSet::new());
        self.products
            .iter()
            .map(|p| {
                let category = p.category.map(|at| there(categories, at)).transpose()?;
                let tax = there(tax_categories, p.tax_category)?;
                let product = Product::create(
                    ProductInput {
                        name: p.name.clone(),
                        other_name: p.other_name.clone(),
                        description: p.description.clone(),
                        category_id: category.map(|c| c.category_id),
                        product_type: p.product_type,
                        unit: p.unit,
                        tax_category_id: tax.tax_category_id,
                        quick_select: p.quick,
                        icon: p.icon,
                        colour: p.colour,
                        variants: p.variants.iter().map(SetupVariant::input).collect(),
                    },
                    ids,
                )
                .map_err(damaged)?;
                for v in &product.variants {
                    for b in &v.barcodes {
                        if !codes.insert(b.value.clone()) {
                            return Err(damaged("a barcode is on two products"));
                        }
                    }
                    if let Some(sku) = &v.sku
                        && !skus.insert(sku.to_lowercase())
                    {
                        return Err(damaged("a product code is on two products"));
                    }
                }
                Ok(product)
            })
            .collect()
    }

    fn offers(&self, ids: &dyn IdGenerator, products: &[Product]) -> Result<Vec<Deal>, SetupFileError> {
        self.deals
            .iter()
            .map(|d| {
                let items = d
                    .items
                    .iter()
                    .map(|i| {
                        Ok(DealItem {
                            product_id: there(products, i.product)?.id,
                            quantity: i.quantity,
                        })
                    })
                    .collect::<Result<Vec<_>, SetupFileError>>()?;
                let input = DealInput {
                    name: d.name.clone(),
                    offer: d.offer,
                    items,
                    first_day: d.first_day,
                    last_day: d.last_day,
                    active: d.active,
                }
                .checked()
                .map_err(damaged)?;
                Ok(Deal {
                    id: DealId::generate(ids),
                    name: input.name,
                    offer: input.offer,
                    items: input.items,
                    first_day: input.first_day,
                    last_day: input.last_day,
                    active: input.active,
                    version: 1,
                })
            })
            .collect()
    }

    fn chosen(
        &self,
        products: &[Product],
        categories: &[CategoryRecord],
    ) -> Result<BTreeMap<String, Value>, SetupFileError> {
        let mut out = BTreeMap::new();
        for (key, value) in &self.settings {
            // One that stays at home has no business here, whoever put it there.
            if travels(key) != Some(Travels::Yes) {
                return Err(damaged(format!("the setting {key}")));
            }
            settings::validate(key, value).map_err(damaged)?;
            out.insert(key.clone(), value.clone());
        }
        if let Some(order) = &self.quick_order {
            let order = order
                .iter()
                .map(|at| there(products, *at).map(|p| p.id))
                .collect::<Result<Vec<_>, _>>()?;
            let value = serde_json::json!(order);
            settings::validate(QUICK_ORDER, &value).map_err(damaged)?;
            out.insert(QUICK_ORDER.into(), value);
        }
        if let Some(at) = self.extras_category {
            let id = there(categories, at)?.category_id;
            out.insert(EXTRAS_CATEGORY.into(), serde_json::json!(id));
        }
        Ok(out)
    }
}

fn there<T>(list: &[T], at: At) -> Result<&T, SetupFileError> {
    usize::try_from(at)
        .ok()
        .and_then(|at| list.get(at))
        .ok_or_else(|| damaged("something names what is not in it"))
}

impl SetupFile {
    pub fn counts(&self) -> Counts {
        let n = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let s = &self.setup;
        Counts {
            products: n(s.products.len()),
            photos: n(self.photos.len()),
            categories: n(s.categories.len()),
            deals: n(s.deals.len()),
            tax_rates: n(s.tax_rates.len()),
            costs: s
                .products
                .iter()
                .flat_map(|p| &p.variants)
                .any(|v| v.cost.is_some()),
        }
    }

    /// Whether a shop can be made of it, before anyone is asked for anything.
    pub fn check(&self, ids: &dyn IdGenerator, now: Timestamp) -> Result<(), SetupFileError> {
        let made = self.setup.brought(ids, BusinessId::generate(ids), now)?;
        for at in self.photos.keys() {
            there(&made.products, *at)?;
        }
        Ok(())
    }
}

impl SetupVariant {
    fn input(&self) -> VariantInput {
        VariantInput {
            id: None,
            sku: self.sku.clone(),
            options: self.options.clone(),
            price: self.price,
            wholesale_price: self.wholesale_price,
            cost: self.cost,
            track_stock: self.track_stock,
            low_stock_threshold: self.low_stock_threshold,
            scan_qty: self.scan_qty,
            shelf: self.shelf.clone(),
            barcodes: self
                .barcodes
                .iter()
                .map(|b| BarcodeInput {
                    raw: b.code.clone(),
                    symbology_hint: Some(b.symbology),
                    qualifier: b.qualifier,
                    pack_qty: b.pack_qty,
                })
                .collect(),
        }
    }

    fn of(v: &Variant, costs: bool) -> Self {
        Self {
            sku: v.sku.clone(),
            options: v.options.clone(),
            price: v.price,
            wholesale_price: v.wholesale_price,
            cost: v.cost.filter(|_| costs),
            track_stock: v.track_stock,
            low_stock_threshold: v.low_stock_threshold,
            scan_qty: v.scan_qty,
            shelf: v.shelf.clone(),
            barcodes: v
                .barcodes
                .iter()
                .map(|b| SetupBarcode {
                    code: b.raw.clone(),
                    symbology: b.symbology,
                    qualifier: b.qualifier,
                    pack_qty: b.pack_qty,
                })
                .collect(),
        }
    }
}

/// Writes down how this shop is set up.
pub struct ShopSetupService {
    pub config: Arc<dyn ConfigQueries>,
    pub settings: Arc<dyn SettingsQueries>,
    pub catalog: Arc<dyn CatalogQueries>,
}

/// Products read at a time.
const PAGE: u32 = crate::catalog::MAX_PAGE;

impl ShopSetupService {
    /// The shop's setup, and its products in the order of the file (for their photos). `costs`: with
    /// what the goods cost.
    pub async fn describe(
        &self,
        ctx: &CommandContext,
        app_version: &str,
        costs: bool,
    ) -> Result<(ShopSetup, Vec<ProductId>), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        let business = self
            .config
            .business()
            .await?
            .ok_or_else(|| AppError::Internal("no business is set up".into()))?;

        let rates: Vec<_> = kept(self.config.all_tax_rates().await?, |r| r.archived);
        let rate_at = places(rates.iter().map(|r| r.tax_rate_id));
        let groups: Vec<_> = kept(self.config.all_tax_categories().await?, |c| c.archived);
        let group_at = places(groups.iter().map(|c| c.tax_category_id));
        let default_group = groups.iter().position(|c| c.is_default).unwrap_or_default();

        let categories = parents_first(kept(self.config.all_categories().await?, |c| c.archived));
        let category_at = places(categories.iter().map(|c| c.category_id));

        let mut ids = Vec::new();
        let active = ProductFilter {
            status: ProductStatusFilter::Active,
            ..ProductFilter::default()
        };
        loop {
            let from = u32::try_from(ids.len()).unwrap_or(u32::MAX);
            let page = self.catalog.list_products(&active, from, PAGE).await?;
            if page.rows.is_empty() || ids.len() >= MOST_PRODUCTS {
                break;
            }
            ids.extend(page.rows.iter().map(|r| r.product_id));
        }
        if ids.len() > MOST_PRODUCTS {
            return Err(SetupFileError::TooLarge.into());
        }
        let mut products = Vec::with_capacity(ids.len());
        let mut listed = Vec::with_capacity(ids.len());
        for id in ids {
            // One put away since the list was read is left out.
            let Some(p) = self.catalog.product(id).await?.filter(|p| !p.archived) else {
                continue;
            };
            products.push(SetupProduct {
                category: p.category_id.and_then(|c| category_at.get(&c).copied()),
                tax_category: group_at
                    .get(&p.tax_category_id)
                    .copied()
                    .unwrap_or_else(|| u32::try_from(default_group).unwrap_or_default()),
                product_type: p.product_type,
                unit: p.unit,
                quick: p.quick_select,
                icon: p.icon,
                colour: p.colour,
                variants: p.active_variants().map(|v| SetupVariant::of(v, costs)).collect(),
                name: p.name,
                other_name: p.other_name,
                description: p.description,
            });
            listed.push(id);
        }
        let product_at = places(listed.iter().copied());

        let (quick, arranged) = self.catalog.quick_order().await?;
        let mut extras = None;
        let mut settings = BTreeMap::new();
        for (key, value, _) in self.settings.stored_settings().await? {
            if key == EXTRAS_CATEGORY {
                extras = value
                    .as_str()
                    .and_then(|s| s.parse::<CategoryId>().ok())
                    .and_then(|id| category_at.get(&id).copied());
            }
            // One that no longer holds (of an old version) is the default in the next shop too.
            if travels(&key) == Some(Travels::Yes) && settings::validate(&key, &value).is_ok() {
                settings.insert(key, value);
            }
        }
        let setup = ShopSetup {
            format: FORMAT.into(),
            format_version: FORMAT_VERSION,
            app_version: app_version.into(),
            country_code: business.country_code,
            timezone: business.timezone,
            currency_code: business.currency.code.to_string(),
            prices_include_tax: business.prices_include_tax,
            settings,
            tax_rates: rates
                .iter()
                .map(|r| SetupRate {
                    name: r.name.clone(),
                    rate_ppm: r.rate.ppm(),
                    from: r.effective_from,
                    to: r.effective_to,
                })
                .collect(),
            tax_categories: groups
                .iter()
                .map(|c| {
                    let mut rates: Vec<At> = c
                        .rate_ids
                        .iter()
                        .filter_map(|r| rate_at.get(r).copied())
                        .collect();
                    rates.sort_unstable();
                    SetupTaxCategory {
                        name: c.name.clone(),
                        is_default: c.is_default,
                        rates,
                    }
                })
                .collect(),
            categories: categories
                .iter()
                .map(|c| SetupCategory {
                    name: c.name.clone(),
                    parent: c.parent_id.and_then(|p| category_at.get(&p).copied()),
                    sort_order: c.sort_order,
                    icon: c.icon,
                    colour: c.colour,
                })
                .collect(),
            quick_order: (arranged > 0 && !quick.is_empty()).then(|| {
                quick
                    .iter()
                    .filter_map(|id| product_at.get(id).copied())
                    .collect()
            }),
            extras_category: extras,
            deals: self
                .config
                .all_deals()
                .await?
                .iter()
                .filter_map(|d| deal_in(d, &product_at))
                .collect(),
            products,
        };
        Ok((setup, listed))
    }
}

/// A deal with the products of it that are still sold; none when it does not hold without the rest.
fn deal_in(d: &Deal, product_at: &HashMap<ProductId, At>) -> Option<SetupDeal> {
    let is_set = matches!(d.offer, Offer::Set { .. });
    let items: Vec<SetupDealItem> = d
        .items
        .iter()
        .filter_map(|i| {
            Some(SetupDealItem {
                product: *product_at.get(&i.product_id)?,
                quantity: i.quantity,
            })
        })
        .collect();
    (!items.is_empty() && (!is_set || items.len() == d.items.len())).then(|| SetupDeal {
        name: d.name.clone(),
        offer: d.offer,
        items,
        first_day: d.first_day,
        last_day: d.last_day,
        active: d.active,
    })
}

fn kept<T>(all: Vec<T>, archived: impl Fn(&T) -> bool) -> Vec<T> {
    all.into_iter().filter(|x| !archived(x)).collect()
}

fn places<K: std::hash::Hash + Eq>(keys: impl Iterator<Item = K>) -> HashMap<K, At> {
    keys.zip(0..).collect()
}

/// The top ones, then those in them, and so on; within a level as they were. A category whose parent
/// is gone stands at the top.
fn parents_first(all: Vec<CategoryRecord>) -> Vec<CategoryRecord> {
    let parents: HashMap<CategoryId, Option<CategoryId>> =
        all.iter().map(|c| (c.category_id, c.parent_id)).collect();
    let level = |c: &CategoryRecord| {
        let mut level = 0;
        let mut at = c.parent_id;
        while let Some(up) = at.and_then(|p| parents.get(&p)) {
            level += 1;
            if level > MAX_CATEGORY_DEPTH {
                break;
            }
            at = *up;
        }
        level
    };
    let mut out = all;
    out.sort_by_cached_key(level);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_domain::UuidV7Generator;

    #[test]
    fn every_setting_goes_along_or_stays() {
        let unknown: Vec<_> = settings::REGISTRY
            .iter()
            .filter(|d| travels(d.key).is_none())
            .map(|d| d.key)
            .collect();
        assert!(
            unknown.is_empty(),
            "say in `travels` whether these go along: {unknown:?}"
        );
        assert_eq!(travels(settings::PAYMENT_QR), Some(Travels::No));
    }

    fn small() -> ShopSetup {
        serde_json::from_value(serde_json::json!({
            "format": FORMAT, "formatVersion": 1, "appVersion": "0.1.0",
            "countryCode": "LK", "timezone": "Asia/Colombo", "currencyCode": "LKR", "pricesIncludeTax": true,
            "settings": { "business.kind": "grocery" },
            "taxRates": [{ "name": "VAT", "ratePpm": 180000, "from": null, "to": null }],
            "taxCategories": [{ "name": "Standard", "isDefault": true, "rates": [0] }],
            "categories": [
                { "name": "Drinks", "parent": null, "sortOrder": 0 },
                { "name": "Hot", "parent": 0, "sortOrder": 0 },
            ],
            "products": [
                { "name": "Tea", "category": 1, "productType": "stock", "unit": "ea", "taxCategory": 0, "quick": true,
                  "variants": [{ "price": 12000, "trackStock": true, "scanQty": 1000,
                                 "barcodes": [{ "code": "4006381333931", "symbology": "ean13", "qualifier": "primary", "packQty": 1000 }] }] },
                { "name": "Coffee", "category": 1, "productType": "stock", "unit": "ea", "taxCategory": 0, "quick": false,
                  "variants": [{ "price": 15000, "trackStock": true, "scanQty": 1000 }] },
            ],
            "quickOrder": [0],
            "extrasCategory": 0,
            "deals": [{ "name": "2 for 200", "offer": { "kind": "for_price", "quantity": 2, "price": 20000 },
                        "items": [{ "product": 0, "quantity": 1 }], "firstDay": null, "lastDay": null, "active": true }],
        }))
        .unwrap()
    }

    fn made(s: &ShopSetup) -> Result<Brought, SetupFileError> {
        let ids = &UuidV7Generator;
        s.brought(ids, BusinessId::generate(ids), Timestamp::from_millis(0))
    }

    #[test]
    fn what_names_what_is_found_by_its_place() {
        let b = made(&small()).unwrap();
        assert_eq!(b.categories[1].parent_id, Some(b.categories[0].category_id));
        assert_eq!(b.products[0].category_id, Some(b.categories[1].category_id));
        assert_eq!(b.products[0].tax_category_id, b.tax_categories[0].tax_category_id);
        assert_eq!(b.deals[0].items[0].product_id, b.products[0].id);
        assert_eq!(b.settings[QUICK_ORDER], serde_json::json!([b.products[0].id]));
        assert_eq!(
            b.settings[EXTRAS_CATEGORY],
            serde_json::json!(b.categories[0].category_id)
        );
    }

    #[test]
    fn what_does_not_hold_together_is_refused() {
        let wrong = |change: fn(&mut ShopSetup)| {
            let mut s = small();
            change(&mut s);
            assert!(made(&s).is_err());
        };
        wrong(|s| s.currency_code = "XXY".into());
        wrong(|s| s.products[0].category = Some(9));
        wrong(|s| s.products[0].tax_category = 1);
        wrong(|s| s.products[1].variants[0] = s.products[0].variants[0].clone());
        wrong(|s| s.products[1].name = String::new());
        wrong(|s| s.products[1].variants.clear());
        // A category in itself, or in one that comes after it.
        wrong(|s| s.categories[0].parent = Some(0));
        wrong(|s| s.categories[0].parent = Some(1));
        wrong(|s| s.tax_categories[0].is_default = false);
        wrong(|s| s.tax_rates[0].rate_ppm = 2_000_000);
        wrong(|s| s.deals[0].items[0].product = 7);
        wrong(|s| s.quick_order = Some(vec![0, 0]));
        // A bank's code that someone put in, and a setting nobody knows.
        wrong(|s| {
            s.settings.insert(settings::PAYMENT_QR.into(), "00020101".into());
        });
        wrong(|s| {
            s.settings.insert("no.such".into(), true.into());
        });
    }

    #[test]
    fn a_newer_file_and_another_file_are_told_apart() {
        let json = |change: fn(&mut Value)| {
            let mut v = serde_json::to_value(small()).unwrap();
            change(&mut v);
            ShopSetup::from_json(v.to_string().as_bytes())
        };
        assert_eq!(json(|_| {}).unwrap(), small());
        assert_eq!(
            json(|v| {
                v["formatVersion"] = 2.into();
                v["loyalty"] = true.into();
            }),
            Err(SetupFileError::Newer)
        );
        assert_eq!(
            json(|v| v["format"] = "sale-os-export".into()),
            Err(SetupFileError::NotOurs)
        );
        assert_eq!(ShopSetup::from_json(b"[1, 2]"), Err(SetupFileError::NotOurs));
        assert!(matches!(
            json(|v| v["loyalty"] = true.into()),
            Err(SetupFileError::Damaged(_))
        ));
    }
}
