//! Draft cart use cases (E09-T01, POS-001..003, POS-011, BAR-005).

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::queries::{CartQueries, CatalogQueries, PricingSettings};
use crate::{LocalStore, WriteSet};
use pos_domain::cart::{AddVia, Cart, CartChange, CartLine, CartStatus, SellableVariant};
use pos_domain::catalog::CatalogError;
use pos_domain::pricing::{Discount, PricedCart, PricedLine, price_cart};
use pos_domain::time::{business_date, parse_time_zone};
use pos_domain::{BusinessDate, CartLineId, Money, Permission, Quantity, ScanEventId, UserId, VariantId};
use std::sync::Arc;
use tokio::sync::Mutex;

/// The cart as the UI shows it: lines plus the totals Rust computed (ADR-025).
#[derive(Clone, Debug, PartialEq)]
pub struct CartView {
    pub cart: Cart,
    pub priced: PricedCart,
    pub settings: PricingSettings,
    /// Lines whose current catalogue price differs from the price the cashier last saw,
    /// highlighted when a recovered or parked cart is resumed (E09-T02, POS-011).
    pub repriced_lines: Vec<CartLineId>,
    /// E11-T04: per stock-tracked variant whose quantity in the cart is more than the
    /// sellable stock on hand, that on-hand quantity ("Only 2 in stock"). A hint only: the
    /// negative-stock policy decides at completion.
    pub short_stock: std::collections::BTreeMap<pos_domain::VariantId, Quantity>,
}

pub struct CartService {
    store: Arc<dyn LocalStore>,
    pub(crate) carts: Arc<dyn CartQueries>,
    pub(crate) catalog: Arc<dyn CatalogQueries>,
    /// Stock on hand for the "only N in stock" hint; none means no hints.
    stock: Option<Arc<dyn crate::queries::StockQueries>>,
    /// The till's scale (E20-T06): items sold by weight are weighed while one is set up.
    pub(crate) scale: Option<Arc<crate::scale::Scale>>,
    /// The kitchen's printers and the order numbers; none means that orders are not sent anywhere.
    pub(crate) kitchen: Option<Arc<dyn crate::kitchen::KitchenQueries>>,
    /// Serializes load → change → save. Operations run concurrently, and two fast scans
    /// must both count. The store's revision check is the backstop if this is bypassed.
    lock: Mutex<()>,
    /// Whether the cart left open by the last run has been offered back (E09-T02). One
    /// service lives as long as the app, so this is "since the app started".
    recovery: std::sync::Mutex<Recovery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    /// Not looked yet: the first check after start decides.
    Unchecked,
    /// The open cart was left by the last run and waits for Resume or Discard.
    Pending(pos_domain::CartId),
    Done,
}

/// The cart the last run left open (POS-011), for the "Recovered cart" prompt.
#[derive(Clone, Debug, PartialEq)]
pub struct RecoveredCart {
    pub cart_id: pos_domain::CartId,
    pub revision: u64,
    pub lines: usize,
    pub total: Money,
    /// Lines whose price changed since they were added.
    pub repriced: usize,
    /// Money already recorded for it.
    pub paid: Money,
}

/// A cart as read from storage, with the revision a save must be based on.
pub(crate) struct Loaded {
    pub cart: Cart,
    /// `None`: never saved (a fresh empty cart).
    pub base: Option<u64>,
    /// Lines whose catalogue price changed since the cashier last saw them.
    pub repriced: Vec<CartLineId>,
}

impl CartService {
    pub fn new(
        store: Arc<dyn LocalStore>,
        carts: Arc<dyn CartQueries>,
        catalog: Arc<dyn CatalogQueries>,
    ) -> Self {
        Self {
            store,
            carts,
            catalog,
            stock: None,
            scale: None,
            kitchen: None,
            lock: Mutex::new(()),
            recovery: std::sync::Mutex::new(Recovery::Unchecked),
        }
    }

    /// Shows "only N in stock" hints on lines that exceed the stock on hand (E11-T04).
    pub fn with_stock(mut self, stock: Arc<dyn crate::queries::StockQueries>) -> Self {
        self.stock = Some(stock);
        self
    }

    /// Sends orders to the kitchen's printers and numbers them (POS-024).
    pub fn with_kitchen(mut self, kitchen: Arc<dyn crate::kitchen::KitchenQueries>) -> Self {
        self.kitchen = Some(kitchen);
        self
    }

