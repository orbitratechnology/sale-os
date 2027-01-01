//! Catalogue, scan and cart commands (E06-T02/T04, E07-T02, E09-T01).
//! Thin adapters: parse, call the service, map. Authorization happens in the services.

use crate::api::app::err;
use crate::dto::{
    AddViaDto, CartViewDto, CatalogHitDto, DiscountDto, ProductDto, ProductFilterDto, ProductInputDto,
    ProductPageDto, ScanOutcomeDto, ScanSourceDto, TaxCategoryDto, WeighOutcomeDto, WeighViaDto,
};
use crate::dto::{CompletedSaleDto, TenderInputDto};
use crate::{ApiError, AppServices, card_guard};
use pos_application::scan::{ScanOutcome, ScanSource};
use pos_domain::cart::{AddVia, CartChange};
use pos_domain::{ApprovalId, CartLineId, Money, ProductId, Quantity, ScanEventId, VariantId};
use serde_json::json;

/// The customer display follows the cart: `line` (or the last line) and the total, the
/// welcome line when empty. Queued, never awaited: it cannot slow down or fail the command.
pub(super) fn display_cart(
    services: &AppServices,
    view: &pos_application::cart::CartView,
    line: Option<CartLineId>,
) {
    if let Ok(app) = services.app() {
        app.devices.display.show_cart(view, line);
    }
}

pub async fn tax_list(services: &AppServices) -> Result<Vec<TaxCategoryDto>, ApiError> {
    let ctx = services.context().await?;
    let cats = services.app()?.catalog.tax_categories(&ctx).await.map_err(err)?;
    Ok(cats.into_iter().map(Into::into).collect())
}

/// What a new product starts as (settings `catalog.default_unit` and
/// `catalog.default_track_stock`), for the editor's blank product. Anyone who sees the catalogue.
pub async fn catalog_new_product_defaults(
    services: &AppServices,
) -> Result<crate::dto::NewProductDefaultsDto, ApiError> {
    let ctx = services.context().await?;
    let d = services
        .app()?
        .catalog
        .new_product_defaults(&ctx)
        .await
        .map_err(err)?;
    Ok(crate::dto::NewProductDefaultsDto {
        unit: d.unit.code().to_owned(),
        track_stock: d.track_stock,
    })
}

/// The product list (E06-T06a): one page, by name, with summary columns.
pub async fn product_list(
    services: &AppServices,
    filter: ProductFilterDto,
    offset: u32,
    limit: u32,
) -> Result<ProductPageDto, ApiError> {
    card_guard::check("product_list", &json!({"filter": &filter}))?;
    let ctx = services.context().await?;
    let page = services
        .app()?
        .catalog
        .list(&ctx, &filter.into(), offset, limit)
        .await
        .map_err(err)?;
    ProductPageDto::from_page(page)
}

pub async fn product_get(services: &AppServices, product_id: ProductId) -> Result<ProductDto, ApiError> {
    let ctx = services.context().await?;
    let p = services.app()?.catalog.get(&ctx, product_id).await.map_err(err)?;
    ProductDto::from_product(&p)
}

pub async fn product_create(
    services: &AppServices,
    product: ProductInputDto,
) -> Result<ProductDto, ApiError> {
    card_guard::check("product_create", &json!({"product": &product}))?;
    let ctx = services.context().await?;
    let p = services
        .app()?
        .catalog
        .create(&ctx, product.into_domain()?)
        .await
        .map_err(err)?;
    ProductDto::from_product(&p)
}

