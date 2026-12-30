//! Returns and refunds (E12-T01/T02, RET-003..007, INV-009, AT-10).
//!
//! One command, one transaction: the return and its lines, the refunds (separate records,
//! RET-005), stock movements by disposition, the refund receipt, the audit row and the
//! `return.completed` event. RET-004 (no more returned than sold) is checked by the domain
//! for the preview and again by the store inside the transaction, so two returns of the
//! last unit cannot both succeed. The original sale is never modified (RET-002).

use crate::audit::{self, AuditEntry};
use crate::checkout::receipt_context;
use crate::context::{AppError, CommandContext};
use crate::queries::{CartQueries, ReceiptQueries, ReturnQueries, SetupQueries};
use crate::records::RegisterMode;
use crate::write::{Counter, NumberSlot, return_aggregate};
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::returns::{
    RefundSnapshot, ReturnLineRequest, ReturnLineSnapshot, ReturnPlan, ReturnReason, ReturnSnapshot,
    ReturnableSale, plan_return, refund_rounding, settle_refunds,
};
use pos_domain::sale::SaleMode;
use pos_domain::settlement::TenderInput;
use pos_domain::{ErrorCode, Permission, RefundId, ReturnId, ReturnLineId, SaleId, role_has};
use serde::Serialize;
use std::sync::Arc;

pub(crate) const RETURN_NUMBER: NumberSlot = NumberSlot("return");

pub struct ReturnService {
    pub store: Arc<dyn LocalStore>,
    pub returns: Arc<dyn ReturnQueries>,
    pub setup: Arc<dyn SetupQueries>,
    pub receipts: Arc<dyn ReceiptQueries>,
    /// For the business time zone.
    pub pricing: Arc<dyn CartQueries>,
}

#[derive(Clone, Debug)]
pub struct CreateReturn {
    pub sale_id: SaleId,
    pub lines: Vec<ReturnLineRequest>,
    pub reason: ReturnReason,
    pub note: Option<String>,
    pub refunds: Vec<TenderInput>,
    /// The cash is there although the drawer should not hold that much: a manager says so.
    pub beyond_drawer: bool,
}

/// A return that passed its checks and was planned, not yet written.
pub(crate) struct PlannedReturn {
    /// The return's id, known before it is written (an exchange's sale names it).
    pub(crate) id: ReturnId,
    approver: Option<pos_domain::UserId>,
    sale: ReturnableSale,
    mode: SaleMode,
    pub(crate) plan: ReturnPlan,
}

#[derive(Clone, Debug)]
pub struct CompletedReturn {
    pub ret: ReturnSnapshot,
    pub return_number: String,
}

/// The `return.completed` v1 payload. `receiptNumber`/`receiptSeq` (filled in the
/// transaction) carry the return's own number.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReturnCompletedV1<'a> {
    #[serde(flatten)]
    ret: &'a ReturnSnapshot,
    location_id: pos_domain::LocationId,
    register_id: pos_domain::RegisterId,
    stock_movements: &'a [pos_domain::inventory::StockMovement],
}

/// The cash among these.
pub(crate) fn cash_of(tenders: &[TenderInput]) -> Result<pos_domain::Money, AppError> {
    pos_domain::Money::checked_sum(tenders.iter().filter(|t| t.kind.is_cash()).map(|t| t.amount))
        .map_err(|e| AppError::Internal(e.to_string()))
}

pub(crate) fn not_in_drawer() -> AppError {
    AppError::Validation(
        "the drawer should not hold this much cash".into(),
        ErrorCode::CashNotInDrawer,
    )
}

fn not_found() -> AppError {
    AppError::Validation(
        "no sale with that receipt number on this device".into(),
        ErrorCode::ValidationFailed,
    )
}

impl ReturnService {
    async fn mode(&self) -> Result<SaleMode, AppError> {
        Ok(match self.setup.device_identity().await?.map(|d| d.mode) {
            Some(RegisterMode::Live) => SaleMode::Live,
            _ => SaleMode::Sandbox,
        })
    }

    /// Finds a sale to return by its receipt number (typed, or scanned from the receipt).
    pub async fn find(&self, ctx: &CommandContext, receipt_number: &str) -> Result<ReturnableSale, AppError> {
        ctx.authorize(Permission::SalesView)?;
        let id = self
            .returns
            .sale_by_receipt(receipt_number)
            .await?
            .ok_or_else(not_found)?;
        self.returns.returnable_sale(id).await?.ok_or_else(not_found)
    }