    /// Sellable stock on hand at this register's location (E09-T04: shown in search). Empty
    /// when the service has no stock queries.
    pub async fn on_hand(
        &self,
        ctx: &CommandContext,
        variants: &[VariantId],
    ) -> Result<std::collections::BTreeMap<VariantId, Quantity>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        match &self.stock {
            Some(stock) if !variants.is_empty() => {
                Ok(stock.on_hand(ctx.register.location_id, variants).await?)
            }
            _ => Ok(std::collections::BTreeMap::new()),
        }
    }

    pub(crate) fn store(&self) -> &Arc<dyn LocalStore> {
        &self.store
    }

    /// The variant as it sells today: current price and resolved tax rates.
    pub(crate) async fn sellable(
        &self,
        ctx: &CommandContext,
        variant: VariantId,
    ) -> Result<SellableVariant, AppError> {
        let date = self.today(ctx, &self.carts.timezone().await?)?;
        Ok(self
            .carts
            .sellable(variant, date)
            .await?
            .ok_or(CatalogError::NotFound)?)
    }

    pub(crate) async fn exclusive(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lock.lock().await
    }

    pub(crate) fn today(&self, ctx: &CommandContext, timezone: &str) -> Result<BusinessDate, AppError> {
        let tz = parse_time_zone(timezone).map_err(|e| AppError::Internal(e.to_string()))?;
        business_date(ctx.now(), tz).map_err(|e| AppError::Internal(e.to_string()))
    }

    /// The open cart (re-read from storage and re-priced), or a new empty one.
    pub async fn current(&self, ctx: &CommandContext) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let loaded = self.load(ctx).await?;
        self.view(ctx, loaded.cart, Vec::new()).await
    }

    /// The cart the last run left open with items, until it is resumed or discarded
    /// (E09-T02, POS-011). Asked once after sign-in; `None` when there is nothing to offer.
    pub async fn recovery(&self, ctx: &CommandContext) -> Result<Option<RecoveredCart>, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let state = *self
            .recovery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wanted = match state {
            Recovery::Done => return Ok(None),
            Recovery::Pending(id) => Some(id),
            Recovery::Unchecked => None,
        };
        let loaded = self.load(ctx).await?;
        let offer = !loaded.cart.lines.is_empty()
            && loaded.base.is_some()
            && wanted.is_none_or(|id| id == loaded.cart.id);
        self.set_recovery(if offer {
            Recovery::Pending(loaded.cart.id)
        } else {
            Recovery::Done
        });
        if !offer {
            return Ok(None);
        }
        let repriced = loaded.repriced.len();
        let view = self.view(ctx, loaded.cart, Vec::new()).await?;
        Ok(Some(RecoveredCart {
            cart_id: view.cart.id,
            revision: view.cart.revision,
            lines: view.cart.lines.len(),
            total: view.priced.total,
            repriced,
            paid: Money::checked_sum(view.cart.payments.iter().map(|p| p.amount))
                .map_err(|e| AppError::Internal(e.to_string()))?,
        }))
    }

    /// Resume: the recovered cart becomes the sale in progress, priced as items sell now,
    /// with the lines whose price changed marked.
    pub async fn resume_recovered(&self, ctx: &CommandContext) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let loaded = self.load(ctx).await?;
        if loaded.base.is_some() && !loaded.cart.lines.is_empty() {
            let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_RECOVERED, "cart", loaded.cart.id)
                .with_metadata(serde_json::json!({
                    "lines": loaded.cart.lines.len(),
                    "repriced": loaded.repriced.len(),
                }));
            self.store
                .apply(WriteSet::builder(ctx.write_context()).audit(entry).build()?)
                .await?;
        }
        self.set_recovery(Recovery::Done);
        self.view(ctx, loaded.cart, loaded.repriced).await
    }

    /// Discard: empties the recovered cart, audited as `cart.recovery_discarded`. Needs the
    /// same right as clearing a cart; `revision` is the one the prompt showed.
    pub async fn discard_recovered(&self, ctx: &CommandContext, revision: u64) -> Result<CartView, AppError> {
        ctx.authorize(Permission::CartClear)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let change = cart.clear(revision).map_err(cart_err)?;
        let CartChange::Cleared { lines } = change else {
            unreachable!("clear returns Cleared")
        };
        let told = self.call_off(ctx, &mut cart).await?;
        let view = self
            .save_telling(
                ctx,
                cart,
                base,
                Some(Audited::new(
                    audit::CART_RECOVERY_DISCARDED,
                    serde_json::json!({ "lines": lines }),
                    None,
                )),
                None,
                told,
            )
            .await?;
        self.set_recovery(Recovery::Done);
        Ok(view)
    }

    fn set_recovery(&self, state: Recovery) {
        *self
            .recovery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = state;
    }

    pub(crate) async fn load(&self, ctx: &CommandContext) -> Result<Loaded, AppError> {
        let date = self.today(ctx, &self.carts.timezone().await?)?;
        let Some(stored) = self.carts.open_cart(ctx.register.register_id).await? else {
            return Ok(Loaded {
                cart: Cart::new(ctx.ids.as_ref()),
                base: None,
                repriced: Vec::new(),
            });
        };
        let revision = stored.revision;
        let (cart, repriced) = self.to_cart(stored, date).await?;
        Ok(Loaded {
            cart,
            base: Some(revision),
            repriced,
        })
    }

    /// A stored cart's lines, priced as they sell on `date` (current prices: a parked or
    /// recovered cart picks up any price change), and the lines whose catalogue price is
    /// not the one last seen. A price override or a price label fixes the line, so those
    /// never count as changed.
    async fn to_cart(
        &self,
        stored: crate::queries::StoredCart,
        date: BusinessDate,
    ) -> Result<(Cart, Vec<CartLineId>), AppError> {
        let mut lines = Vec::with_capacity(stored.lines.len());
        let mut repriced = Vec::new();
        for l in stored.lines {
            let variant = self
                .carts
                .sellable(l.variant_id, date)
                .await?
                .ok_or(CatalogError::NotFound)?;
            let fixed = l.price_override.is_some()
                || matches!(l.label, Some(pos_domain::cart::CartLabel::Price { .. }));
            if !fixed
                && l.price_seen
                    .is_some_and(|seen| seen != variant.catalogue_price(stored.wholesale))
            {
                repriced.push(l.line_id);
            }
            lines.push(CartLine {
                id: l.line_id,
                variant,
                quantity: l.quantity,
                price_override: l.price_override,
                line_discount: l.line_discount,
                added_via: l.added_via,
                label: l.label,
                note: l.note,
                extra_of: l.extra_of,
            });
        }
        let cart = Cart {
            id: stored.cart_id,
            status: CartStatus::Open,
            lines,
            order_discount: stored.order_discount,
            wholesale: stored.wholesale,
            no_service_charge: stored.no_service_charge,
            payments: stored.payments,
            order: stored.order,
            revision: stored.revision,
            void_reason: None,
        };
        Ok((cart, repriced))
    }

    pub(crate) async fn view(
        &self,
        ctx: &CommandContext,
        cart: Cart,
        repriced: Vec<CartLineId>,
    ) -> Result<CartView, AppError> {
        let mut settings = self.carts.pricing_settings().await?;
        let today = self.today(ctx, &settings.timezone)?;
        settings.charges = settings.charges.on(today, &settings.charge_changes);
        let policy = settings.policy_for(&cart, today);
        let priced = price_cart(&cart.pricing_lines(), cart.order_discount.as_ref(), &policy)
            .map_err(|e| AppError::Validation(e.to_string(), pos_domain::HasErrorCode::error_code(&e)))?;
        let mut short_stock = std::collections::BTreeMap::new();
        if let Some(stock) = &self.stock {
            // The cart's total per tracked variant (one item may be on several lines).
            let mut wanted: std::collections::BTreeMap<pos_domain::VariantId, i64> =
                std::collections::BTreeMap::new();
            for l in cart.lines.iter().filter(|l| l.variant.track_stock) {
                *wanted.entry(l.variant.variant_id).or_default() += l.quantity.milli();
            }
            if !wanted.is_empty() {
                let variants: Vec<_> = wanted.keys().copied().collect();
                let on_hand = stock.on_hand(ctx.register.location_id, &variants).await?;
                for (v, qty) in wanted {
                    let have = on_hand.get(&v).copied().unwrap_or(Quantity::ZERO);
                    if qty > have.milli() {
                        short_stock.insert(v, have);
                    }
                }
            }
        }
        Ok(CartView {
            cart,
            priced,
            settings,
            repriced_lines: repriced,
            short_stock,
        })
    }

    /// Persists the cart; audits the sensitive changes (clear, void, override, discount).
    /// `scan` is recorded in the same transaction, so a delivery counts exactly once.
    pub(crate) async fn save(
        &self,
        ctx: &CommandContext,
        cart: Cart,
        base: Option<u64>,
        audited: Option<Audited>,
        scan: Option<ScanEventId>,
    ) -> Result<CartView, AppError> {
        self.save_telling(ctx, cart, base, audited, scan, crate::kitchen::Told::default())
            .await
    }

    /// [`Self::save`], with what the kitchen hears of the change in the same transaction.
    pub(crate) async fn save_telling(
        &self,
        ctx: &CommandContext,
        cart: Cart,
        base: Option<u64>,
        audited: Option<Audited>,
        scan: Option<ScanEventId>,
        told: crate::kitchen::Told,
    ) -> Result<CartView, AppError> {
        let actor = ctx.actor()?.clone();
        // Validate the result prices before writing (e.g. a discount larger than the line).
        let view = self.view(ctx, cart.clone(), Vec::new()).await?;
        let mut b = WriteSet::builder(ctx.write_context()).put_cart(cart.clone(), actor.user_id, base);
        b = told.write(b);
        if let Some(id) = scan {
            b = b.record_scan(id);
        }
        if let Some(a) = audited {
            let mut entry =
                AuditEntry::new(ctx.ids.as_ref(), a.action, "cart", cart.id).with_metadata(a.metadata);
            if let Some(approver) = a.approver {
                entry = entry.with_approver(approver);
            }
            b = b.audit(entry);
        }
        self.store.apply(b.build()?).await?;
        Ok(view)
    }

    /// Adds a variant (search / quick-select). `qty: None` uses the variant's scan unit.
    pub async fn add_variant(
        &self,
        ctx: &CommandContext,
        variant: VariantId,
        qty: Option<Quantity>,
        via: AddVia,
    ) -> Result<(CartView, CartChange), AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let sellable = self.sellable(ctx, variant).await?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let qty = qty.unwrap_or(Quantity::ONE);
        let change = cart.add(sellable, qty, via, ctx.ids.as_ref()).map_err(cart_err)?;
        Ok((self.save(ctx, cart, base, None, None).await?, change))
    }

    pub async fn set_quantity(
        &self,
        ctx: &CommandContext,
        line: CartLineId,
        qty: Quantity,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        cart.set_quantity(line, qty).map_err(cart_err)?;
        self.save(ctx, cart, base, None, None).await
    }

    pub async fn remove_line(&self, ctx: &CommandContext, line: CartLineId) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        cart.remove_line(line).map_err(cart_err)?;
        self.save(ctx, cart, base, None, None).await
    }

    /// Line discount. Permission thresholds and manager approval arrive with E08-T02.
    /// A line discount (POS-004, E08-T02). Above the cashier limit it needs a reason and
    /// `DiscountAboveThreshold`: a cashier gets `APPROVAL_REQUIRED` for exactly that rate.
    /// The limit applies to the effective rate, so a fixed amount cannot get round it.
    pub async fn set_line_discount(
        &self,
        ctx: &CommandContext,
        line: CartLineId,
        discount: Option<Discount>,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::CartLineDiscount)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let before = self.view(ctx, cart.clone(), Vec::new()).await?;
        cart.set_line_discount(line, discount.clone()).map_err(cart_err)?;
        let after = self.view(ctx, cart.clone(), Vec::new()).await?;
        let (old, new) = (line_priced(&before, line)?, line_priced(&after, line)?);
        // A deal that takes the place of the discount is the shop's own, not the cashier's.
        let rate = match discount {
            Some(_) => effective_ppm(new.line_discount, new.gross),
            None => 0,
        };
        let approver = discount_approval(ctx, (&before, &after), rate, discount.as_ref())?;
        if let Some(d) = cart
            .lines
            .iter_mut()
            .find(|l| l.id == line)
            .and_then(|l| l.line_discount.as_mut())
        {
            d.authorized_by = approver;
        }
        let metadata = serde_json::json!({
            "line": line,
            "discount": discount,
            "effectivePpm": rate,
            "beforeMinor": old.total.minor().to_string(),
            "afterMinor": new.total.minor().to_string(),
        });
        self.save(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_DISCOUNT_APPLIED, metadata, approver)),
            None,
        )
        .await
    }

    /// An order discount, allocated across lines by Rust (ADR-004). Same limit and
    /// approval rule as line discounts, on the rate of the order after line discounts.
    pub async fn set_order_discount(
        &self,
        ctx: &CommandContext,
        discount: Option<Discount>,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::CartOrderDiscount)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let before = self.view(ctx, cart.clone(), Vec::new()).await?;
        cart.set_order_discount(discount.clone()).map_err(cart_err)?;
        let after = self.view(ctx, cart.clone(), Vec::new()).await?;
        let p = &after.priced;
        let base_amount = p
            .subtotal
            .checked_sub(p.line_discount_total)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let rate = effective_ppm(p.order_discount_total, base_amount);
        let approver = discount_approval(ctx, (&before, &after), rate, discount.as_ref())?;
        if let Some(d) = cart.order_discount.as_mut() {
            d.authorized_by = approver;
        }
        let metadata = serde_json::json!({
            "order": discount,
            "effectivePpm": rate,
            "beforeMinor": before.priced.total.minor().to_string(),
            "afterMinor": after.priced.total.minor().to_string(),
        });
        self.save(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_DISCOUNT_APPLIED, metadata, approver)),
            None,
        )
        .await
    }

    /// Sets the unit price of a line. Needs `PriceOverride` (a cashier: approval) and a reason.
    pub async fn override_price(
        &self,
        ctx: &CommandContext,
        line: CartLineId,
        price: Money,
        reason: &str,
    ) -> Result<CartView, AppError> {
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let approver = ctx.authorize_with_approval(Permission::PriceOverride, cart.id, None)?;
        let reason = required_reason(reason, "a price change")?;
        let before = cart
            .lines
            .iter()
            .find(|l| l.id == line)
            .map(|l| cart.unit_price(l));
        cart.override_price(line, price).map_err(cart_err)?;
        let metadata = serde_json::json!({
            "line": line,
            "fromMinor": before.map(|m| m.minor().to_string()),
            "toMinor": price.minor().to_string(),
            "reason": reason,
        });
        self.save(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_PRICE_OVERRIDDEN, metadata, approver)),
            None,
        )
        .await
    }

    /// Sells this cart at wholesale prices, or at retail again. While the shop asks for it, a
    /// cashier needs a manager to turn it on.
    pub async fn set_wholesale(&self, ctx: &CommandContext, on: bool) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let before = self.view(ctx, cart.clone(), Vec::new()).await?;
        let approver = if on && before.settings.wholesale_needs_manager {
            ctx.authorize_with_approval(Permission::WholesalePrices, cart.id, None)?
        } else {
            None
        };
        if cart.wholesale == on {
            return Ok(before);
        }
        cart.set_wholesale(on).map_err(cart_err)?;
        let after = self.view(ctx, cart.clone(), Vec::new()).await?;
        let metadata = serde_json::json!({
            "on": on,
            "beforeMinor": before.priced.total.minor().to_string(),
            "afterMinor": after.priced.total.minor().to_string(),
        });
        self.save(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_WHOLESALE_SET, metadata, approver)),
            None,
        )
        .await
    }

    /// Takes the shop's service charge off this sale, such as for takeaway, or puts it back.
    pub async fn set_service_charge(&self, ctx: &CommandContext, on: bool) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let before = self.view(ctx, cart.clone(), Vec::new()).await?;
        cart.set_service_charge(on).map_err(cart_err)?;
        let metadata = serde_json::json!({
            "on": on,
            "beforeMinor": before.priced.service_charge_total.minor().to_string(),
        });
        self.save(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_SERVICE_CHARGE_SET, metadata, None)),
            None,
        )
        .await
    }

    /// POS-003 with confirmation in the UI and a revision guard here.
    pub async fn clear(&self, ctx: &CommandContext, revision: u64) -> Result<CartView, AppError> {
        ctx.authorize(Permission::CartClear)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let change = cart.clear(revision).map_err(cart_err)?;
        let CartChange::Cleared { lines } = change else {
            unreachable!("clear returns Cleared")
        };
        let metadata = serde_json::json!({ "lines": lines });
        let told = self.call_off(ctx, &mut cart).await?;
        self.save_telling(
            ctx,
            cart,
            base,
            Some(Audited::new(audit::CART_CLEARED, metadata, None)),
            None,
            told,
        )
        .await
    }

    /// RET-001: abandon the draft with a reason. Returns a fresh empty cart.
    pub async fn void(
        &self,
        ctx: &CommandContext,
        revision: u64,
        reason: &str,
    ) -> Result<CartView, AppError> {
        let guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        // An empty cart is simply closed; a cart with lines needs CartVoid (cashier: approval).
        let approver = if cart.lines.is_empty() {
            ctx.authorize(Permission::SaleComplete)?;
            None
        } else {
            ctx.authorize_with_approval(Permission::CartVoid, cart.id, None)?
        };
        let lines = cart.lines.len();
        cart.void(revision, reason).map_err(cart_err)?;
        let meta = serde_json::json!({ "lines": lines, "reason": cart.void_reason });
        let actor = ctx.actor()?.clone();
        let mut entry =
            AuditEntry::new(ctx.ids.as_ref(), audit::CART_VOIDED, "cart", cart.id).with_metadata(meta);
        if let Some(a) = approver {
            entry = entry.with_approver(a);
        }
        let told = self.call_off(ctx, &mut cart).await?;
        let set = told
            .write(WriteSet::builder(ctx.write_context()).put_cart(cart.clone(), actor.user_id, base))
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        drop(guard);
        self.current(ctx).await
    }
}