/// E07-T04: a product for a barcode the till did not know, created from the "not found"
/// prompt. A cashier needs a manager's approval for that barcode (`approvalTokenId`); the
/// product must carry `barcode`.
pub async fn product_create_from_scan(
    services: &AppServices,
    product: ProductInputDto,
    barcode: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<ProductDto, ApiError> {
    card_guard::check(
        "product_create_from_scan",
        &json!({"product": &product, "barcode": &barcode}),
    )?;
    let input = product.into_domain()?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services
        .app()?
        .catalog
        .create_from_scan(&ctx, input, &barcode)
        .await
    {
        Ok(p) => ProductDto::from_product(&p),
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// A barcode nobody knew, on a product the shop has (BAR-006); `packQty` where it is that of a
/// pack. A cashier needs a manager's approval for that barcode (`approvalTokenId`).
pub async fn product_add_scanned_barcode(
    services: &AppServices,
    product_id: ProductId,
    variant_id: VariantId,
    barcode: String,
    pack_qty: Option<Quantity>,
    approval_token_id: Option<ApprovalId>,
) -> Result<ProductDto, ApiError> {
    card_guard::check("product_add_scanned_barcode", &json!({"barcode": &barcode}))?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services
        .app()?
        .catalog
        .add_scanned_barcode(&ctx, product_id, variant_id, &barcode, pack_qty)
        .await
    {
        Ok(p) => ProductDto::from_product(&p),
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// Puts the quick items beside the bill into another order, on every till of the shop (CAT-015).
pub async fn quick_items_arrange(services: &AppServices, order: Vec<ProductId>) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .catalog
        .arrange_quick(&ctx, &order)
        .await
        .map_err(err)
}

/// `baseVersion` is the version the edit started from; a stale edit gives `CONFLICT_VERSION`.
pub async fn product_update(
    services: &AppServices,
    product_id: ProductId,
    base_version: u32,
    product: ProductInputDto,
) -> Result<ProductDto, ApiError> {
    card_guard::check("product_update", &json!({"product": &product}))?;
    let ctx = services.context().await?;
    let p = services
        .app()?
        .catalog
        .update(&ctx, product_id, u64::from(base_version), product.into_domain()?)
        .await
        .map_err(err)?;
    ProductDto::from_product(&p)
}

pub async fn product_archive(
    services: &AppServices,
    product_id: ProductId,
    base_version: u32,
) -> Result<ProductDto, ApiError> {
    let ctx = services.context().await?;
    let p = services
        .app()?
        .catalog
        .archive(&ctx, product_id, u64::from(base_version))
        .await
        .map_err(err)?;
    ProductDto::from_product(&p)
}

/// Barcode first, then SKU (BAR-004). `null` when nothing matches.
pub async fn catalog_lookup_code(
    services: &AppServices,
    code: String,
) -> Result<Option<CatalogHitDto>, ApiError> {
    card_guard::check("catalog_lookup_code", &json!({"code": &code}))?;
    let ctx = services.context().await?;
    let hit = services
        .app()?
        .catalog
        .lookup_code(&ctx, &code)
        .await
        .map_err(err)?;
    Ok(hit.map(Into::into))
}

/// Which products are shown beside the bill.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "on", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ShelfDto {
    /// Products marked as quick items.
    #[default]
    Quick,
    All,
    /// A category and everything below it.
    Category {
        category_id: pos_domain::CategoryId,
    },
}

/// One page of the items beside the bill (E09-T04, POS-002).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfPageDto {
    /// Top-level categories with something to sell, in their order.
    pub categories: Vec<ShelfCategoryDto>,
    /// How many products are marked as quick items, whatever shelf this is.
    pub quick: u32,
    /// How many products there are to sell, on every shelf together.
    pub all: u32,
    /// Products on this shelf, all pages.
    pub total: u32,
    pub products: Vec<ShelfProductDto>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfCategoryDto {
    pub category_id: pos_domain::CategoryId,
    pub name: String,
    pub look: pos_domain::catalog::Look,
    /// How many products are in it and below it.
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfProductDto {
    pub product_id: pos_domain::ProductId,
    pub name: String,
    pub look: pos_domain::catalog::Look,
    /// More than one: the till asks which.
    pub variants: Vec<CatalogHitDto>,
}

/// Products to pick beside the bill, by name, `limit` (at most 200) per page.
pub async fn catalog_shelf(
    services: &AppServices,
    shelf: ShelfDto,
    offset: u32,
    limit: u32,
) -> Result<ShelfPageDto, ApiError> {
    use pos_application::queries::Shelf;
    let ctx = services.context().await?;
    let on = match shelf {
        ShelfDto::Quick => Shelf::Quick,
        ShelfDto::All => Shelf::All,
        ShelfDto::Category { category_id } => Shelf::Category(category_id),
    };
    let app = services.app()?;
    let page = app.catalog.shelf(&ctx, on, offset, limit).await.map_err(err)?;
    let on_hand = on_hand(app, &ctx, page.products.iter().flat_map(|p| &p.variants)).await?;
    Ok(ShelfPageDto {
        categories: page
            .categories
            .into_iter()
            .map(|c| ShelfCategoryDto {
                category_id: c.category_id,
                name: c.name,
                look: c.look,
                count: c.count,
            })
            .collect(),
        quick: page.quick,
        all: page.all,
        total: page.total,
        products: page
            .products
            .into_iter()
            .map(|p| ShelfProductDto {
                product_id: p.product_id,
                name: p.name,
                look: p.look,
                variants: p.variants.into_iter().map(|h| counted(h, &on_hand)).collect(),
            })
            .collect(),
    })
}

pub async fn catalog_search(
    services: &AppServices,
    query: String,
    limit: u32,
) -> Result<Vec<CatalogHitDto>, ApiError> {
    card_guard::check("catalog_search", &json!({"query": &query}))?;
    let ctx = services.context().await?;
    let app = services.app()?;
    let hits = app.catalog.search(&ctx, &query, limit).await.map_err(err)?;
    let on_hand = on_hand(app, &ctx, &hits).await?;
    Ok(hits.into_iter().map(|h| counted(h, &on_hand)).collect())
}

type OnHand = std::collections::BTreeMap<VariantId, pos_domain::Quantity>;

/// The stock here of the hits whose stock is counted.
async fn on_hand(
    app: &crate::services::Services,
    ctx: &pos_application::context::CommandContext,
    hits: impl IntoIterator<Item = &pos_application::queries::CatalogHit>,
) -> Result<OnHand, ApiError> {
    let tracked: Vec<VariantId> = hits
        .into_iter()
        .filter(|h| h.track_stock)
        .map(|h| h.variant_id)
        .collect();
    app.carts.on_hand(ctx, &tracked).await.map_err(err)
}

fn counted(h: pos_application::queries::CatalogHit, on_hand: &OnHand) -> CatalogHitDto {
    let stock = h.track_stock.then(|| {
        on_hand
            .get(&h.variant_id)
            .copied()
            .unwrap_or(pos_domain::Quantity::ZERO)
    });
    let mut dto = CatalogHitDto::from(h);
    dto.on_hand = stock;
    dto
}

/// Every barcode delivery and every typed code (E07-T02). `scanEventId` is minted by the UI
/// per delivery: a repeated delivery is reported as `duplicate` and changes nothing.
pub async fn scan_submit(
    services: &AppServices,
    scan_event_id: ScanEventId,
    raw: String,
    source: ScanSourceDto,
) -> Result<ScanOutcomeDto, ApiError> {
    card_guard::check("scan_submit", &json!({"raw": &raw}))?;
    let ctx = services.context().await?;
    let source = match source {
        ScanSourceDto::Scanner => ScanSource::Scanner,
        ScanSourceDto::Manual => ScanSource::Manual,
    };
    let outcome = services
        .app()?
        .carts
        .scan(&ctx, &raw, scan_event_id, source)
        .await
        .map_err(err)?;
    Ok(match outcome {
        ScanOutcome::Added { view, change, hint } => {
            let line = match &change {
                CartChange::LineAdded(l) | CartChange::QuantityIncreased { line: l, .. } => Some(*l),
                _ => None,
            };
            display_cart(services, &view, line);
            let cart = CartViewDto::from_view(&view)?;
            let hint = crate::dto::scan_hint(&hint);
            match change {
                CartChange::QuantityIncreased { line, .. } => ScanOutcomeDto::Incremented {
                    cart,
                    line_id: line,
                    hint,
                },
                CartChange::LineAdded(line) => ScanOutcomeDto::Added {
                    cart,
                    line_id: line,
                    hint,
                },
                other => return Err(ApiError::internal(format!("unexpected scan change {other:?}"))),
            }
        }
        ScanOutcome::Duplicate { view } => ScanOutcomeDto::Duplicate {
            cart: CartViewDto::from_view(&view)?,
        },
        ScanOutcome::NotFound { code, hint } => ScanOutcomeDto::NotFound {
            code,
            hint: crate::dto::scan_hint(&hint),
        },
        ScanOutcome::Weigh { variant, name, unit } => ScanOutcomeDto::Weigh {
            variant_id: variant,
            name,
            unit,
        },
    })
}

fn weighed_dto(
    services: &AppServices,
    weighed: pos_application::scale::Weighed,
) -> Result<WeighOutcomeDto, ApiError> {
    use pos_application::scale::Weighed;
    Ok(match weighed {
        Weighed::Done { view, line, weight } => {
            display_cart(services, &view, Some(line));
            WeighOutcomeDto::Weighed {
                cart: Box::new(CartViewDto::from_view(&view)?),
                line_id: line,
                weight_grams: weight.grams_text(),
            }
        }
        Weighed::Refused(r) => WeighOutcomeDto::Refused {
            reason: r.code().into(),
            trouble: r.trouble(),
        },
    })
}

/// An item sold by weight, weighed on the scale (E20-T06): a stable weight becomes a new
/// line's quantity; a moving, zero, negative or out-of-range weight is refused and nothing
/// is added. `scanEventId` is the scan that answered `weigh` (via `scanner`).
/// `typedQty`: the fallback, a weight typed instead (thousandths of the item's unit);
/// it makes a line of its own too.
pub async fn cart_add_weighed(
    services: &AppServices,
    variant_id: VariantId,
    via: WeighViaDto,
    scan_event_id: Option<ScanEventId>,
    typed_qty: Option<Quantity>,
) -> Result<WeighOutcomeDto, ApiError> {
    card_guard::check("cart_add_weighed", &json!({"typedQty": &typed_qty}))?;
    let ctx = services.context().await?;
    let via = match (via, scan_event_id) {
        (WeighViaDto::Search, _) => AddVia::Search,
        (WeighViaDto::QuickSelect, _) => AddVia::QuickSelect,
        (WeighViaDto::Manual, _) => AddVia::ManualCode,
        (WeighViaDto::Scanner, Some(event_id)) => AddVia::Scan { event_id },
        (WeighViaDto::Scanner, None) => {
            return Err(ApiError::coded(
                pos_domain::ErrorCode::ValidationFailed,
                "a scanned item needs its scanEventId",
            ));
        }
    };
    let carts = &services.app()?.carts;
    let weighed = match typed_qty {
        None => carts.add_weighed(&ctx, variant_id, via).await,
        Some(qty) => carts.add_typed_weight(&ctx, variant_id, qty, via).await,
    }
    .map_err(err)?;
    weighed_dto(services, weighed)
}

/// Weighs again for a line of an item sold by weight and sets its quantity (the Weigh key).
pub async fn cart_weigh_line(
    services: &AppServices,
    line_id: CartLineId,
) -> Result<WeighOutcomeDto, ApiError> {
    let ctx = services.context().await?;
    let weighed = services
        .app()?
        .carts
        .weigh_line(&ctx, line_id)
        .await
        .map_err(err)?;
    weighed_dto(services, weighed)
}

/// The open cart, priced (also after a restart: POS-011).
pub async fn cart_current(services: &AppServices) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services.app()?.carts.current(&ctx).await.map_err(err)?;
    CartViewDto::from_view(&view)
}

/// From search or quick-select. `qty` defaults to the variant's scan quantity.
pub async fn cart_add_variant(
    services: &AppServices,
    variant_id: VariantId,
    qty: Option<Quantity>,
    via: AddViaDto,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_add_variant", &json!({"qty": &qty}))?;
    let ctx = services.context().await?;
    let via = match via {
        AddViaDto::Search => AddVia::Search,
        AddViaDto::QuickSelect => AddVia::QuickSelect,
    };
    let (view, change) = services
        .app()?
        .carts
        .add_variant(&ctx, variant_id, qty, via)
        .await
        .map_err(err)?;
    let line = match change {
        CartChange::LineAdded(l) | CartChange::QuantityIncreased { line: l, .. } => Some(l),
        _ => None,
    };
    display_cart(services, &view, line);
    CartViewDto::from_view(&view)
}

/// Zero is refused: use `cart_remove_line`.
pub async fn cart_set_quantity(
    services: &AppServices,
    line_id: CartLineId,
    qty: Quantity,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_set_quantity", &json!({"qty": &qty}))?;
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .set_quantity(&ctx, line_id, qty)
        .await
        .map_err(err)?;
    display_cart(services, &view, Some(line_id));
    CartViewDto::from_view(&view)
}

pub async fn cart_remove_line(services: &AppServices, line_id: CartLineId) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .remove_line(&ctx, line_id)
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// `discount: null` removes it. Above the cashier limit: a reason, and for a cashier an
/// approval (`APPROVAL_REQUIRED` carries the scope; retry with `approvalTokenId`).
pub async fn cart_set_line_discount(
    services: &AppServices,
    line_id: CartLineId,
    discount: Option<DiscountDto>,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_set_line_discount", &json!({"discount": &discount}))?;
    let discount = discount.map(DiscountDto::into_domain).transpose()?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services
        .app()?
        .carts
        .set_line_discount(&ctx, line_id, discount)
        .await
    {
        Ok(view) => {
            display_cart(services, &view, Some(line_id));
            CartViewDto::from_view(&view)
        }
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// As `cart_set_line_discount`, for the whole order.
pub async fn cart_set_order_discount(
    services: &AppServices,
    discount: Option<DiscountDto>,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_set_order_discount", &json!({"discount": &discount}))?;
    let discount = discount.map(DiscountDto::into_domain).transpose()?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services.app()?.carts.set_order_discount(&ctx, discount).await {
        Ok(view) => {
            display_cart(services, &view, None);
            CartViewDto::from_view(&view)
        }
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// Sells the cart at wholesale prices, or at retail again. While the shop asks for it
/// (`prices.wholesale_needs_manager`), a cashier needs an approval to turn it on.
pub async fn cart_set_wholesale(
    services: &AppServices,
    on: bool,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, ApiError> {
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services.app()?.carts.set_wholesale(&ctx, on).await {
        Ok(view) => {
            display_cart(services, &view, None);
            CartViewDto::from_view(&view)
        }
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// Takes the shop's service charge off this sale (takeaway), or puts it back. Audited.
pub async fn cart_set_service_charge(services: &AppServices, on: bool) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .set_service_charge(&ctx, on)
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// A new unit price for a line, with a reason. A cashier needs an approval.
pub async fn cart_override_price(
    services: &AppServices,
    line_id: CartLineId,
    unit_price: Money,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check(
        "cart_override_price",
        &json!({"unitPrice": &unit_price, "reason": &reason}),
    )?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services
        .app()?
        .carts
        .override_price(&ctx, line_id, unit_price, &reason)
        .await
    {
        Ok(view) => {
            display_cart(services, &view, Some(line_id));
            CartViewDto::from_view(&view)
        }
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// POS-003: `revision` must be the one the cashier saw when confirming.
pub async fn cart_clear(services: &AppServices, revision: u32) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .clear(&ctx, u64::from(revision))
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// Abandons the cart with a reason and returns the next (empty) one. A cashier needs an
/// approval when the cart has lines.
pub async fn cart_void(
    services: &AppServices,
    revision: u32,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_void", &json!({"reason": &reason}))?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services
        .app()?
        .carts
        .void(&ctx, u64::from(revision), &reason)
        .await
    {
        Ok(view) => {
            display_cart(services, &view, None);
            CartViewDto::from_view(&view)
        }
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// The cart the last run left open (E09-T02, POS-011), for the "Recovered cart" prompt.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveredCartDto {
    pub cart_id: pos_domain::CartId,
    /// Send back with `cart_recovery_discard`.
    pub revision: u32,
    pub lines: u32,
    /// At today's prices.
    pub total: Money,
    /// Lines whose price changed since they were added (marked after Resume).
    pub repriced_lines: u32,
    /// Money already recorded for it: it can only be resumed then.
    pub paid: Money,
}

/// After sign-in: the cart the app was closed with, until it is resumed or discarded.
/// `null` when there is nothing to offer (asked again later, it stays `null`).
pub async fn cart_recovery(services: &AppServices) -> Result<Option<RecoveredCartDto>, ApiError> {
    let ctx = services.context().await?;
    let found = services.app()?.carts.recovery(&ctx).await.map_err(err)?;
    Ok(found.map(|r| RecoveredCartDto {
        cart_id: r.cart_id,
        revision: u32::try_from(r.revision).unwrap_or(u32::MAX),
        lines: u32::try_from(r.lines).unwrap_or(u32::MAX),
        total: r.total,
        repriced_lines: u32::try_from(r.repriced).unwrap_or(u32::MAX),
        paid: r.paid,
    }))
}

/// Resume: the recovered cart, priced as items sell now, with changed prices marked.
pub async fn cart_recovery_resume(services: &AppServices) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services.app()?.carts.resume_recovered(&ctx).await.map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// Discard: empties the recovered cart (needs the right to clear a cart), audited as
/// `cart.recovery_discarded`. `revision` is the one the prompt showed.
pub async fn cart_recovery_discard(services: &AppServices, revision: u32) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .discard_recovered(&ctx, u64::from(revision))
        .await
        .map_err(err)?;
    CartViewDto::from_view(&view)
}

/// A parked cart in the list (POS-012).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkedCartDto {
    pub cart_id: pos_domain::CartId,
    pub label: Option<String>,
    pub order: crate::dto::OrderDto,
    /// RFC 3339.
    pub opened_at: String,
    /// RFC 3339.
    pub parked_at: String,
    pub parked_by_name: String,
    pub lines: u32,
    /// Its first few items, by name.
    pub items: Vec<String>,
    /// At today's prices.
    pub total: Money,
}

fn parked_dto(list: Vec<pos_application::cart::ParkedSummary>) -> Vec<ParkedCartDto> {
    list.into_iter()
        .map(|p| ParkedCartDto {
            cart_id: p.cart_id,
            label: p.label,
            order: crate::dto::OrderDto::from_domain(&p.order, &p.unsent, p.total),
            opened_at: p.opened_at.to_rfc3339(),
            parked_at: p.parked_at.to_rfc3339(),
            parked_by_name: p.parked_by_name,
            lines: u32::try_from(p.lines).unwrap_or(u32::MAX),
            items: p.items,
            total: p.total,
        })
        .collect()
}

/// POS-012: sets the cart aside (with an optional label, at most 40 characters) and returns
/// a fresh empty one. An empty cart cannot be parked; at most 20 per register.
pub async fn cart_park(
    services: &AppServices,
    revision: u32,
    label: Option<String>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_park", &json!({"label": &label}))?;
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .park(&ctx, u64::from(revision), label.as_deref())
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// POS-012: the parked carts on this register, oldest first, priced as they sell today.
pub async fn cart_parked_list(services: &AppServices) -> Result<Vec<ParkedCartDto>, ApiError> {
    let ctx = services.context().await?;
    Ok(parked_dto(services.app()?.carts.parked(&ctx).await.map_err(err)?))
}

/// Gives a parked cart a label, or takes it away (empty). Returns the parked carts.
pub async fn cart_label_parked(
    services: &AppServices,
    cart_id: pos_domain::CartId,
    label: String,
) -> Result<Vec<ParkedCartDto>, ApiError> {
    card_guard::check("cart_label_parked", &json!({"label": &label}))?;
    let ctx = services.context().await?;
    let carts = &services.app()?.carts;
    Ok(parked_dto(
        carts.label_parked(&ctx, cart_id, &label).await.map_err(err)?,
    ))
}

/// POS-012: makes a parked cart the current one. A current one with items is parked for it.
pub async fn cart_resume(
    services: &AppServices,
    cart_id: pos_domain::CartId,
) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services.app()?.carts.resume(&ctx, cart_id).await.map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// POS-012: voids a parked cart without resuming it, with a reason; a cashier needs a
/// manager's approval (as for voiding a sale). Returns the parked carts left.
pub async fn cart_discard_parked(
    services: &AppServices,
    cart_id: pos_domain::CartId,
    reason: String,
    approval_token_id: Option<ApprovalId>,
) -> Result<Vec<ParkedCartDto>, ApiError> {
    card_guard::check("cart_discard_parked", &json!({"reason": &reason}))?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = match services.app()?.carts.discard_parked(&ctx, cart_id, &reason).await {
        Ok(list) => Ok(parked_dto(list)),
        Err(e) => Err(err(e)),
    };
    services.settle(token, &res);
    res
}

/// Keeps the payments taken so far with the cart, so that going back to it, a lock or a power cut
/// does not forget them. `payments` is the whole list; `checkout_complete` must be given them all.
pub async fn cart_record_payments(
    services: &AppServices,
    cart_id: pos_domain::CartId,
    revision: u32,
    payments: Vec<TenderInputDto>,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("cart_record_payments", &json!({"payments": &payments}))?;
    let ctx = services.context().await?;
    let payments = payments
        .into_iter()
        .map(|p| pos_domain::cart::RecordedPayment {
            kind: p.kind,
            amount: p.amount,
            reference: p.reference,
        })
        .collect();
    let view = services
        .app()?
        .checkout
        .record_payments(&ctx, cart_id, u64::from(revision), payments)
        .await
        .map_err(err)?;
    CartViewDto::from_view(&view)
}

/// Completes the sale (E09-T08): one transaction for the receipt number, sale, tenders,
/// stock and audit, then a fresh cart. The UI shows "completed" only when this returns.
/// `terminal`: approved card-terminal payments to include (E22-T02). Afterwards the cash
/// drawer opens when cash was taken and `drawer.open_on_cash_sale` is on (E20-T05).
pub async fn checkout_complete(
    services: &AppServices,
    cart_id: pos_domain::CartId,
    revision: u32,
    tenders: Vec<TenderInputDto>,
    terminal: Option<Vec<crate::api::payment::TerminalTenderDto>>,
) -> Result<CompletedSaleDto, ApiError> {
    card_guard::check(
        "checkout_complete",
        &json!({"tenders": &tenders, "terminal": &terminal}),
    )?;
    let ctx = services.context().await?;
    let tenders = tenders
        .into_iter()
        .map(TenderInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let took_cash = tenders
        .iter()
        .any(|t| t.kind == pos_domain::settlement::TenderKind::Cash);
    let input = pos_application::checkout::CompleteSale {
        cart_id,
        revision: u64::from(revision),
        tenders,
    };
    let app = services.app()?;
    let terminal = terminal.unwrap_or_default();
    let done = if terminal.is_empty() {
        app.checkout.complete_sale(&ctx, input).await.map_err(err)?
    } else {
        let provider = crate::api::payment::provider_tenders(&terminal)?;
        crate::api::payment::flow(services)
            .await?
            .complete_sale(&ctx, &app.checkout, input, &provider)
            .await
            .map_err(err)?
    };
    if done.repeated {
        // The same sale again: the drawer opened for it before.
        return Ok(CompletedSaleDto::from_completed(&done));
    }
    // The change on the customer display (queued; the welcome line follows when idle).
    app.devices.display.show_sale_done(&done.sale);
    let mut dto = CompletedSaleDto::from_completed(&done);
    let open_on_cash = setting_bool(&app.queries, "drawer.open_on_cash_sale", true).await;
    dto.drawer = match app
        .devices
        .after_sale(&ctx, done.sale.id, took_cash, open_on_cash)
        .await
    {
        pos_application::devices::DrawerKick::Opened => "opened".into(),
        pos_application::devices::DrawerKick::NotNeeded | pos_application::devices::DrawerKick::NoDrawer => {
            "none".into()
        }
        pos_application::devices::DrawerKick::Failed => "failed".into(),
    };
    Ok(dto)
}

/// A boolean business setting, `default` when unset or unreadable.
pub(crate) async fn setting_bool(q: &pos_local_db::SqliteStore, key: &str, default: bool) -> bool {
    use pos_application::settings::SettingsQueries;
    q.stored_settings()
        .await
        .ok()
        .and_then(|all| all.into_iter().find(|(k, ..)| k == key))
        .and_then(|(_, v, _)| v.as_bool())
        .unwrap_or(default)
}

/// A sale's receipt as stored at completion, rendered for 58 or 80 mm paper (E13-T03).
/// `saleId: null` is the last sale on this till. `widthMm: null` uses the setting.
pub async fn receipt_get(
    services: &AppServices,
    sale_id: Option<pos_domain::SaleId>,
    width_mm: Option<u32>,
) -> Result<crate::dto::ReceiptDto, ApiError> {
    let ctx = services.context().await?;
    let r = services
        .app()?
        .receipts
        .for_sale(&ctx, sale_id, width_mm)
        .await
        .map_err(err)?;
    Ok(crate::dto::ReceiptDto::from_rendered(&r))
}

/// Prints a sale's receipt (the last sale's for `saleId: null`). The first copy is the
/// original; later copies are reprints. Runs after the sale is committed: a printer problem
/// never affects the sale.
pub async fn receipt_print(
    services: &AppServices,
    sale_id: Option<pos_domain::SaleId>,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services
        .app()?
        .prints
        .print_sale(&ctx, sale_id)
        .await
        .map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

/// Tries a failed print job again (the printer refused it, so nothing was printed).
pub async fn print_job_retry(
    services: &AppServices,
    job_id: pos_domain::PrintJobId,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services.app()?.prints.retry(&ctx, job_id).await.map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

/// The operator's answer to "did it print?" for a job with an unknown outcome. `printed:
/// false` prints a new copy marked REPRINT.
pub async fn print_job_resolve(
    services: &AppServices,
    job_id: pos_domain::PrintJobId,
    printed: bool,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services
        .app()?
        .prints
        .resolve_unknown(&ctx, job_id, printed)
        .await
        .map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

/// A receipt that did not reach paper, or nobody knows (RCP-006).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingReceiptDto {
    pub job_id: pos_domain::PrintJobId,
    pub receipt_number: String,
    /// RFC 3339.
    pub asked_at: String,
    /// Nothing of it is on paper; otherwise someone has to look (`print_job_resolve`).
    pub never_printed: bool,
    /// Why: `paper_out`, `cover_open`, `disconnected`…
    pub error_code: Option<String>,
}

/// The receipts that wait for the printer, oldest first.
pub async fn receipts_waiting(services: &AppServices) -> Result<Vec<WaitingReceiptDto>, ApiError> {
    let ctx = services.context().await?;
    let all = services.app()?.prints.waiting(&ctx).await.map_err(err)?;
    Ok(all
        .into_iter()
        .map(|w| WaitingReceiptDto {
            job_id: w.job.job_id,
            receipt_number: w.number.clone(),
            asked_at: w.job.created_at.to_rfc3339(),
            never_printed: w.never_printed(),
            error_code: w.job.last_error_code,
        })
        .collect())
}

/// Prints what waits and is not on paper yet, until the printer refuses one. `fresh_only`: what
/// was asked for in the last 15 minutes, which the till does by itself when the printer is back.
/// Returns how many printed.
pub async fn receipts_print_waiting(services: &AppServices, fresh_only: bool) -> Result<u32, ApiError> {
    let ctx = services.context().await?;
    let app = services.app()?;
    let n = app.prints.print_waiting(&ctx, fresh_only).await.map_err(err)?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Nobody needs this receipt on paper any more.
pub async fn print_job_let_go(
    services: &AppServices,
    job_id: pos_domain::PrintJobId,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services.app()?.prints.let_go(&ctx, job_id).await.map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

// ---------- returns (E12) ----------

/// Finds a sale by the number on its receipt (typed, or scanned from the receipt's
/// barcode), with what can still be returned per line.
pub async fn return_find(
    services: &AppServices,
    receipt_number: String,
) -> Result<crate::dto::ReturnableSaleDto, ApiError> {
    card_guard::check("return_find", &json!({"receiptNumber": &receipt_number}))?;
    let ctx = services.context().await?;
    let app = services.app()?;
    match app.returns.find(&ctx, &receipt_number).await {
        Ok(sale) => Ok(crate::dto::ReturnableSaleDto::from_sale(&sale)),
        Err(e) => {
            let mut e = err(e);
            // "R02-000123" was sold at R02, if the shop has such a till; goods come back there.
            let there = match receipt_number.trim().split_once('-') {
                Some((code, _)) => app.queries.another_till(code).await.unwrap_or_default(),
                None => None,
            };
            if e.code == pos_domain::ErrorCode::ValidationFailed && there.is_some() {
                e.details = Some(Box::new(crate::ErrorDetails {
                    field: Some("register".into()),
                    value: there,
                    ..crate::ErrorDetails::default()
                }));
            }
            Err(e)
        }
    }
}

/// What returning `lines` would refund. Nothing is written.
pub async fn return_preview(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    lines: Vec<crate::dto::ReturnLineInputDto>,
) -> Result<crate::dto::ReturnPlanDto, ApiError> {
    card_guard::check("return_preview", &json!({"lines": &lines}))?;
    let ctx = services.context().await?;
    let lines = lines
        .into_iter()
        .map(crate::dto::ReturnLineInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let plan = services
        .app()?
        .returns
        .preview(&ctx, sale_id, &lines)
        .await
        .map_err(err)?;
    let settings = {
        use pos_application::queries::CartQueries;
        services.app()?.queries.pricing_settings().await
    };
    let cash_step = settings.map_err(|e| err(e.into()))?.cash_rounding;
    Ok(crate::dto::ReturnPlanDto::from_plan(&plan, cash_step))
}

/// Makes the return (E12-T02): one transaction for the return, refunds, stock, refund
/// receipt and audit. A cashier needs a manager's approval for this sale (APPROVAL_REQUIRED
/// carries the scope) unless the shop turned that off. Cash the drawer should not hold is refused
/// (CASH_NOT_IN_DRAWER) until a manager says with `beyondDrawer` that it is there.
#[allow(clippy::too_many_arguments)]
pub async fn return_create(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    lines: Vec<crate::dto::ReturnLineInputDto>,
    reason: pos_domain::returns::ReturnReason,
    note: Option<String>,
    refunds: Vec<TenderInputDto>,
    beyond_drawer: bool,
    approval_token_id: Option<ApprovalId>,
) -> Result<crate::dto::CompletedReturnDto, ApiError> {
    card_guard::check(
        "return_create",
        &json!({"lines": &lines, "note": &note, "refunds": &refunds}),
    )?;
    let lines = lines
        .into_iter()
        .map(crate::dto::ReturnLineInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let refunds = refunds
        .into_iter()
        .map(TenderInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let res = services
        .app()?
        .returns
        .create(
            &ctx,
            pos_application::returns::CreateReturn {
                sale_id,
                lines,
                reason,
                note,
                refunds,
                beyond_drawer,
            },
        )
        .await
        .map(|done| crate::dto::CompletedReturnDto::from_completed(&done))
        .map_err(err);
    services.settle(token, &res);
    res
}

/// An exchange: the return and the sale of the current cart in one transaction. The
/// returned value pays for the cart (recorded as a cash refund and a cash payment of the same
/// amount); `tenders` is what the customer pays on top, `refunds` what of the returned value
/// is paid back other than as change. Same approval rule as a return.
#[allow(clippy::too_many_arguments)]
pub async fn exchange_complete(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    lines: Vec<crate::dto::ReturnLineInputDto>,
    reason: pos_domain::returns::ReturnReason,
    note: Option<String>,
    refunds: Vec<TenderInputDto>,
    beyond_drawer: bool,
    approval_token_id: Option<ApprovalId>,
    cart_id: pos_domain::CartId,
    revision: u32,
    tenders: Vec<TenderInputDto>,
) -> Result<crate::dto::CompletedExchangeDto, ApiError> {
    card_guard::check(
        "exchange_complete",
        &json!({"lines": &lines, "note": &note, "refunds": &refunds, "tenders": &tenders}),
    )?;
    let lines = lines
        .into_iter()
        .map(crate::dto::ReturnLineInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let refunds = refunds
        .into_iter()
        .map(TenderInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let tenders = tenders
        .into_iter()
        .map(TenderInputDto::into_domain)
        .collect::<Result<Vec<_>, _>>()?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let app = services.app()?;
    let res = pos_application::exchange::complete(
        &app.returns,
        &app.checkout,
        &ctx,
        pos_application::exchange::CreateExchange {
            ret: pos_application::returns::CreateReturn {
                sale_id,
                lines,
                reason,
                note,
                refunds,
                beyond_drawer,
            },
            cart_id,
            revision: u64::from(revision),
            tenders,
        },
    )
    .await
    .map(|done| crate::dto::CompletedExchangeDto {
        ret: crate::dto::CompletedReturnDto::from_completed(&done.ret),
        sale: CompletedSaleDto::from_completed(&done.sale),
    })
    .map_err(err);
    services.settle(token, &res);
    res
}

/// D-02: issues the VAT tax invoice of a sale for a registered buyer (TIN, name, address as
/// on their certificate). One per sale; numbered `YYMMM_<register>_XXXXX`.
pub async fn tax_invoice_issue(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    purchaser_tin: String,
    purchaser_name: String,
    purchaser_address: Vec<String>,
) -> Result<crate::dto::ReceiptDto, ApiError> {
    card_guard::check(
        "tax_invoice_issue",
        &json!({"purchaserTin": &purchaser_tin, "purchaserName": &purchaser_name, "purchaserAddress": &purchaser_address}),
    )?;
    let ctx = services.context().await?;
    let r = services
        .app()?
        .tax_invoices
        .issue(
            &ctx,
            sale_id,
            pos_application::tax_invoice::Purchaser {
                tin: purchaser_tin,
                name: purchaser_name,
                address: purchaser_address,
            },
        )
        .await
        .map_err(err)?;
    Ok(crate::dto::ReceiptDto::from_rendered(&r))
}

/// A sale's tax invoice as issued, for 58 or 80 mm paper; `null` if none was issued.
pub async fn tax_invoice_get(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    width_mm: Option<u32>,
) -> Result<Option<crate::dto::ReceiptDto>, ApiError> {
    let ctx = services.context().await?;
    let r = services
        .app()?
        .tax_invoices
        .get(&ctx, sale_id, width_mm)
        .await
        .map_err(err)?;
    Ok(r.as_ref().map(crate::dto::ReceiptDto::from_rendered))
}

/// Prints a sale's tax invoice; later copies are marked as copies.
pub async fn tax_invoice_print(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services
        .app()?
        .prints
        .print_tax_invoice(&ctx, sale_id)
        .await
        .map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

/// Saves a sale's tax invoice as a PDF (receipt width or A4) where the user chooses.
pub async fn tax_invoice_export_pdf(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    paper: crate::dto::PdfPaperDto,
) -> Result<Option<crate::dto::SavedFileDto>, ApiError> {
    let ctx = services.context().await?;
    save_pdf(
        services,
        &ctx,
        pos_application::receipts::ReceiptOf::TaxInvoice(sale_id),
        paper,
    )
    .await
}

/// A return's refund receipt as stored, rendered for 58 or 80 mm paper.
pub async fn return_receipt_get(
    services: &AppServices,
    return_id: pos_domain::ReturnId,
    width_mm: Option<u32>,
) -> Result<crate::dto::ReceiptDto, ApiError> {
    let ctx = services.context().await?;
    let r = services
        .app()?
        .receipts
        .for_return(&ctx, return_id, width_mm)
        .await
        .map_err(err)?;
    Ok(crate::dto::ReceiptDto::from_rendered(&r))
}

/// Prints a return's refund receipt (later copies are reprints).
pub async fn return_receipt_print(
    services: &AppServices,
    return_id: pos_domain::ReturnId,
) -> Result<crate::dto::PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let job = services
        .app()?
        .prints
        .print_return(&ctx, return_id)
        .await
        .map_err(err)?;
    Ok(crate::dto::PrintJobDto::from_record(&job))
}

/// Saves a sale's receipt (`saleId`) or a return's refund receipt (`returnId`) as a PDF
/// (E13-T04, AT-08: no printer needed). Rust renders it, asks where to save it with the
/// system dialog, and writes the file; a screen never names a path. `null` when the
/// user cancels the dialog. Audited as `receipt.exported_pdf`.
pub async fn receipt_export_pdf(
    services: &AppServices,
    sale_id: Option<pos_domain::SaleId>,
    return_id: Option<pos_domain::ReturnId>,
    paper: crate::dto::PdfPaperDto,
) -> Result<Option<crate::dto::SavedFileDto>, ApiError> {
    use pos_application::receipts::ReceiptOf;
    let ctx = services.context().await?;
    let of = match (sale_id, return_id) {
        (Some(s), None) => ReceiptOf::Sale(s),
        (None, Some(r)) => ReceiptOf::Return(r),
        _ => {
            return Err(err(pos_application::context::AppError::Validation(
                "name a sale or a return".into(),
                pos_domain::ErrorCode::ValidationFailed,
            )));
        }
    };
    save_pdf(services, &ctx, of, paper).await
}

/// Writes `bytes` to `path` (the dialog has already asked about replacing an existing
/// file) through a temporary file beside it and a rename, so a half-written file is never
/// left under the chosen name.
pub(crate) fn write_replacing(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path.file_name().and_then(|f| f.to_str()).unwrap_or("receipt.pdf");
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

// ---------- sales history (E12-T03) ----------

/// Completed sales on this device, newest first, a page at a time. `after` is the previous
/// page's `next`; `limit` defaults to 50 (at most 200).
pub async fn sales_list(
    services: &AppServices,
    filter: crate::dto::SalesFilterDto,
    after: Option<String>,
    limit: Option<u32>,
) -> Result<crate::dto::SalesPageDto, ApiError> {
    card_guard::check("sales_list", &json!({"filter": &filter, "after": &after}))?;
    let ctx = services.context().await?;
    let filter = filter.into_filter()?;
    let page = services
        .app()?
        .sales
        .list(&ctx, &filter, after.as_deref(), limit)
        .await
        .map_err(err)?;
    Ok(crate::dto::SalesPageDto::from_page(&page))
}

/// One completed sale as recorded: lines, discounts, tax, tenders and the returns made since.
pub async fn sales_get(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
) -> Result<crate::dto::SaleDetailDto, ApiError> {
    let ctx = services.context().await?;
    let d = services.app()?.sales.get(&ctx, sale_id).await.map_err(err)?;
    let correctable = services.app()?.sales.correctable(&ctx, &d).map_err(err)?;
    Ok(crate::dto::SaleDetailDto::from_detail(&d, correctable))
}

/// Counts a payment of a finished sale as what it was, such as a card recorded as cash (POS-018).
/// A cashier needs a manager (APPROVAL_REQUIRED). Not once the drawer it is in was counted.
pub async fn sale_correct_payment(
    services: &AppServices,
    sale_id: pos_domain::SaleId,
    tender_id: pos_domain::TenderId,
    kind: pos_domain::settlement::TenderKind,
    reference: Option<String>,
    approval_token_id: Option<ApprovalId>,
) -> Result<crate::dto::SaleDetailDto, ApiError> {
    card_guard::check("sale_correct_payment", &json!({"reference": &reference}))?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let app = services.app()?;
    let res = app
        .sales
        .correct_payment(&ctx, sale_id, tender_id, kind, reference.as_deref())
        .await
        .map(|d| crate::dto::SaleDetailDto::from_detail(&d, true))
        .map_err(err);
    services.settle(token, &res);
    res
}

// ---------- inventory documents (E11-T02/T03) ----------

/// Posts an opening-stock, goods-received, adjustment or write-off document in one
/// transaction. Receiving needs `InventoryReceive`; adjusting and writing off need
/// `InventoryAdjust`. Posted documents cannot be edited: post a correcting one.
pub async fn inventory_post_document(
    services: &AppServices,
    draft: crate::dto::DocumentDraftDto,
) -> Result<crate::dto::PostedDocumentDto, ApiError> {
    card_guard::check("inventory_post_document", &json!({"draft": &draft}))?;
    let ctx = services.context().await?;
    let draft = draft.into_domain()?;
    let posted = services.app()?.stock.post(&ctx, draft).await.map_err(err)?;
    Ok(crate::dto::PostedDocumentDto::from_posted(&posted))
}

/// E11-T06: stock balances that differ from the sum of their movements (empty is healthy).
pub async fn stock_verify(services: &AppServices) -> Result<Vec<crate::dto::StockDriftDto>, ApiError> {
    let ctx = services.context().await?;
    let d = services.app()?.stock.verify(&ctx).await.map_err(err)?;
    Ok(crate::dto::StockDriftDto::list(&d))
}

/// E11-T06 (owner, diagnostics): recomputes every balance from the movements in one
/// transaction, audited. Returns what was wrong before.
pub async fn stock_rebuild(services: &AppServices) -> Result<Vec<crate::dto::StockDriftDto>, ApiError> {
    let ctx = services.context().await?;
    let d = services.app()?.stock.rebuild(&ctx).await.map_err(err)?;
    Ok(crate::dto::StockDriftDto::list(&d))
}

/// E11-T05: stock on hand for every stock-tracked item (OK / Low / Negative), for anyone who
/// can see inventory. `lowOnly` keeps low and negative items.
pub async fn stock_overview(
    services: &AppServices,
    low_only: bool,
) -> Result<crate::dto::StockReportDto, ApiError> {
    let ctx = services.context().await?;
    let rows = services
        .app()?
        .reports
        .stock_overview(&ctx, low_only)
        .await
        .map_err(err)?;
    Ok(crate::dto::StockReportDto::from_rows(&rows, ctx.now()))
}

/// Who goods came from, the latest first: so that a name is typed once.
pub async fn stock_suppliers(services: &AppServices) -> Result<Vec<String>, ApiError> {
    let ctx = services.context().await?;
    services.app()?.stock.suppliers(&ctx).await.map_err(err)
}

/// One posted stock document (goods received, adjustment, write-off, opening stock).
pub async fn stock_document_get(
    services: &AppServices,
    document_id: pos_domain::InventoryDocumentId,
) -> Result<crate::dto::StockDocumentDto, ApiError> {
    let ctx = services.context().await?;
    let doc = services
        .app()?
        .stock
        .document(&ctx, document_id)
        .await
        .map_err(err)?;
    Ok(crate::dto::StockDocumentDto::from_view(doc))
}

/// E11-T05: one item's stock movements, newest first, with what caused each.
pub async fn stock_history(
    services: &AppServices,
    variant_id: VariantId,
    limit: u32,
) -> Result<Vec<crate::dto::StockHistoryDto>, ApiError> {
    let ctx = services.context().await?;
    let rows = services
        .app()?
        .stock
        .history(&ctx, variant_id, limit)
        .await
        .map_err(err)?;
    Ok(crate::dto::StockHistoryDto::list(&rows))
}

/// Renders a receipt, refund or tax invoice as a PDF, asks where to save it (Rust opens the
/// dialog: a screen never names a path), writes it and records the export.
pub(crate) async fn save_pdf(
    services: &AppServices,
    ctx: &pos_application::context::CommandContext,
    of: pos_application::receipts::ReceiptOf,
    paper: crate::dto::PdfPaperDto,
) -> Result<Option<crate::dto::SavedFileDto>, ApiError> {
    let app = services.app()?;
    let logo = crate::api::config::stored_logo(services).await;
    let pdf = app
        .receipt_pdfs
        .render(ctx, of, paper.into_domain(), logo.as_ref())
        .await
        .map_err(err)?;
    let Some(path) = services.save_where(&pdf.file_name, "PDF", "pdf").await else {
        return Ok(None);
    };
    write_replacing(&path, &pdf.bytes).map_err(ApiError::internal)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    app.receipt_pdfs
        .record(ctx, &pdf, &file_name)
        .await
        .map_err(err)?;
    services.file_dialog.saved(&path);
    Ok(Some(crate::dto::SavedFileDto {
        path: path.display().to_string(),
        file_name,
    }))
}
