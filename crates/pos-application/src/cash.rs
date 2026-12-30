//! Cash sessions (E15-T02, DER-001): open the drawer with a float, close it with a count.
//!
//! - One open session per register (a unique index); sales and returns join it inside
//!   their own transaction.
//! - In live mode, with `cash.require_session_for_sale` (default true), a sale, or a return
//!   paying out cash, needs an open session: `CASH_SESSION_REQUIRED`.
//! - Closing is final. The store recomputes the totals inside the closing transaction and
//!   refuses if they moved, so the recorded expected cash is exactly what the sales say.
//! - Blind count: a cashier closes with the counted amount only; expected cash, variance,
//!   the totals and the Z summary need `CashSessionViewVariance`. With `cash.blind_count`
//!   (default true) nobody sees them before the drawer is closed.
//! - Cash that moves without a sale (to the safe, in, out) is recorded with who and why, and
//!   counts in the expected cash. A cashier may take cash to the safe alone; the rest needs a
//!   manager.

use crate::audit::{self, AuditEntry};
use crate::checkout::receipt_context;
use crate::context::{AppError, CommandContext};
use crate::queries::{CartQueries, CashQueries, ReceiptQueries, SetupQueries};
use crate::receipts::{ReceiptService, RenderedReceipt};
use crate::records::{CashSessionRecord, RegisterMode};
use crate::write::{NumberSlot, WriteError, cash_session_aggregate};
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::cash::{
    CashMovement, CheckedTotal, ClosedSession, MovementKind, OpenedSession, SessionTotals, cash_amount,
    variance,
};
use pos_domain::settlement::TenderKind;
use pos_domain::{CashMovementId, CashSessionId, ErrorCode, Money, Permission, ReceiptId, role_has};
use std::sync::Arc;

const SESSION_NUMBER: NumberSlot = NumberSlot("cash_session");

pub struct CashService {
    pub store: Arc<dyn LocalStore>,
    pub cash: Arc<dyn CashQueries>,
    pub receipts: Arc<dyn ReceiptQueries>,
    pub setup: Arc<dyn SetupQueries>,
    /// For the business time zone.
    pub pricing: Arc<dyn CartQueries>,
}

/// The drawer as the till sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CashState {
    pub session: Option<CashSessionRecord>,
    /// Whether sales need an open session right now (live mode and the setting).
    pub required: bool,
    /// Nobody sees the expected cash until the drawer is closed.
    pub blind: bool,
    /// Running totals and expected cash: only for roles that may see the variance, and never
    /// where counts are blind.
    pub totals: Option<SessionTotals>,
    pub expected: Option<Money>,
    /// The other ways to pay used so far, to check when the drawer is closed. Which, not how much.
    pub to_check: Vec<TenderKind>,
    /// Cash moved without a sale so far, oldest first, with who did it.
    pub movements: Vec<(CashMovement, String)>,
}

/// What closing returns. A blind count (cashier) sees only what was counted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedCash {
    pub session: CashSessionRecord,
    pub counted: Money,
    pub expected: Option<Money>,
    pub variance: Option<Money>,
    pub totals: Option<SessionTotals>,
    /// The other ways to pay that were checked; empty for a blind count.
    pub checked: Vec<CheckedTotal>,
}

pub(crate) fn movement_action(kind: MovementKind) -> audit::AuditAction {
    match kind {
        MovementKind::Drop => audit::CASH_DROPPED,
        MovementKind::PaidIn => audit::CASH_PAID_IN,
        MovementKind::PaidOut => audit::CASH_PAID_OUT,
    }
}

fn no_session() -> AppError {
    AppError::Validation(
        "no cash session is open on this till".into(),
        ErrorCode::CashSessionRequired,
    )
}

fn sees_variance(ctx: &CommandContext) -> Result<bool, AppError> {
    Ok(role_has(ctx.actor()?.role, Permission::CashSessionViewVariance))
}

impl CashService {
    async fn required(&self) -> Result<bool, AppError> {
        let live = matches!(
            self.setup.device_identity().await?.map(|d| d.mode),
            Some(RegisterMode::Live)
        );
        Ok(live && self.setup.cash_session_required().await?)
    }

    pub async fn current(&self, ctx: &CommandContext) -> Result<CashState, AppError> {
        ctx.authorize(Permission::CashSessionOpen)?;
        let session = self.cash.open_cash_session(ctx.register.register_id).await?;
        let blind = self.setup.blind_count().await?;
        let movements = match &session {
            Some(s) => self.cash.cash_movements(s.id).await?,
            None => Vec::new(),
        };
        let totals = match &session {
            Some(s) => Some(self.cash.cash_session_totals(s.id).await?),
            None => None,
        };
        let mut to_check: Vec<TenderKind> = totals
            .iter()
            .flat_map(|t| t.tenders.iter().chain(&t.refunds))
            .map(|t| t.kind)
            .filter(|k| !k.is_cash())
            .collect();
        to_check.sort_by_key(|k| k.as_str());
        to_check.dedup();
        let (totals, expected) = match (&session, totals) {
            (Some(s), Some(totals)) if !blind && sees_variance(ctx)? => {
                let expected = totals
                    .expected_cash(s.opening_float)
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                (Some(totals), Some(expected))
            }
            _ => (None, None),
        };
        Ok(CashState {
            session,
            required: self.required().await?,
            blind,
            totals,
            expected,
            to_check,
            movements,
        })
    }

