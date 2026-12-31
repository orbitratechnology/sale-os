//! Completing a sale (E09-T08, POS-008..010, AT-04/05). The flow of
//! docs/backlog/02-architecture-and-modules.md §4: one command, one transaction.
//!
//! Everything is decided before writing: price the cart, settle the tenders, build the
//! immutable snapshot, work out the stock movements and apply the negative-stock policy.
//! Then one write set records the receipt number, sale, lines, tenders, movements and
//! balances, closes the cart, and adds the audit row and the `sale.completed` event. It all
//! commits or none of it does; the UI shows "completed" only after the commit.
//!
//! The receipt number is allocated inside the transaction (gapless per register). The
//! event payload is built before that, so the store fills `receiptSeq`/`receiptNumber` into
//! it from the same slot ([`crate::OutboxDraft::with_receipt_number`]).
//!
//! ## Card payments taken on a terminal (E10-T02)
//!
//! [`CheckoutService::complete_sale_with_attempts`] also takes approved
//! [`PaymentAttempt`]s from [`crate::payments::ProviderPaymentFlow`]. Each becomes a
//! `card_external` tender, `confirmed`, confirmed by the provider when the provider approved
//! it (`confirmation_source = 'provider'`, `provider_code`, `external_reference` = the
//! provider reference), and is applied before the operator's tenders. The attempt is linked
//! to its tender in the same transaction, after being checked again there (still approved,
//! unused, this cart, this amount). Every sale, with or without attempts, is refused while
//! its cart has a card payment whose outcome is open or an approval it does not use: a card
//! must never be charged for a cart that is then paid another way.
//!
//! Why a separate method and not a field on `CompleteSale`/`TenderInput`: those are built by
//! `pos-runtime` and many tests as struct literals, and `TenderInput` is operator input.
//! Keeping terminal approvals out of it keeps the E10-T01 guarantee obvious: nothing typed
//! at the till can become a provider confirmation.

use crate::audit::{self, AuditEntry};
use crate::cart::{CartService, Loaded};
use crate::context::{AppError, CommandContext};
use crate::queries::{ReceiptQueries, SetupQueries, StockQueries};
use crate::records::RegisterMode;
use crate::write::{Counter, NumberSlot, sale_aggregate};
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::cart::RecordedPayment;
use pos_domain::inventory::{NegativeStockFlag, StockMovement, check_negative};
use pos_domain::payment::PaymentAttempt;
use pos_domain::sale::{SaleHeader, SaleMode, SaleSnapshot};
use pos_domain::settlement::{TenderInput, settle_with_confirmed};
use pos_domain::{CartId, ErrorCode, Permission};
use serde::Serialize;
use std::sync::Arc;

const RECEIPT: NumberSlot = NumberSlot("receipt");

pub struct CheckoutService {
    pub carts: Arc<CartService>,
    pub store: Arc<dyn LocalStore>,
    pub setup: Arc<dyn SetupQueries>,
    pub stock: Arc<dyn StockQueries>,
    pub receipts: Arc<dyn ReceiptQueries>,
}

/// `checkout_complete`'s input: the cart and revision the cashier saw, and the tenders.
#[derive(Clone, Debug)]
pub struct CompleteSale {
    pub cart_id: CartId,
    pub revision: u64,
    pub tenders: Vec<TenderInput>,
}

#[derive(Clone, Debug)]
pub struct CompletedSale {
    pub sale: SaleSnapshot,
    pub receipt_number: String,
    /// The `sale.completed` event's position in the outbox ("sync pending").
    pub outbox_sequence: u64,
    /// Variants this sale took below zero (allowed and flagged by the policy).
    pub negative_stock: Vec<NegativeStockFlag>,
    /// `receipt.auto_print`: the UI prints right away (after the commit, RCP-006).
    pub auto_print: bool,
    /// The cart was completed before and its answer was lost: this is that sale again. Nothing
    /// was charged, sold or opened a second time.
    pub repeated: bool,
}

/// The `sale.completed` v1 payload (07-contracts §4): self-contained.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaleCompletedV1<'a> {
    #[serde(flatten)]
    sale: &'a SaleSnapshot,
    location_id: pos_domain::LocationId,
    register_id: pos_domain::RegisterId,
    stock_movements: &'a [StockMovement],
}

