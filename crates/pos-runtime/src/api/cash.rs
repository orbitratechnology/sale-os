//! Cash session commands (E15-T02).

use crate::api::app::err;
use crate::dto::{CashStateDto, ClosedCashDto, PrintJobDto, ReceiptDto, money_in};
use crate::{ApiError, AppServices, card_guard};
use serde_json::json;

/// The register's drawer: the open session (if any) and whether sales need one.
pub async fn cash_session_current(services: &AppServices) -> Result<CashStateDto, ApiError> {
    let ctx = services.context().await?;
    let s = services.app()?.cash.current(&ctx).await.map_err(err)?;
    Ok(CashStateDto::from_state(&s))
}

/// Opens the drawer with a float (minor units).
pub async fn cash_session_open(
    services: &AppServices,
    float_minor: String,
) -> Result<CashStateDto, ApiError> {
    card_guard::check("cash_session_open", &json!({"floatMinor": &float_minor}))?;
    let ctx = services.context().await?;
    let float = money_in("floatMinor", &float_minor)?;
    let app = services.app()?;
    app.cash.open(&ctx, float).await.map_err(err)?;
    let s = app.cash.current(&ctx).await.map_err(err)?;
    Ok(CashStateDto::from_state(&s))
}

/// Closes the drawer with the counted cash. Final. A cashier's count is blind: the reply
/// has no expected cash or variance.
pub async fn cash_session_close(
    services: &AppServices,
    counted_minor: String,
    note: Option<String>,
) -> Result<ClosedCashDto, ApiError> {
    card_guard::check(
        "cash_session_close",
        &json!({"countedMinor": &counted_minor, "note": &note}),
    )?;
    let ctx = services.context().await?;
    let counted = money_in("countedMinor", &counted_minor)?;
    let closed = services
        .app()?
        .cash
        .close(&ctx, counted, note)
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
/// asks where to save it with the system dialog and writes the file; the WebView never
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
