//! Exchanges: a return and a new sale in one transaction (E12-T02 follow-up).
//!
//! The customer brings items back and takes others. Both records stay what they are: a
//! return against the original sale's lines (RET-003, RET-004) and a new sale of the cart.
//! Neither is rewritten later (RET-002).
//!
//! The returned value pays for the new items. It is recorded with the tenders the till already
//! has: the return refunds it as cash and the sale takes the same amount as cash, so the
//! drawer is unchanged by it. Only the difference moves:
//!
//! - the new items cost more: the customer pays the rest (`tenders`, any kind);
//! - they cost less: the rest comes back as cash change, or as the `refunds` given (any kind).
//!
//! The payment mix and Z summary therefore show the exchanged value as a cash refund and a
//! cash payment of the same amount.
//!
//! One write set holds both: the return, its refund receipt, its stock movements and
//! `return.completed`; the sale, its receipt, its movements, the closed cart and
//! `sale.completed`. Either both are recorded or neither is, and nothing is written until
//! the cashier confirms.

use crate::WriteSet;
use crate::checkout::{CheckoutService, CompletedSale};
use crate::context::{AppError, CommandContext};
use crate::returns::{CompletedReturn, CreateReturn, ReturnService, cash_of, not_in_drawer};
use pos_domain::returns::{refund_rounding, settle_refunds};
use pos_domain::settlement::{TenderInput, TenderKind, settle_with_credit};
use pos_domain::{CartId, ErrorCode, Money};

/// `exchange_complete`'s input.
#[derive(Clone, Debug)]
pub struct CreateExchange {
    /// What comes back. `ret.refunds`: the part of the returned value paid back rather than
    /// spent on the new items (empty: all of it is spent, and any rest is cash change).
    pub ret: CreateReturn,
    /// The cart with the new items, at the revision the cashier saw.
    pub cart_id: CartId,
    pub revision: u64,
    /// What the customer pays on top of the returned value (empty when it covers the cart).
    pub tenders: Vec<TenderInput>,
}

#[derive(Clone, Debug)]
pub struct CompletedExchange {
    pub ret: CompletedReturn,
    pub sale: CompletedSale,
}

fn invalid(msg: &str) -> AppError {
    AppError::Validation(msg.into(), ErrorCode::ValidationFailed)
}

/// Records the return and the new sale together. See the module documentation.
pub async fn complete(
    returns: &ReturnService,
    checkout: &CheckoutService,
    ctx: &CommandContext,
    input: CreateExchange,
) -> Result<CompletedExchange, AppError> {
    checkout.authorize_tenders(ctx, &input.tenders).await?;
    let planned = returns.plan(ctx, &input.ret).await?;
    let returned = planned.plan.total;
    let paid_back = input
        .ret
        .refunds
        .iter()
        .try_fold(Money::ZERO, |a, r| a.checked_add(r.amount))
        .map_err(|_| invalid("the refund amounts are too large"))?;
    // Hold the cart lock: no scan or edit can slip in between pricing and commit.
    let _guard = checkout.carts.exclusive().await;
    let view = checkout.priced_cart(ctx, input.cart_id, input.revision).await?;
    crate::checkout::takes_recorded(&view.cart, &input.tenders)?;
    let policy = view.settings.policy();
    let too_large = |_| invalid("the refund amounts are too large");

    // Cash that goes back is rounded like any cash the shop pays or takes. The value that stays in
    // the shop is not: it never changes hands.
    let due_back = returned.checked_sub(view.priced.total).map_err(too_large)?;
    let rounding = if due_back.minor() > 0 {
        refund_rounding(due_back, &input.ret.refunds, &policy)?
    } else {
        Money::ZERO
    };
    // The returned value spent on the new items.
    let credit = returned
        .checked_add(rounding)
        .and_then(|r| r.checked_sub(paid_back))
        .map_err(too_large)?;
    if credit.minor() <= 0 {
        return Err(invalid(
            "nothing of the returned value is left for the new items; make a return instead",
        ));
    }
    let credit_tender = TenderInput {
        kind: TenderKind::Cash,
        amount: credit,
        external_reference: None,
    };
    if !input.tenders.is_empty() && credit >= view.priced.total {
        return Err(invalid(
            "the returned value already covers the new items; there is nothing more to pay",
        ));
    }
    // The credit goes first, so a customer's cash on top gives the change.
    let mut tenders = vec![credit_tender.clone()];
    tenders.extend(input.tenders.iter().cloned());
    let settlement = settle_with_credit(view.priced.total, credit, &tenders, &policy)?;

    let mut refund_inputs = vec![credit_tender];
    refund_inputs.extend(input.ret.refunds.iter().cloned());
    let due = returned.checked_add(rounding).map_err(too_large)?;
    let refunds = (settle_refunds(due, &refund_inputs)?, rounding);

    // What leaves the drawer: the returned value that is spent never moves.
    let leaves = cash_of(&input.ret.refunds)?
        .checked_add(settlement.change)
        .map_err(too_large)?
        .checked_sub(cash_of(&input.tenders)?)
        .map_err(too_large)?;
    if returns.drawer_lacks(ctx, leaves).await? {
        if !input.ret.beyond_drawer {
            return Err(not_in_drawer());
        }
        ReturnService::beyond_drawer(ctx, &planned)?;
    }

    // Each record names the other in its audit row.
    let return_id = planned.id;
    let set = WriteSet::builder(ctx.write_context());
    let (set, staged) = checkout
        .stage_sale(ctx, view, settlement, set, Some(return_id), &[])
        .await?;
    let sale_id = staged.sale.id;
    let (set, ret) = returns
        .stage(ctx, planned, input.ret, refunds, set, Some(sale_id))
        .await?;
    let applied = checkout.store.apply(set.build()?).await?;
    let return_number = applied
        .receipt_numbers
        .get(&crate::returns::RETURN_NUMBER)
        .cloned()
        .ok_or_else(|| AppError::Internal("the store did not report the return number".into()))?;
    // The sale's event comes first in the write set, the return's second.
    let sale = staged.completed(&applied, 0)?;
    Ok(CompletedExchange {
        ret: CompletedReturn { ret, return_number },
        sale,
    })
}