/// Card, transfer, QR and other external payments: `ExternalTenderRecord`, and for a
/// cashier the `payments.cashier_external_tender` setting (the shop may keep them to
/// managers and owners). Payments taken on a terminal follow the same rule.
pub(crate) async fn authorize_external_tender(
    ctx: &CommandContext,
    setup: &dyn SetupQueries,
) -> Result<(), AppError> {
    ctx.authorize(Permission::ExternalTenderRecord)?;
    if ctx.actor()?.role == pos_domain::Role::Cashier && !setup.cashier_external_tender().await? {
        return Err(AppError::PermissionDenied(Permission::ExternalTenderRecord));
    }
    Ok(())
}

impl CheckoutService {
    pub async fn complete_sale(
        &self,
        ctx: &CommandContext,
        input: CompleteSale,
    ) -> Result<CompletedSale, AppError> {
        self.complete_sale_with_attempts(ctx, input, Vec::new()).await
    }

    /// [`Self::complete_sale`], also paid by card payments approved on a terminal (see the
    /// module documentation). `attempts` are applied first, in order, then `input.tenders`.
    pub async fn complete_sale_with_attempts(
        &self,
        ctx: &CommandContext,
        input: CompleteSale,
        attempts: Vec<PaymentAttempt>,
    ) -> Result<CompletedSale, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        if !attempts.is_empty() || input.tenders.iter().any(|t| !t.kind.is_cash()) {
            authorize_external_tender(ctx, self.setup.as_ref()).await?;
        }
        let mut confirmed = Vec::with_capacity(attempts.len());
        for (i, a) in attempts.iter().enumerate() {
            if a.cart_id() != input.cart_id {
                return Err(AppError::Validation(
                    "that card payment was taken for another cart".into(),
                    ErrorCode::ValidationFailed,
                ));
            }
            if attempts[..i].iter().any(|b| b.id() == a.id()) {
                return Err(AppError::Validation(
                    "the same card payment is listed twice".into(),
                    ErrorCode::ValidationFailed,
                ));
            }
            confirmed.push(a.sale_tender()?);
        }
        // Hold the cart lock: no scan or edit can slip in between pricing and commit.
        let _guard = self.carts.exclusive().await;
        if let Some(sale) = self.completed_before(input.cart_id).await? {
            return Ok(sale);
        }
        let view = self.priced_cart(ctx, input.cart_id, input.revision).await?;
        if attempts
            .iter()
            .any(|a| a.currency() != view.settings.currency.code)
        {
            return Err(AppError::Validation(
                "that card payment is in another currency".into(),
                ErrorCode::ValidationFailed,
            ));
        }
        takes_recorded(&view.cart, &input.tenders)?;
        let policy = view.settings.policy();
        let settlement = settle_with_confirmed(view.priced.total, confirmed, &input.tenders, &policy)?;
        let (b, staged) = self
            .stage_sale(
                ctx,
                view,
                settlement,
                WriteSet::builder(ctx.write_context()),
                None,
                &attempts,
            )
            .await?;
        let applied = self.store.apply(b.build()?).await?;
        staged.completed(&applied, 0)
    }

    /// The sale this cart became, if it did: the answer was lost on the way (the app stopped, the
    /// panel was gone) and the cashier pressed again.
    async fn completed_before(&self, cart: CartId) -> Result<Option<CompletedSale>, AppError> {
        let Some((payload, receipt_number, outbox_sequence)) = self.carts.carts.sale_of_cart(cart).await?
        else {
            return Ok(None);
        };
        let sale: SaleSnapshot = serde_json::from_value(payload)
            .map_err(|e| AppError::Internal(format!("a recorded sale is not readable: {e}")))?;
        Ok(Some(CompletedSale {
            sale,
            receipt_number,
            outbox_sequence,
            negative_stock: Vec::new(),
            auto_print: false,
            repeated: true,
        }))
    }

    /// Keeps the payments taken so far with the cart (POS-006): a card recorded from another
    /// terminal, a part in cash. They survive going back to the cart, a lock and a power cut. A
    /// change to what was charged elsewhere is audited, as removing it is where money goes missing.
    pub async fn record_payments(
        &self,
        ctx: &CommandContext,
        cart_id: CartId,
        revision: u64,
        payments: Vec<RecordedPayment>,
    ) -> Result<crate::cart::CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.carts.exclusive().await;
        let Loaded { mut cart, base, .. } = self.carts.load(ctx).await?;
        if base.is_none() || cart.id != cart_id {
            return Err(AppError::Validation(
                "the cart changed since it was shown; check it and pay again".into(),
                ErrorCode::CartRevisionMismatch,
            ));
        }
        let charged = |list: &[RecordedPayment]| -> Vec<serde_json::Value> {
            list.iter()
                .filter(|p| !p.kind.is_cash())
                .map(|p| {
                    serde_json::json!({
                        "tender": p.kind.as_str(),
                        "amountMinor": p.amount.minor().to_string(),
                        "hasReference": p.reference.is_some(),
                    })
                })
                .collect()
        };
        let before = charged(&cart.payments);
        cart.set_payments(revision, payments)
            .map_err(crate::cart::cart_err)?;
        let after = charged(&cart.payments);
        let audited = (before != after).then(|| {
            crate::cart::Audited::new(
                audit::CART_PAYMENTS_RECORDED,
                serde_json::json!({ "from": before, "to": after }),
                None,
            )
        });
        if audited.is_some() {
            authorize_external_tender(ctx, self.setup.as_ref()).await?;
        }
        self.carts.save(ctx, cart, base, audited, None).await
    }

    /// The bill for the guests before they pay (POS-025): what the receipt will say, if nothing
    /// changes and it is paid without cash rounding. The till remembers what it said, so that a bill
    /// from before a change can be told from the last one.
    pub async fn bill(
        &self,
        ctx: &CommandContext,
        cart_id: CartId,
        revision: u64,
    ) -> Result<(pos_receipts::ReceiptDocument, crate::cart::CartView), AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let view = {
            let _guard = self.carts.exclusive().await;
            self.priced_cart(ctx, cart_id, revision).await?
        };
        let total = view.priced.total;
        let whole = TenderInput {
            kind: pos_domain::settlement::TenderKind::CardExternal,
            amount: total,
            external_reference: None,
        };
        let settlement = settle_with_confirmed(
            total,
            Vec::new(),
            if total.is_zero() {
                &[]
            } else {
                std::slice::from_ref(&whole)
            },
            &view.settings.policy(),
        )?;
        let header = self.header(ctx, &view).await?;
        let sale = SaleSnapshot::build(&view.cart, &view.priced, settlement, header, ctx.ids.as_ref())?;
        let info = self
            .receipts
            .receipt_info(ctx.register.register_id, ctx.actor()?.user_id)
            .await?;
        let document = pos_receipts::bill(&sale, &receipt_context(&info));
        Ok((document, self.carts.bill_given(ctx, total).await?))
    }

    async fn header(
        &self,
        ctx: &CommandContext,
        view: &crate::cart::CartView,
    ) -> Result<SaleHeader, AppError> {
        let mode = match self.setup.device_identity().await?.map(|d| d.mode) {
            Some(RegisterMode::Live) => SaleMode::Live,
            _ => SaleMode::Sandbox,
        };
        Ok(SaleHeader {
            mode,
            currency: view.settings.currency,
            prices_include_tax: view.settings.tax_mode == pos_domain::pricing::TaxMode::Inclusive,
            cashier: ctx.actor()?.user_id,
            occurred_at: ctx.now(),
            business_date: self.carts.today(ctx, &view.settings.timezone)?,
            timezone: view.settings.timezone.clone(),
        })
    }

    /// May this person complete a sale with these tenders?
    pub(crate) async fn authorize_tenders(
        &self,
        ctx: &CommandContext,
        tenders: &[TenderInput],
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        if tenders.iter().any(|t| !t.kind.is_cash()) {
            authorize_external_tender(ctx, self.setup.as_ref()).await?;
        }
        Ok(())
    }

    /// The cart the cashier saw (`cart_id` at `revision`), priced. Call with the cart lock held.
    pub(crate) async fn priced_cart(
        &self,
        ctx: &CommandContext,
        cart_id: CartId,
        revision: u64,
    ) -> Result<crate::cart::CartView, AppError> {
        let Loaded { cart, base, .. } = self.carts.load(ctx).await?;
        if base.is_none() || cart.id != cart_id || cart.revision != revision {
            return Err(AppError::Validation(
                "the cart changed since it was shown; check it and pay again".into(),
                ErrorCode::CartRevisionMismatch,
            ));
        }
        if cart.lines.is_empty() {
            return Err(AppError::Validation(
                "the cart is empty".into(),
                ErrorCode::CartEmpty,
            ));
        }
        self.carts.view(ctx, cart, Vec::new()).await
    }

    /// Adds the sale's writes to `b`: the receipt number, sale, receipt, stock movements,
    /// closing the cart, the audit rows and `sale.completed`. `exchange` links the audit row
    /// to the return it was exchanged for.
    pub(crate) async fn stage_sale(
        &self,
        ctx: &CommandContext,
        view: crate::cart::CartView,
        settlement: pos_domain::settlement::Settlement,
        b: crate::write::WriteSetBuilder,
        exchange: Option<pos_domain::ReturnId>,
        // Card payments approved on a terminal, applied first (their tenders lead the sale's).
        attempts: &[PaymentAttempt],
    ) -> Result<(crate::write::WriteSetBuilder, StagedSale), AppError> {
        let actor = ctx.actor()?.clone();
        // The number on the receipt, and what a cafe's kitchen hears once the money is in.
        let (cart, told) = self.carts.order_at_payment(ctx, &view.cart).await?;
        let b = told.write(b);
        let header = self.header(ctx, &view).await?;
        let mode = header.mode;
        let ids = ctx.ids.as_ref();
        let sale = SaleSnapshot::build(&cart, &view.priced, settlement, header, ids)?;

        let location = ctx.register.location_id;
        let movements = sale.movements(location, ids);
        let variants: Vec<_> = movements.iter().map(|m| m.variant_id).collect();
        let on_hand = self.stock.on_hand(location, &variants).await?;
        let negative = check_negative(self.stock.negative_stock_policy().await?, &on_hand, &movements)?;

        // The receipt is part of the sale's transaction (02 §4 step 8); its number is filled
        // in by the store from the same slot as the sale's.
        let info = self
            .receipts
            .receipt_info(ctx.register.register_id, actor.user_id)
            .await?;
        let document = pos_receipts::sale_receipt(
            &sale,
            &receipt_context(&info),
            pos_receipts::document::PENDING_NUMBER,
            pos_receipts::CopyKind::Original,
        );
        let document = serde_json::to_value(&document).map_err(|e| AppError::Internal(e.to_string()))?;

        let aggregate = sale_aggregate(sale.id);
        let payload = SaleCompletedV1 {
            sale: &sale,
            location_id: location,
            register_id: ctx.register.register_id,
            stock_movements: &movements,
        };
        // DER-001: a live sale needs an open drawer session (checked again in the transaction).
        let require_session = mode == SaleMode::Live && self.setup.cash_session_required().await?;
        let event = OutboxDraft::new(ids, "sale.completed", 1, aggregate.clone(), None, &payload)?
            .with_receipt_number(RECEIPT);
        let mut metadata = serde_json::json!({
            "totalMinor": sale.total.minor().to_string(),
            "lines": sale.lines.len(),
            "tenders": sale.tenders.iter().map(|t| t.tender.kind.as_str()).collect::<Vec<_>>(),
        });
        if let Some(ret) = exchange {
            metadata["exchangeReturn"] = serde_json::json!(ret);
        }
        let mut completed =
            AuditEntry::new(ids, audit::SALE_COMPLETED, "sale", sale.id).with_metadata(metadata);
        if let Some(a) = sale.approver {
            completed = completed.with_approver(a);
        }
        let mut b = b
            .allocate_number(Counter::Receipt, RECEIPT)
            .insert_sale(sale.clone(), RECEIPT, require_session)
            .insert_receipt(
                pos_domain::ReceiptId::generate(ids),
                ("sale", sale.id.to_string()),
                pos_receipts::CONTENT_VERSION,
                document,
                Some(RECEIPT),
            )
            .append_movements(movements.clone(), aggregate)
            .close_cart(cart.id, sale.id, cart.revision)
            .outbox(event)
            .audit(completed);
        for flag in &negative {
            b = b.audit(
                AuditEntry::new(ids, audit::INVENTORY_NEGATIVE_FLAGGED, "product_variant", flag.variant_id)
                    .with_metadata(serde_json::json!({ "saleId": sale.id, "resultingMilli": flag.resulting.milli().to_string() })),
            );
        }
        // Card payments taken on the terminal: linked to their tenders, checked again inside
        // the transaction. Their tenders come first (settle_with_confirmed).
        for (a, t) in attempts.iter().zip(&sale.tenders) {
            let approved_by = a
                .approval()
                .map(|x| x.source())
                .ok_or_else(|| AppError::Internal("an attempt with a tender has no approval".into()))?;
            b = b.use_payment_attempt(a, t.id, approved_by).audit(
                AuditEntry::new(ids, audit::TENDER_STATUS_CHANGED, "sale", sale.id).with_metadata(
                    serde_json::json!({
                        "tenderId": t.id,
                        "paymentAttemptId": a.id(),
                        "provider": a.provider(),
                        "to": t.tender.status.as_str(),
                        "confirmationSource": t.tender.confirmation.as_str(),
                        "amountMinor": t.tender.amount.minor().to_string(),
                    }),
                ),
            );
        }
        // No card payment of this cart may be left charging or unused (E10-T02).
        b = b.check_cart_payments(cart.id);
        // PAY-003: an external payment is recorded by staff, never confirmed by the till.
        for t in sale
            .tenders
            .iter()
            .skip(attempts.len())
            .filter(|t| !t.tender.kind.is_cash())
        {
            b = b.audit(
                AuditEntry::new(ids, audit::TENDER_RECORDED_EXTERNAL, "sale", sale.id).with_metadata(
                    serde_json::json!({
                        "tender": t.tender.kind.as_str(),
                        "amountMinor": t.tender.amount.minor().to_string(),
                        "hasReference": t.tender.external_reference.is_some(),
                    }),
                ),
            );
        }
        Ok((
            b,
            StagedSale {
                sale,
                negative,
                auto_print: info.auto_print,
            },
        ))
    }
}