    /// What a return would refund (no writes).
    pub async fn preview(
        &self,
        ctx: &CommandContext,
        sale: SaleId,
        lines: &[ReturnLineRequest],
    ) -> Result<ReturnPlan, AppError> {
        ctx.authorize(Permission::SalesView)?;
        let sale = self.returns.returnable_sale(sale).await?.ok_or_else(not_found)?;
        Ok(plan_return(&sale, self.mode().await?, lines)?)
    }

    /// Checks who may make the return (with the approval rule) and plans it. No writes.
    pub(crate) async fn plan(
        &self,
        ctx: &CommandContext,
        input: &CreateReturn,
    ) -> Result<PlannedReturn, AppError> {
        let actor = ctx.actor()?.clone();
        // A cashier needs a manager's approval unless the shop has turned that off.
        let approver = if role_has(actor.role, Permission::ReturnCreate)
            || !self.returns.cashier_returns_need_approval().await?
        {
            ctx.authorize(Permission::SalesView)?;
            None
        } else {
            ctx.authorize_with_approval(Permission::ReturnCreate, input.sale_id, None)?
        };
        if input.refunds.iter().any(|r| !r.kind.is_cash()) {
            ctx.authorize(Permission::ExternalTenderRecord)?;
        }
        let sale = self
            .returns
            .returnable_sale(input.sale_id)
            .await?
            .ok_or_else(not_found)?;
        let mode = self.mode().await?;
        let plan = plan_return(&sale, mode, &input.lines)?;
        Ok(PlannedReturn {
            id: ReturnId::generate(ctx.ids.as_ref()),
            approver,
            sale,
            mode,
            plan,
        })
    }

    /// Adds the return's writes to `set`: the return with its lines and `refunds` (already
    /// settled to the return's total and what that was rounded by), stock movements, the refund receipt, the audit rows and
    /// `return.completed`. `exchange` links the audit row to the sale it was exchanged for.
    pub(crate) async fn stage(
        &self,
        ctx: &CommandContext,
        planned: PlannedReturn,
        input: CreateReturn,
        (refunds, rounding): (Vec<pos_domain::settlement::SettledTender>, pos_domain::Money),
        set: crate::write::WriteSetBuilder,
        exchange: Option<SaleId>,
    ) -> Result<(crate::write::WriteSetBuilder, ReturnSnapshot), AppError> {
        let actor = ctx.actor()?.clone();
        let PlannedReturn {
            id,
            approver,
            sale,
            mode,
            plan,
        } = planned;
        // Cash paid out in live mode comes from the open drawer session.
        let require_session = mode == SaleMode::Live
            && refunds.iter().any(|r| r.kind.is_cash())
            && self.setup.cash_session_required().await?;
        let ids = ctx.ids.as_ref();
        let timezone = self.pricing.timezone().await?;
        let business_date = pos_domain::time::business_date(
            ctx.now(),
            pos_domain::time::parse_time_zone(&timezone).map_err(|e| AppError::Internal(e.to_string()))?,
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        let ret = ReturnSnapshot {
            id,
            original_sale: sale.sale_id,
            original_receipt_number: sale.receipt_number.clone(),
            reason: input.reason,
            note: input.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()),
            currency: sale.currency,
            subtotal: plan.subtotal,
            tax: plan.tax,
            total: plan.total,
            lines: plan
                .lines
                .into_iter()
                .map(|line| ReturnLineSnapshot {
                    id: ReturnLineId::generate(ids),
                    line,
                })
                .collect(),
            refunds: refunds
                .into_iter()
                .enumerate()
                .map(|(i, tender)| RefundSnapshot {
                    id: RefundId::generate(ids),
                    seq: u32::try_from(i + 1).unwrap_or(u32::MAX),
                    tender,
                })
                .collect(),
            actor: actor.user_id,
            approver,
            occurred_at: ctx.now(),
            business_date,
            timezone,
            rounding,
        };
        let movements = ret.movements(ctx.register.location_id, ids);
        let info = self
            .receipts
            .receipt_info(ctx.register.register_id, actor.user_id)
            .await?;
        let receipt = pos_receipts::return_receipt(
            &ret,
            &receipt_context(&info),
            pos_receipts::document::PENDING_NUMBER,
            sale.mode == SaleMode::Sandbox,
        );
        let receipt = serde_json::to_value(&receipt).map_err(|e| AppError::Internal(e.to_string()))?;
        let aggregate = return_aggregate(ret.id);
        let payload = ReturnCompletedV1 {
            ret: &ret,
            location_id: ctx.register.location_id,
            register_id: ctx.register.register_id,
            stock_movements: &movements,
        };
        let event = OutboxDraft::new(ids, "return.completed", 1, aggregate.clone(), None, &payload)?
            .with_receipt_number(RETURN_NUMBER);
        let mut metadata = serde_json::json!({
            "originalSale": ret.original_sale,
            "totalMinor": ret.total.minor().to_string(),
            "reason": ret.reason.as_str(),
            "beyondDrawer": input.beyond_drawer,
        });
        if let Some(sale) = exchange {
            metadata["exchangeSale"] = serde_json::json!(sale);
        }
        let mut entry =
            AuditEntry::new(ids, audit::RETURN_COMPLETED, "return", ret.id).with_metadata(metadata);
        if let Some(a) = approver {
            entry = entry.with_approver(a);
        }
        let refunds: Vec<AuditEntry> = ret
            .refunds
            .iter()
            .map(|r| {
                AuditEntry::new(ids, audit::REFUND_RECORDED, "return", ret.id).with_metadata(
                    serde_json::json!({
                        "tender": r.tender.kind.as_str(),
                        "amountMinor": r.tender.amount.minor().to_string(),
                    }),
                )
            })
            .collect();
        let mut set = set
            .allocate_number(Counter::Return, RETURN_NUMBER)
            .insert_return(ret.clone(), RETURN_NUMBER, require_session)
            .append_movements(movements, aggregate)
            .insert_receipt(
                pos_domain::ReceiptId::generate(ids),
                ("return", ret.id.to_string()),
                pos_receipts::CONTENT_VERSION,
                receipt,
                Some(RETURN_NUMBER),
            )
            .outbox(event)
            .audit(entry);
        for r in refunds {
            set = set.audit(r);
        }
        Ok((set, ret))
    }