/// At most this many parked carts per register (POS-012): beyond it, finish or discard some.
pub const MAX_PARKED: usize = 20;
/// At most this many bills on tables.
pub const MAX_TABLES: usize = 200;
/// The longest label a parked cart can have.
pub const MAX_PARKED_LABEL: usize = 40;

/// A parked cart as the list shows it (POS-012).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedSummary {
    pub cart_id: pos_domain::CartId,
    pub label: Option<String>,
    /// The table, the order's number, and what the kitchen and the guests have been told.
    pub order: pos_domain::order::Order,
    /// What the kitchen has not heard yet.
    pub unsent: Vec<pos_domain::order::Change>,
    pub opened_at: pos_domain::Timestamp,
    pub parked_at: pos_domain::Timestamp,
    pub parked_by_name: String,
    pub lines: usize,
    /// The names of its first items, to tell it by where it has no label.
    pub items: Vec<String>,
    /// At today's prices.
    pub total: Money,
}

/// As many item names as tell one parked cart from another.
const TOLD_BY: usize = 3;

impl CartService {
    /// POS-012: sets the open cart aside with an optional label and starts an empty one.
    pub async fn park(
        &self,
        ctx: &CommandContext,
        revision: u64,
        label: Option<&str>,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let label = checked_label(label)?;
        cart.park(revision).map_err(cart_err)?;
        let base = base.ok_or_else(|| cart_err(pos_domain::cart::CartError::Empty))?;
        self.room_to_park(ctx, &cart).await?;
        let priced = self.view(ctx, cart.clone(), Vec::new()).await?.priced;
        let actor = ctx.actor()?.clone();
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_PARKED, "cart", cart.id).with_metadata(
            serde_json::json!({
                "lines": cart.lines.len(),
                "totalMinor": priced.total.minor().to_string(),
                "label": label,
                "table": cart.order.table,
            }),
        );
        let set = WriteSet::builder(ctx.write_context())
            .park_cart(cart.id, base, label, actor.user_id)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        drop(guard);
        self.current(ctx).await
    }

    /// Whether there is room for one more. A full house is no reason to stop: tables have a limit of
    /// their own.
    pub(crate) async fn room_to_park(&self, ctx: &CommandContext, cart: &Cart) -> Result<(), AppError> {
        let at_table = cart.order.table.is_some();
        let most = if at_table { MAX_TABLES } else { MAX_PARKED };
        let parked = self.carts.parked_carts(ctx.register.register_id).await?;
        let alike = parked
            .iter()
            .filter(|p| p.cart.order.table.is_some() == at_table)
            .count();
        if alike >= most {
            return Err(AppError::Validation(
                format!("{most} carts are already parked on this till: finish or discard one first"),
                pos_domain::ErrorCode::ValidationFailed,
            ));
        }
        Ok(())
    }

    /// The parked carts on this register, oldest first, priced as they would sell today.
    pub async fn parked(&self, ctx: &CommandContext) -> Result<Vec<ParkedSummary>, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let settings = self.carts.pricing_settings().await?;
        let date = self.today(ctx, &settings.timezone)?;
        let mut out = Vec::new();
        for p in self.carts.parked_carts(ctx.register.register_id).await? {
            let (cart, _) = self.to_cart(p.cart, date).await?;
            let policy = settings.policy_for(&cart, date);
            let total = price_cart(&cart.pricing_lines(), cart.order_discount.as_ref(), &policy)
                .map_err(|e| AppError::Validation(e.to_string(), pos_domain::HasErrorCode::error_code(&e)))?
                .total;
            out.push(ParkedSummary {
                cart_id: cart.id,
                label: p.label,
                unsent: cart.unsent(),
                order: cart.order.clone(),
                opened_at: p.opened_at,
                parked_at: p.parked_at,
                parked_by_name: p.parked_by_name,
                lines: cart.lines.len(),
                items: cart
                    .lines
                    .iter()
                    .take(TOLD_BY)
                    .map(|l| l.variant.name.clone())
                    .collect(),
                total,
            });
        }
        Ok(out)
    }

    /// The label of a parked cart, given after it was parked. Empty takes it away.
    pub async fn label_parked(
        &self,
        ctx: &CommandContext,
        cart_id: pos_domain::CartId,
        label: &str,
    ) -> Result<Vec<ParkedSummary>, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let label = checked_label(Some(label))?;
        let set = WriteSet::builder(ctx.write_context())
            .label_parked_cart(cart_id, label)
            .build()?;
        self.store.apply(set).await?;
        self.parked(ctx).await
    }

    /// POS-012: makes a parked cart the open one again, at today's prices. A cart that is open
    /// with items is parked in the same step; an empty one is simply closed.
    pub async fn resume(
        &self,
        ctx: &CommandContext,
        cart_id: pos_domain::CartId,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let guard = self.exclusive().await;
        let parked = self
            .carts
            .parked_carts(ctx.register.register_id)
            .await?
            .into_iter()
            .find(|p| p.cart.cart_id == cart_id)
            .ok_or_else(|| {
                AppError::Validation(
                    "that cart is no longer parked (someone resumed or discarded it)".into(),
                    pos_domain::ErrorCode::CartRevisionMismatch,
                )
            })?;
        // Someone else is being served: their sale takes the place of the one that comes back.
        let open = self.load(ctx).await?;
        let b = self
            .set_aside(ctx, open, WriteSet::builder(ctx.write_context()), Some(cart_id))
            .await?;
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_RESUMED, "cart", cart_id).with_metadata(
            serde_json::json!({
                "lines": parked.cart.lines.len(),
                "label": parked.label,
                "parkedBy": parked.parked_by.to_string(),
                "parkedAt": parked.parked_at.to_rfc3339(),
            }),
        );
        self.store
            .apply(b.resume_cart(cart_id).audit(entry).build()?)
            .await?;
        // Priced as it sells now; the lines whose price changed while parked are marked.
        let resumed = self.load(ctx).await?;
        drop(guard);
        self.view(ctx, resumed.cart, resumed.repriced).await
    }

    /// POS-012: voids a parked cart without resuming it (a customer who never came back).
    /// Like voiding a sale, a cashier needs approval and a reason.
    pub async fn discard_parked(
        &self,
        ctx: &CommandContext,
        cart_id: pos_domain::CartId,
        reason: &str,
    ) -> Result<Vec<ParkedSummary>, AppError> {
        let approver = ctx.authorize_with_approval(Permission::CartVoid, cart_id, None)?;
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(cart_err(pos_domain::cart::CartError::ReasonRequired));
        }
        let parked = self
            .carts
            .parked_carts(ctx.register.register_id)
            .await?
            .into_iter()
            .find(|p| p.cart.cart_id == cart_id)
            .ok_or_else(|| {
                AppError::Validation(
                    "that cart is no longer parked (someone resumed or discarded it)".into(),
                    pos_domain::ErrorCode::CartRevisionMismatch,
                )
            })?;
        let mut entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_PARKED_DISCARDED, "cart", cart_id)
            .with_metadata(serde_json::json!({
                "lines": parked.cart.lines.len(),
                "label": parked.label,
                "reason": reason,
            }));
        if let Some(a) = approver {
            entry = entry.with_approver(a);
        }
        let date = self.today(ctx, &self.carts.timezone().await?)?;
        let (mut cart, _) = self.to_cart(parked.cart, date).await?;
        let told = self.call_off(ctx, &mut cart).await?;
        let set = told
            .write(WriteSet::builder(ctx.write_context()))
            .discard_parked_cart(cart_id, reason.to_owned())
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        self.parked(ctx).await
    }
}

