//! Catalogue management (E06-T02, CAT-001..007).

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::queries::{
    CatalogHit, CatalogQueries, ProductFilter, ProductPage, Shelf, ShelfPage, TaxCategorySummary,
};
use crate::records::SettingRecord;
use crate::settings::QUICK_ORDER;
use crate::write::WriteSetBuilder;
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::catalog::{BarcodeInput, BarcodeQualifier, CatalogError, Product, ProductInput};
use pos_domain::{Permission, ProductId, Quantity, VariantId};
use std::sync::Arc;

pub struct CatalogService {
    pub store: Arc<dyn LocalStore>,
    pub catalog: Arc<dyn CatalogQueries>,
}

/// Most search results returned at once.
pub const MAX_SEARCH_RESULTS: u32 = 100;
/// Most products beside the bill returned at once.
pub const MAX_SHELF: u32 = 200;
/// Most product list rows returned at once.
pub const MAX_PAGE: u32 = 500;

impl CatalogService {
    pub async fn get(&self, ctx: &CommandContext, id: ProductId) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.product(id).await?.ok_or(CatalogError::NotFound)?)
    }

    /// Barcode, then SKU (BAR-004). `None` when nothing matches.
    pub async fn lookup_code(
        &self,
        ctx: &CommandContext,
        code: &str,
    ) -> Result<Option<CatalogHit>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.lookup_code(code).await?)
    }

    pub async fn search(
        &self,
        ctx: &CommandContext,
        query: &str,
        limit: u32,
    ) -> Result<Vec<CatalogHit>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self
            .catalog
            .search(query, limit.clamp(1, MAX_SEARCH_RESULTS))
            .await?)
    }

    /// The items beside the bill (E09-T04, POS-002): at most [`MAX_SHELF`] products per page.
    pub async fn shelf(
        &self,
        ctx: &CommandContext,
        on: Shelf,
        offset: u32,
        limit: u32,
    ) -> Result<ShelfPage, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.shelf(on, offset, limit.clamp(1, MAX_SHELF)).await?)
    }

    /// This till's photo of a product: a small square JPEG.
    pub async fn photo(&self, ctx: &CommandContext, id: ProductId) -> Result<Option<Vec<u8>>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.product_photo(id).await?)
    }

    /// Keeps a photo of a product on this till, or takes it away (CAT-010). The product itself
    /// does not change, so nothing syncs and no edit on another till conflicts with it.
    pub async fn set_photo(
        &self,
        ctx: &CommandContext,
        id: ProductId,
        jpeg: Option<Vec<u8>>,
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::CatalogEdit)?;
        self.catalog.product(id).await?.ok_or(CatalogError::NotFound)?;
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CATALOG_PRODUCT_PHOTO, "product", id)
            .with_metadata(serde_json::json!({ "photo": jpeg.is_some() }));
        let set = WriteSet::builder(ctx.write_context())
            .put_product_photo(id, jpeg)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    /// The product list (E06-T06a). At most [`MAX_PAGE`] rows per call.
    pub async fn list(
        &self,
        ctx: &CommandContext,
        filter: &ProductFilter,
        offset: u32,
        limit: u32,
    ) -> Result<ProductPage, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self
            .catalog
            .list_products(filter, offset, limit.clamp(1, MAX_PAGE))
            .await?)
    }

    /// What a new product starts as: the editor's blank product and CSV rows without a unit.
    pub async fn new_product_defaults(
        &self,
        ctx: &CommandContext,
    ) -> Result<crate::queries::NewProductDefaults, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.new_product_defaults().await?)
    }

    pub async fn tax_categories(&self, ctx: &CommandContext) -> Result<Vec<TaxCategorySummary>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.catalog.tax_categories().await?)
    }

    pub async fn create(&self, ctx: &CommandContext, input: ProductInput) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogEdit)?;
        let product = Product::create(input, ctx.ids.as_ref())?;
        self.ensure_unique_across_products(&product).await?;
        self.save(ctx, product.clone(), None, audit::CATALOG_PRODUCT_CREATED)
            .await?;
        Ok(product)
    }

    /// E07-T04 (BAR-006): a product created at the till for a barcode nobody knew. Managers
    /// and owners may; a cashier needs a manager's approval for exactly this barcode, and the
    /// product must carry it. The audit entry names the approver.
    pub async fn create_from_scan(
        &self,
        ctx: &CommandContext,
        input: ProductInput,
        barcode: &str,
    ) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        let approver = if pos_domain::role_has(ctx.actor()?.role, Permission::CatalogEdit) {
            None
        } else {
            ctx.authorize_with_approval(Permission::BarcodeCreateFromScan, barcode.trim(), None)?
        };
        let carries = input
            .variants
            .iter()
            .flat_map(|v| &v.barcodes)
            .any(|b| b.raw.trim() == barcode.trim());
        if !carries {
            return Err(AppError::Validation(
                "the product must carry the scanned barcode".into(),
                pos_domain::ErrorCode::ValidationFailed,
            ));
        }
        let product = Product::create(input, ctx.ids.as_ref())?;
        self.ensure_unique_across_products(&product).await?;
        self.save_approved(
            ctx,
            product.clone(),
            None,
            audit::CATALOG_PRODUCT_CREATED,
            approver,
        )
        .await?;
        Ok(product)
    }

    /// A barcode nobody knew, on a product the shop has (BAR-006): another maker's code, a new
    /// design, or a pack of `pack_qty`. A cashier needs a manager's approval for exactly this
    /// barcode.
    pub async fn add_scanned_barcode(
        &self,
        ctx: &CommandContext,
        id: ProductId,
        variant: VariantId,
        barcode: &str,
        pack_qty: Option<Quantity>,
    ) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        let barcode = barcode.trim();
        let approver = if pos_domain::role_has(ctx.actor()?.role, Permission::CatalogEdit) {
            None
        } else {
            ctx.authorize_with_approval(Permission::BarcodeCreateFromScan, barcode, None)?
        };
        let mut product = self.catalog.product(id).await?.ok_or(CatalogError::NotFound)?;
        let base = product.version;
        let mut code = BarcodeInput::alias(barcode);
        if let Some(q) = pack_qty.filter(|q| *q != Quantity::ONE) {
            code.qualifier = BarcodeQualifier::Pack;
            code.pack_qty = q;
        }
        product.add_barcode(variant, code, ctx.ids.as_ref())?;
        self.ensure_unique_across_products(&product).await?;
        let added =
            serde_json::json!({ "name": product.name, "version": product.version, "barcode": barcode });
        self.save_as(
            ctx,
            product.clone(),
            Some(base),
            audit::CATALOG_BARCODE_ADDED,
            approver,
            added,
        )
        .await?;
        Ok(product)
    }

    /// Puts the quick items into another order, on every till of the shop. Items that are no
    /// longer quick are left out; quick items that `order` does not name follow it.
    pub async fn arrange_quick(&self, ctx: &CommandContext, order: &[ProductId]) -> Result<(), AppError> {
        ctx.authorize(Permission::CatalogEdit)?;
        let (now, version) = self.catalog.quick_order().await?;
        let mut arranged: Vec<ProductId> = Vec::with_capacity(now.len());
        for id in order.iter().filter(|id| now.contains(id)).chain(&now) {
            if !arranged.contains(id) {
                arranged.push(*id);
            }
        }
        if arranged == now && version > 0 {
            return Ok(());
        }
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::SETTINGS_UPDATED, "setting", QUICK_ORDER)
            .with_metadata(serde_json::json!({ "key": QUICK_ORDER, "items": arranged.len() }));
        let set = put_quick_order(ctx, WriteSet::builder(ctx.write_context()), &arranged, version)?
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    /// Replaces the product's state. `base_version` is the version the edit started from.
    pub async fn update(
        &self,
        ctx: &CommandContext,
        id: ProductId,
        base_version: u64,
        input: ProductInput,
    ) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogEdit)?;
        let mut product = self.catalog.product(id).await?.ok_or(CatalogError::NotFound)?;
        // Edit from the version the user saw; the store rejects it if someone changed it since.
        product.version = base_version;
        product.edit(input, ctx.ids.as_ref())?;
        self.ensure_unique_across_products(&product).await?;
        self.save(
            ctx,
            product.clone(),
            Some(base_version),
            audit::CATALOG_PRODUCT_UPDATED,
        )
        .await?;
        Ok(product)
    }

    /// Archives the product: hidden from search and lookup, kept for history (CAT-001).
    pub async fn archive(
        &self,
        ctx: &CommandContext,
        id: ProductId,
        base_version: u64,
    ) -> Result<Product, AppError> {
        ctx.authorize(Permission::CatalogEdit)?;
        let mut product = self.catalog.product(id).await?.ok_or(CatalogError::NotFound)?;
        product.version = base_version;
        product.archive();
        self.save(
            ctx,
            product.clone(),
            Some(base_version),
            audit::CATALOG_PRODUCT_ARCHIVED,
        )
        .await?;
        Ok(product)
    }

    /// CAT-004: a barcode or SKU may belong to only one active product.
    async fn ensure_unique_across_products(&self, p: &Product) -> Result<(), AppError> {
        for v in p.active_variants() {
            for b in &v.barcodes {
                if let Some(owner) = self.catalog.barcode_owner(&b.value).await?
                    && owner != p.id
                {
                    return Err(CatalogError::BarcodeTaken {
                        value: b.value.clone(),
                        owner,
                    }
                    .into());
                }
            }
            if let Some(sku) = &v.sku
                && let Some(owner) = self.catalog.sku_owner(sku).await?
                && owner != p.id
            {
                return Err(CatalogError::SkuTaken {
                    sku: sku.clone(),
                    owner,
                }
                .into());
            }
        }
        Ok(())
    }

    async fn save(
        &self,
        ctx: &CommandContext,
        product: Product,
        expected: Option<u64>,
        action: audit::AuditAction,
    ) -> Result<(), AppError> {
        self.save_approved(ctx, product, expected, action, None).await
    }

    async fn save_approved(
        &self,
        ctx: &CommandContext,
        product: Product,
        expected: Option<u64>,
        action: audit::AuditAction,
        approver: Option<pos_domain::UserId>,
    ) -> Result<(), AppError> {
        let says = serde_json::json!({ "name": product.name, "version": product.version });
        self.save_as(ctx, product, expected, action, approver, says).await
    }

    async fn save_as(
        &self,
        ctx: &CommandContext,
        product: Product,
        expected: Option<u64>,
        action: audit::AuditAction,
        approver: Option<pos_domain::UserId>,
        says: serde_json::Value,
    ) -> Result<(), AppError> {
        let ids = ctx.ids.as_ref();
        let event = OutboxDraft::product_upserted(ids, &product)?;
        let mut entry = AuditEntry::new(ids, action, "product", product.id)
            .with_metadata(says)
            .linked_to(event.event_id);
        if let Some(a) = approver {
            entry = entry.with_approver(a);
        }
        // A new quick item goes last: the others stay where hands know them (CAT-015).
        let mut order = None;
        if product.quick_select && !product.archived {
            let (mut now, version) = self.catalog.quick_order().await?;
            if !now.contains(&product.id) {
                now.push(product.id);
                order = Some((now, version));
            }
        }
        let mut set = WriteSet::builder(ctx.write_context())
            .put_product(product, expected)
            .outbox(event)
            .audit(entry);
        if let Some((order, version)) = order {
            set = put_quick_order(ctx, set, &order, version)?;
        }
        self.store.apply(set.build()?).await?;
        Ok(())
    }
}

/// Adds the quick items' order to `set`; `version` is that of the order it replaces (0: none).
fn put_quick_order(
    ctx: &CommandContext,
    set: WriteSetBuilder,
    order: &[ProductId],
    version: u64,
) -> Result<WriteSetBuilder, AppError> {
    let record = SettingRecord {
        business_id: ctx.register.business_id,
        key: QUICK_ORDER.into(),
        value: serde_json::json!(order),
        version: version + 1,
        updated_at: ctx.now(),
    };
    Ok(set
        .outbox(OutboxDraft::setting_updated(ctx.ids.as_ref(), &record)?)
        .put_setting(record, (version > 0).then_some(version)))
}
