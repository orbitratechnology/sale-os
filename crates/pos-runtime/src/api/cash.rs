//! Cash session commands (E15-T02).

use crate::api::app::err;
use crate::dto::{CashStateDto, ClosedCashDto, PrintJobDto, ReceiptDto};
use crate::{ApiError, AppServices, card_guard};
use pos_domain::Money;
use serde_json::json;

/// The register's drawer: the open session (if any) and whether sales need one.
pub async fn cash_session_current(services: &AppServices) -> Result<CashStateDto, ApiError> {
    let ctx = services.context().await?;
    let s = services.app()?.cash.current(&ctx).await.map_err(err)?;
    Ok(CashStateDto::from_state(&s))
}

/// Opens the drawer with a float.
pub async fn cash_session_open(services: &AppServices, float: Money) -> Result<CashStateDto, ApiError> {
    card_guard::check("cash_session_open", &json!({"float": &float}))?;
    let ctx = services.context().await?;
    let app = services.app()?;
    app.cash.open(&ctx, float).await.map_err(err)?;
    let s = app.cash.current(&ctx).await.map_err(err)?;
    Ok(CashStateDto::from_state(&s))
}

/// Records cash that moves without a sale, and opens the drawer for it: to the safe (`drop`),
/// `paid_in` or `paid_out`, the last two with a reason and, for a cashier, an approval.
pub async fn cash_move(
    services: &AppServices,
    kind: pos_domain::cash::MovementKind,
    amount: Money,
    reason: Option<String>,
    approval_token_id: Option<pos_domain::ApprovalId>,
) -> Result<CashStateDto, ApiError> {
    card_guard::check("cash_move", &json!({"amount": &amount, "reason": &reason}))?;
    let (ctx, token) = services.context_with_approval(approval_token_id).await?;
    let app = services.app()?;
    let moved = app
        .cash
        .move_cash(&ctx, kind, amount, reason.as_deref())
        .await
        .map_err(err);
    services.settle(token, &moved);
    let moved = moved?;
    // The movement stands also where the drawer opens with a key, or does not open.
    app.devices.for_movement(&ctx, &moved).await;
    let s = app.cash.current(&ctx).await.map_err(err)?;
    Ok(CashStateDto::from_state(&s))
}

/// Closes the drawer with the counted cash. Final. A cashier's count is blind: the reply
/// has no expected cash or variance.
pub async fn cash_session_close(
    services: &AppServices,
    counted: Money,
    read: Vec<crate::dto::ReadTotalDto>,
    note: Option<String>,
) -> Result<ClosedCashDto, ApiError> {
    card_guard::check(
        "cash_session_close",
        &json!({"counted": &counted, "read": &read, "note": &note}),
    )?;
    let read: Vec<_> = read.into_iter().map(|r| (r.kind, r.total)).collect();
    let ctx = services.context().await?;
    let closed = services
        .app()?
        .cash
        .close(&ctx, counted, &read, note)
        .await
        .map_err(err)?;
    Ok(ClosedCashDto::from_closed(&closed))
}

/// A closed session's Z summary as stored (`sessionId: null`: the last one on this till).
pub async fn cash_session_z_get(
    services: &AppServices,
    session_id: Option<pos_domain::CashSessionId>,
    width_mm: Option<u32>,
) -> Result<ReceiptDto, ApiError> {
    let ctx = services.context().await?;
    let r = services
        .app()?
        .cash
        .z_summary(&ctx, session_id, width_mm)
        .await
        .map_err(err)?;
    Ok(ReceiptDto::from_rendered(&r))
}

/// Prints a closed session's Z summary (later copies are reprints).
pub async fn cash_session_z_print(
    services: &AppServices,
    session_id: Option<pos_domain::CashSessionId>,
) -> Result<PrintJobDto, ApiError> {
    let ctx = services.context().await?;
    let app = services.app()?;
    let (receipt, _) = app.cash.z_receipt(&ctx, session_id).await.map_err(err)?;
    let job = app.prints.print_receipt(&ctx, receipt).await.map_err(err)?;
    Ok(PrintJobDto::from_record(&job))
}

/// Saves a closed session's Z summary as a PDF (`sessionId: null`: the last one on this
/// till), on the till's receipt paper or A4. As with receipts (E13-T04), Rust renders it,
/// asks where to save it with the system dialog and writes the file; the screen never
/// names a path. `null` when the user cancels. Audited as `receipt.exported_pdf`.
pub async fn cash_session_z_export_pdf(
    services: &AppServices,
    session_id: Option<pos_domain::CashSessionId>,
    paper: crate::dto::PdfPaperDto,
) -> Result<Option<crate::dto::SavedFileDto>, ApiError> {
    let ctx = services.context().await?;
    crate::api::sale::save_pdf(
        services,
        &ctx,
        pos_application::receipts::ReceiptOf::ZSummary(session_id),
        paper,
    )
    .await
}