    /// Records cash that moves without a sale: to the safe, in or out.
    pub async fn move_cash(
        &self,
        ctx: &CommandContext,
        kind: MovementKind,
        amount: Money,
        reason: Option<&str>,
    ) -> Result<CashMovement, AppError> {
        let approved_by = if kind == MovementKind::Drop {
            ctx.authorize(Permission::CashDrop)?;
            None
        } else {
            ctx.authorize_with_approval(Permission::CashPaidInOut, ctx.register.register_id, None)?
        };
        let reason = CashMovement::check(kind, amount, reason)
            .map_err(|e| AppError::Validation(e.to_string(), ErrorCode::ValidationFailed))?;
        let session = self
            .cash
            .open_cash_session(ctx.register.register_id)
            .await?
            .ok_or_else(no_session)?;
        let ids = ctx.ids.as_ref();
        let movement = CashMovement {
            id: CashMovementId::generate(ids),
            session_id: session.id,
            kind,
            amount,
            reason,
            made_by: ctx.actor()?.user_id,
            approved_by,
            made_at: ctx.now(),
        };
        let payload = serde_json::json!({
            "registerId": ctx.register.register_id,
            "movement": &movement,
        });
        let mut entry = AuditEntry::new(ids, movement_action(kind), "cash_session", session.id)
            .with_metadata(serde_json::json!({
                "amountMinor": amount.minor().to_string(),
                "reason": movement.reason,
            }));
        if let Some(approver) = approved_by {
            entry = entry.with_approver(approver);
        }
        let set = WriteSet::builder(ctx.write_context())
            .record_cash_movement(movement.clone())
            .outbox(OutboxDraft::new(
                ids,
                "cash_session.movement",
                1,
                cash_session_aggregate(session.id),
                None,
                &payload,
            )?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(movement)
    }

    pub async fn open(&self, ctx: &CommandContext, float: Money) -> Result<CashSessionRecord, AppError> {
        ctx.authorize(Permission::CashSessionOpen)?;
        let actor = ctx.actor()?.clone();
        let float = cash_amount(float)
            .map_err(|e| AppError::Validation(e.to_string(), ErrorCode::ValidationFailed))?;
        if self
            .cash
            .open_cash_session(ctx.register.register_id)
            .await?
            .is_some()
        {
            return Err(AppError::Write(WriteError::CashSessionAlreadyOpen));
        }
        let timezone = self.pricing.timezone().await?;
        let tz =
            pos_domain::time::parse_time_zone(&timezone).map_err(|e| AppError::Internal(e.to_string()))?;
        let ids = ctx.ids.as_ref();
        let session = OpenedSession {
            id: CashSessionId::generate(ids),
            opened_by: actor.user_id,
            opened_at: ctx.now(),
            opening_float: float,
            business_date: pos_domain::time::business_date(ctx.now(), tz)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        };
        let aggregate = cash_session_aggregate(session.id);
        let payload = serde_json::json!({
            "session": &session,
            "registerId": ctx.register.register_id,
            "locationId": ctx.register.location_id,
        });
        let set = WriteSet::builder(ctx.write_context())
            .open_cash_session(session.clone(), SESSION_NUMBER)
            .outbox(OutboxDraft::new(
                ids,
                "cash_session.opened",
                1,
                aggregate,
                None,
                &payload,
            )?)
            .audit(
                AuditEntry::new(ids, audit::CASH_SESSION_OPENED, "cash_session", session.id)
                    .with_metadata(serde_json::json!({ "openingFloatMinor": float.minor().to_string() })),
            )
            .build()?;
        self.store.apply(set).await?;
        self.cash
            .cash_session(session.id)
            .await?
            .ok_or_else(|| AppError::Internal("the opened session is not readable".into()))
    }

    /// Closes the open session with the counted cash, and what the card machine and the bank's
    /// app say was taken (`read`). Final.
    pub async fn close(
        &self,
        ctx: &CommandContext,
        counted: Money,
        read: &[(TenderKind, Money)],
        note: Option<String>,
    ) -> Result<ClosedCash, AppError> {
        ctx.authorize(Permission::CashSessionClose)?;
        let actor = ctx.actor()?.clone();
        let counted = cash_amount(counted)
            .map_err(|e| AppError::Validation(e.to_string(), ErrorCode::ValidationFailed))?;
        let note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        let session = self
            .cash
            .open_cash_session(ctx.register.register_id)
            .await?
            .ok_or_else(no_session)?;
        let info = self
            .receipts
            .receipt_info(ctx.register.register_id, actor.user_id)
            .await?;
        let sandbox = !matches!(
            self.setup.device_identity().await?.map(|d| d.mode),
            Some(RegisterMode::Live)
        );
        // A sale may land between reading the totals and closing: the store refuses, and we
        // read again. Three tries is plenty on one till.
        let mut tries = 0;
        let closed = loop {
            tries += 1;
            let totals = self.cash.cash_session_totals(session.id).await?;
            let expected = totals
                .expected_cash(session.opening_float)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let closed = ClosedSession {
                id: session.id,
                closed_by: actor.user_id,
                closed_at: ctx.now(),
                opening_float: session.opening_float,
                counted,
                expected,
                variance: variance(counted, expected).map_err(|e| AppError::Internal(e.to_string()))?,
                checked: totals
                    .check(read)
                    .map_err(|e| AppError::Validation(e.to_string(), ErrorCode::ValidationFailed))?,
                totals,
                note: note.clone(),
            };
            let ids = ctx.ids.as_ref();
            let z = pos_receipts::z_summary(
                &closed,
                &receipt_context(&info),
                &pos_receipts::ZContext {
                    session_number: session.number.clone(),
                    opened_local: session.opened_local.clone(),
                    opened_by: session.opened_by_name.clone(),
                    closed_local: pos_domain::time::local_date_time(
                        ctx.now(),
                        &self.pricing.timezone().await?,
                    )
                    .unwrap_or_default(),
                    currency_exponent: session.currency_exponent,
                    sandbox,
                },
            );
            let payload = serde_json::json!({
                "session": &closed,
                "sessionNumber": &session.number,
                "registerId": ctx.register.register_id,
            });
            let set = WriteSet::builder(ctx.write_context())
                .close_cash_session(closed.clone())
                .insert_receipt(
                    ReceiptId::generate(ids),
                    ("cash_session", session.id.to_string()),
                    pos_receipts::CONTENT_VERSION,
                    serde_json::to_value(&z).map_err(|e| AppError::Internal(e.to_string()))?,
                    None,
                )
                .outbox(OutboxDraft::new(
                    ids,
                    "cash_session.closed",
                    1,
                    cash_session_aggregate(session.id),
                    None,
                    &payload,
                )?)
                .audit(
                    AuditEntry::new(ids, audit::CASH_SESSION_CLOSED, "cash_session", session.id)
                        .with_metadata(serde_json::json!({
                            "countedMinor": counted.minor().to_string(),
                            "expectedMinor": closed.expected.minor().to_string(),
                            "varianceMinor": closed.variance.minor().to_string(),
                            "checked": &closed.checked,
                        })),
                )
                .build()?;
            match self.store.apply(set).await {
                Ok(_) => break closed,
                Err(WriteError::CashSessionChanged) if tries < 3 => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let session = self
            .cash
            .cash_session(session.id)
            .await?
            .ok_or_else(|| AppError::Internal("the closed session is not readable".into()))?;
        let full = sees_variance(ctx)?;
        Ok(ClosedCash {
            session,
            counted,
            expected: full.then_some(closed.expected),
            variance: full.then_some(closed.variance),
            totals: full.then_some(closed.totals),
            checked: if full { closed.checked } else { Vec::new() },
        })
    }

    /// The stored Z summary of a closed session (`None`: the last one on this till).
    pub async fn z_summary(
        &self,
        ctx: &CommandContext,
        session: Option<CashSessionId>,
        width_mm: Option<u32>,
    ) -> Result<RenderedReceipt, AppError> {
        let (_, json) = self.z_receipt(ctx, session).await?;
        ReceiptService {
            receipts: self.receipts.clone(),
            printer: None,
        }
        .rendered(ctx, &json, width_mm)
        .await
    }

    /// The Z summary's stored receipt, for printing. Needs `CashSessionViewVariance`.
    pub async fn z_receipt(
        &self,
        ctx: &CommandContext,
        session: Option<CashSessionId>,
    ) -> Result<(ReceiptId, String), AppError> {
        stored_z(self.cash.as_ref(), ctx, session).await
    }
}

/// A closed session's stored Z summary (`None`: the last one on this till). Needs
/// `CashSessionViewVariance`: the summary states expected cash and the variance.
pub(crate) async fn stored_z(
    cash: &dyn CashQueries,
    ctx: &CommandContext,
    session: Option<CashSessionId>,
) -> Result<(ReceiptId, String), AppError> {
    ctx.authorize(Permission::CashSessionViewVariance)?;
    let id = match session {
        Some(id) => id,
        None => cash
            .last_closed_cash_session(ctx.register.register_id)
            .await?
            .ok_or_else(|| {
                AppError::Validation(
                    "no closed session on this till yet".into(),
                    ErrorCode::ValidationFailed,
                )
            })?,
    };
    cash.cash_session_receipt(id).await?.ok_or_else(|| {
        AppError::Validation(
            "that session has no Z summary".into(),
            ErrorCode::ValidationFailed,
        )
    })
}