/// Every payment recorded for the cart is among the tenders the sale is completed with: money that
/// was taken is never dropped without someone removing it.
pub(crate) fn takes_recorded(cart: &pos_domain::cart::Cart, tenders: &[TenderInput]) -> Result<(), AppError> {
    let mut left: Vec<&TenderInput> = tenders.iter().collect();
    for p in &cart.payments {
        let same = left.iter().position(|t| {
            t.kind == p.kind
                && t.amount == p.amount
                && t.external_reference.as_deref().map(str::trim) == p.reference.as_deref()
        });
        match same {
            Some(i) => {
                left.remove(i);
            }
            None => {
                return Err(AppError::Validation(
                    "a payment recorded for this sale is not part of it; check the payments and complete it again"
                        .into(),
                    ErrorCode::CartRevisionMismatch,
                ));
            }
        }
    }
    Ok(())
}

/// A sale's writes staged in a write set; [`StagedSale::completed`] reads its number after
/// the apply.
pub(crate) struct StagedSale {
    pub(crate) sale: SaleSnapshot,
    negative: Vec<NegativeStockFlag>,
    auto_print: bool,
}

impl StagedSale {
    /// `event_index`: the position of `sale.completed` among the write set's outbox events.
    pub(crate) fn completed(
        self,
        applied: &crate::write::AppliedWriteSet,
        event_index: usize,
    ) -> Result<CompletedSale, AppError> {
        let receipt_number = applied
            .receipt_numbers
            .get(&RECEIPT)
            .cloned()
            .ok_or_else(|| AppError::Internal("the store did not report the receipt number".into()))?;
        let outbox_sequence = applied
            .outbox
            .get(event_index)
            .map(|(_, seq)| *seq)
            .unwrap_or_default();
        Ok(CompletedSale {
            sale: self.sale,
            receipt_number,
            outbox_sequence,
            negative_stock: self.negative,
            auto_print: self.auto_print,
            repeated: false,
        })
    }
}

/// The receipt's view of the shop, till and cashier.
pub(crate) fn receipt_context(info: &crate::queries::ReceiptInfo) -> pos_receipts::ReceiptContext {
    pos_receipts::ReceiptContext {
        business_name: info.business_name.clone(),
        address_lines: info.address_lines.clone(),
        phone: info.phone.clone(),
        tax_registration_no: info.tax_registration_no.clone(),
        header_lines: info.header_lines.clone(),
        footer_lines: info.footer_lines.clone(),
        register_name: info.register_name.clone(),
        register_code: info.register_code.clone(),
        cashier_name: info.cashier_name.clone(),
        names: info.names,
    }
}