    /// Whether `cash` that leaves the drawer is more than it should hold. Nobody is told how much
    /// is missing: counts are blind.
    pub(crate) async fn drawer_lacks(
        &self,
        ctx: &CommandContext,
        cash: pos_domain::Money,
    ) -> Result<bool, AppError> {
        if cash.minor() <= 0 {
            return Ok(false);
        }
        let holds = self.returns.cash_in_drawer(ctx.register.register_id).await?;
        Ok(holds.is_some_and(|holds| cash > holds))
    }

    /// A manager may go on all the same: they see that the cash is there. Whoever approved the
    /// return is one, standing at the till.
    pub(crate) fn beyond_drawer(ctx: &CommandContext, planned: &PlannedReturn) -> Result<(), AppError> {
        if planned.approver.is_none() {
            ctx.authorize_with_approval(Permission::RefundBeyondDrawer, planned.sale.sale_id, None)?;
        }
        Ok(())
    }

    pub async fn create(
        &self,
        ctx: &CommandContext,
        input: CreateReturn,
    ) -> Result<CompletedReturn, AppError> {
        // Before a manager is asked for anything, so that one approval covers both.
        ctx.authorize(Permission::SalesView)?;
        let lacks = self.drawer_lacks(ctx, cash_of(&input.refunds)?).await?;
        if lacks && !input.beyond_drawer {
            return Err(not_in_drawer());
        }
        let planned = self.plan(ctx, &input).await?;
        if lacks {
            Self::beyond_drawer(ctx, &planned)?;
        }
        let policy = self.pricing.pricing_settings().await?.policy();
        let rounding = refund_rounding(planned.plan.total, &input.refunds, &policy)?;
        let due = planned
            .plan
            .total
            .checked_add(rounding)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let refunds = (settle_refunds(due, &input.refunds)?, rounding);
        let (set, ret) = self
            .stage(
                ctx,
                planned,
                input,
                refunds,
                WriteSet::builder(ctx.write_context()),
                None,
            )
            .await?;
        let applied = self.store.apply(set.build()?).await?;
        let return_number = applied
            .receipt_numbers
            .get(&RETURN_NUMBER)
            .cloned()
            .ok_or_else(|| AppError::Internal("the store did not report the return number".into()))?;
        Ok(CompletedReturn { ret, return_number })
    }
}