fn checked_label(label: Option<&str>) -> Result<Option<String>, AppError> {
    let label = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned);
    if label
        .as_ref()
        .is_some_and(|l| l.chars().count() > MAX_PARKED_LABEL)
    {
        return Err(AppError::Validation(
            format!("a label is at most {MAX_PARKED_LABEL} characters"),
            pos_domain::ErrorCode::ValidationFailed,
        ));
    }
    Ok(label)
}

/// An audit entry for a cart change.
pub(crate) struct Audited {
    action: audit::AuditAction,
    metadata: serde_json::Value,
    approver: Option<UserId>,
}

impl Audited {
    pub(crate) fn new(
        action: audit::AuditAction,
        metadata: serde_json::Value,
        approver: Option<UserId>,
    ) -> Self {
        Self {
            action,
            metadata,
            approver,
        }
    }
}

fn line_priced(view: &CartView, line: CartLineId) -> Result<&PricedLine, AppError> {
    view.priced
        .lines
        .iter()
        .find(|l| l.line_id == line)
        .ok_or_else(|| cart_err(pos_domain::cart::CartError::LineNotFound))
}

/// `discount / base` in parts per million, rounded up so a limit cannot be slipped under
/// by rounding. Integer arithmetic only (ADR-001).
pub fn effective_ppm(discount: Money, base: Money) -> u32 {
    let (d, b) = (i128::from(discount.minor()), i128::from(base.minor()));
    if d <= 0 || b <= 0 {
        return 0;
    }
    let ppm = (d * 1_000_000 + b - 1) / b;
    u32::try_from(ppm.min(1_000_000)).unwrap_or(1_000_000)
}

