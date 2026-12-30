//! Sales history and sale detail (E12-T03). A completed sale never changes: where one of its
//! payments was recorded the wrong way (POS-018), a correction is written beside it.

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::queries::{SalesFilter, SalesQueries};
use crate::records::{SaleDetail, SalesCursor, SalesPage};
use crate::write::sale_aggregate;
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::cash::PaymentCorrection;
use pos_domain::settlement::{TenderKind, clean_reference};
use pos_domain::{ErrorCode, HasErrorCode, PaymentCorrectionId, Permission, SaleId, TenderId};
use std::sync::Arc;

/// Rows per page when the caller does not say, and the most it may ask for.
pub const DEFAULT_PAGE: u32 = 50;
pub const MAX_PAGE: u32 = 200;

pub struct SalesService {
    pub store: Arc<dyn LocalStore>,
    pub sales: Arc<dyn SalesQueries>,
}

impl SalesService {
    pub async fn list(
        &self,
        ctx: &CommandContext,
        filter: &SalesFilter,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<SalesPage, AppError> {
        ctx.authorize(Permission::SalesView)?;
        if let (Some(from), Some(to)) = (filter.from, filter.to)
            && from > to
        {
            return Err(AppError::Validation(
                "the start date is after the end date".into(),
                ErrorCode::ValidationFailed,
            ));
        }
        let after = match after {
            Some(s) => Some(SalesCursor::decode(s).ok_or_else(|| {
                AppError::Validation("that page token is not valid".into(), ErrorCode::ValidationFailed)
            })?),
            None => None,
        };
        let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
        Ok(self.sales.list_sales(filter, after.as_ref(), limit).await?)
    }

    pub async fn get(&self, ctx: &CommandContext, sale: SaleId) -> Result<SaleDetail, AppError> {
        ctx.authorize(Permission::SalesView)?;
        self.sales.sale_detail(sale).await?.ok_or_else(|| {
            AppError::Validation("no such sale on this device".into(), ErrorCode::ValidationFailed)
        })
    }

    /// Whether its payments can still be corrected: until the drawer they are in is counted, or
    /// for a sale without a drawer on the day it was made.
    pub fn correctable(&self, ctx: &CommandContext, sale: &SaleDetail) -> Result<bool, AppError> {
        if let Some(open) = sale.drawer_open {
            return Ok(open);
        }
        let zone = pos_domain::time::parse_time_zone(&sale.timezone)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let today = pos_domain::time::business_date(ctx.now(), zone)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(sale.business_date == today.to_string())
    }

    /// Counts a payment of a finished sale as what it was, such as a card recorded as cash. A
    /// cashier needs a manager. What a terminal confirmed is never touched.
    pub async fn correct_payment(
        &self,
        ctx: &CommandContext,
        sale: SaleId,
        tender: TenderId,
        to: TenderKind,
        reference: Option<&str>,
    ) -> Result<SaleDetail, AppError> {
        let refused = |says: &str| Err(AppError::Validation(says.into(), ErrorCode::ValidationFailed));
        let detail = self.get(ctx, sale).await?;
        let Some(paid) = detail.tenders.iter().find(|t| t.tender_id == tender) else {
            return refused("that payment is not one of this sale");
        };
        if paid.confirmation_source != "operator" || paid.status != "confirmed" {
            return refused("a terminal confirmed that payment: it stays as it is");
        }
        if paid.kind == to {
            return refused("the payment is recorded like that already");
        }
        if !self.correctable(ctx, &detail)? {
            return refused("the drawer of that sale is counted: its payments are final");
        }
        let approved_by = ctx.authorize_with_approval(Permission::PaymentCorrect, sale, None)?;
        let reference = if to.is_cash() {
            None
        } else {
            clean_reference(reference).map_err(|e| AppError::Validation(e.to_string(), e.error_code()))?
        };
        let ids = ctx.ids.as_ref();
        let correction = PaymentCorrection {
            id: PaymentCorrectionId::generate(ids),
            sale_id: sale,
            tender_id: tender,
            from: paid.kind,
            to,
            amount: paid.amount,
            reference,
            made_by: ctx.actor()?.user_id,
            approved_by,
            made_at: ctx.now(),
        };
        let payload = serde_json::json!({
            "registerId": ctx.register.register_id,
            "correction": &correction,
        });
        let mut entry =
            AuditEntry::new(ids, audit::PAYMENT_CORRECTED, "sale", sale).with_metadata(serde_json::json!({
                "from": correction.from.as_str(),
                "to": correction.to.as_str(),
                "amountMinor": correction.amount.minor().to_string(),
            }));
        if let Some(approver) = approved_by {
            entry = entry.with_approver(approver);
        }
        let set = WriteSet::builder(ctx.write_context())
            .correct_payment(correction)
            .outbox(OutboxDraft::new(
                ids,
                "sale.payment_corrected",
                1,
                sale_aggregate(sale),
                None,
                &payload,
            )?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        self.get(ctx, sale).await
    }
}