/// What a line sells for less than it cost: after its discounts and its share of the order's, as
/// its price is written. `None`: it does not, or nobody entered what it cost.
pub fn below_cost(line: &pos_domain::cart::CartLine, priced: &PricedLine) -> Option<Money> {
    let cost = i128::from(line.variant.cost?.minor()) * i128::from(line.quantity.milli());
    let sells = priced
        .gross
        .checked_sub(priced.line_discount)
        .and_then(|m| m.checked_sub(priced.order_discount_alloc))
        .ok()?;
    let loss = cost / 1000 - i128::from(sells.minor());
    (loss > 0).then(|| Money::from_minor(i64::try_from(loss).unwrap_or(i64::MAX)))
}

/// Whether a change makes the shop lose more on some item than it did before.
fn loses_more(before: &CartView, after: &CartView) -> bool {
    let loss = |view: &CartView, line: CartLineId| {
        let priced = view.priced.lines.iter().find(|p| p.line_id == line)?;
        let line = view.cart.lines.iter().find(|l| l.id == line)?;
        below_cost(line, priced)
    };
    after
        .cart
        .lines
        .iter()
        .any(|l| loss(after, l.id) > loss(before, l.id))
}

/// E08-T02: above the cashier limit, a reason is required and the actor needs
/// `DiscountAboveThreshold` (or an approval from someone who has it). Below what an item cost, a
/// manager too, whatever the limit.
fn discount_approval(
    ctx: &CommandContext,
    (before, view): (&CartView, &CartView),
    rate: u32,
    discount: Option<&Discount>,
) -> Result<Option<UserId>, AppError> {
    if rate <= view.settings.discount_limit_ppm {
        return if discount.is_some() && view.settings.below_cost_needs_manager && loses_more(before, view) {
            ctx.authorize_with_approval(Permission::DiscountAboveThreshold, view.cart.id, Some(rate))
        } else {
            Ok(None)
        };
    }
    required_reason(
        discount.and_then(|d| d.reason.as_deref()).unwrap_or(""),
        "a discount above the limit",
    )?;
    ctx.authorize_with_approval(Permission::DiscountAboveThreshold, view.cart.id, Some(rate))
}

fn required_reason<'a>(reason: &'a str, what: &str) -> Result<&'a str, AppError> {
    let r = reason.trim();
    if r.is_empty() {
        return Err(AppError::Validation(
            format!("{what} needs a reason"),
            pos_domain::ErrorCode::ValidationFailed,
        ));
    }
    Ok(r)
}

pub(crate) fn cart_err(e: pos_domain::cart::CartError) -> AppError {
    let code = pos_domain::HasErrorCode::error_code(&e);
    AppError::Validation(e.to_string(), code)
}
