//! Device-local reports (E14). Definitions: docs/reporting-definitions.md.

use crate::api::app::err;
use crate::api::device::PrintedDto;
use crate::dto::{
    CloudGroupByDto, CloudSalesReportDto, DateRangeDto, SalesSummaryDto, SavedFileDto, StockReportDto,
    TenderMixDto, ToOrderDto, TopByDto, TopProductsDto, VatReportDto,
};
use crate::{ApiError, AppServices, card_guard};
use serde_json::json;

/// Sales, discounts, tax, refunds and net sales per business day and for the range.
pub async fn reports_sales_summary(
    services: &AppServices,
    range: DateRangeDto,
) -> Result<SalesSummaryDto, ApiError> {
    card_guard::check("reports_sales_summary", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    let (from, to) = range.parse()?;
    let s = services
        .app()?
        .reports
        .sales_summary(&ctx, from, to)
        .await
        .map_err(err)?;
    Ok(SalesSummaryDto::from_summary(&s, ctx.now()))
}

/// Payments taken and refunded per tender type, split by who confirmed them.
pub async fn reports_tender_mix(
    services: &AppServices,
    range: DateRangeDto,
) -> Result<TenderMixDto, ApiError> {
    card_guard::check("reports_tender_mix", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    let (from, to) = range.parse()?;
    let rows = services
        .app()?
        .reports
        .tender_mix(&ctx, from, to)
        .await
        .map_err(err)?;
    Ok(TenderMixDto::from_rows(&rows, ctx.now()))
}

/// The best sellers in the range, returns netted off.
pub async fn reports_top_products(
    services: &AppServices,
    range: DateRangeDto,
    by: TopByDto,
    limit: u32,
) -> Result<TopProductsDto, ApiError> {
    card_guard::check("reports_top_products", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    let (from, to) = range.parse()?;
    let by = match by {
        TopByDto::Quantity => pos_application::reports::TopBy::Quantity,
        TopByDto::Value => pos_application::reports::TopBy::Value,
    };
    let rows = services
        .app()?
        .reports
        .top_products(&ctx, from, to, by, limit)
        .await
        .map_err(err)?;
    Ok(TopProductsDto::from_rows(&rows, ctx.now()))
}

/// Current stock from the recorded movements; `lowOnly` keeps low and negative items.
pub async fn reports_stock(services: &AppServices, low_only: bool) -> Result<StockReportDto, ApiError> {
    let ctx = services.context().await?;
    let rows = services.app()?.reports.stock(&ctx, low_only).await.map_err(err)?;
    Ok(StockReportDto::from_rows(&rows, ctx.now()))
}

/// The VAT of the range by rate, what was sold without it, and the tax invoices issued (REP-009).
pub async fn reports_vat(services: &AppServices, range: DateRangeDto) -> Result<VatReportDto, ApiError> {
    card_guard::check("reports_vat", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    let (from, to) = range.parse()?;
    let report = services.app()?.reports.vat(&ctx, from, to).await.map_err(err)?;
    VatReportDto::from_report(report, ctx.now())
}

/// How far to look back at what sold, how long the goods should last, and one supplier's alone.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrderForDto {
    pub look_back_weeks: u32,
    pub cover_weeks: u32,
    #[serde(default)]
    pub supplier: Option<String>,
}

impl From<OrderForDto> for pos_application::reports::OrderFor {
    fn from(o: OrderForDto) -> Self {
        Self {
            look_back_weeks: o.look_back_weeks,
            cover_weeks: o.cover_weeks,
            supplier: o.supplier,
        }
    }
}

/// What to order (INV-012), the most urgent first.
pub async fn reports_to_order(services: &AppServices, what: OrderForDto) -> Result<ToOrderDto, ApiError> {
    card_guard::check("reports_to_order", &json!({"what": &what}))?;
    let ctx = services.context().await?;
    let list = services
        .app()?
        .ordering
        .list(&ctx, &what.into())
        .await
        .map_err(err)?;
    Ok(ToOrderDto::from_list(list, ctx.now()))
}

/// The list on the receipt printer, by supplier and shelf.
pub async fn to_order_print(services: &AppServices, what: OrderForDto) -> Result<PrintedDto, ApiError> {
    card_guard::check("to_order_print", &json!({"what": &what}))?;
    let ctx = services.context().await?;
    let done = services
        .app()?
        .ordering
        .print(&ctx, &what.into())
        .await
        .map_err(err)?;
    Ok(done.into())
}

/// What the list is saved as.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListFileDto {
    Pdf,
    Csv,
}

/// Saves the list where the user says. `null` when the user cancels.
pub async fn to_order_save(
    services: &AppServices,
    what: OrderForDto,
    file: ListFileDto,
) -> Result<Option<SavedFileDto>, ApiError> {
    card_guard::check("to_order_save", &json!({"what": &what}))?;
    let ctx = services.context().await?;
    let ordering = &services.app()?.ordering;
    let (bytes, name, kind, extension) = match file {
        ListFileDto::Pdf => (
            ordering.pdf(&ctx, &what.into()).await,
            "to-order.pdf",
            "PDF",
            "pdf",
        ),
        ListFileDto::Csv => (
            ordering.csv(&ctx, &what.into()).await,
            "to-order.csv",
            "CSV",
            "csv",
        ),
    };
    let bytes = bytes.map_err(err)?;
    let Some(path) = services.save_where(name, kind, extension).await else {
        return Ok(None);
    };
    crate::api::sale::write_replacing(&path, &bytes).map_err(ApiError::internal)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    ordering.saved(&ctx, &file_name).await.map_err(err)?;
    services.file_dialog.saved(&path);
    Ok(Some(SavedFileDto {
        file_name,
        path: path.display().to_string(),
    }))
}

/// Exports a dataset as CSV (RFC 4180, UTF-8 with BOM). Rust asks where to save it with
/// the system dialog and writes the file (a screen never names a path), then audits it
/// (`report.exported`). `null` when the user cancels: nothing is saved or recorded. Dated
/// datasets need `range`.
pub async fn export_csv(
    services: &AppServices,
    dataset: crate::dto::ExportDatasetDto,
    range: Option<DateRangeDto>,
) -> Result<Option<crate::dto::ExportResultDto>, ApiError> {
    card_guard::check("export_csv", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    let range = range.map(|r| r.parse()).transpose()?;
    let app = services.app()?;
    let mut export = app
        .exports
        .build(&ctx, dataset.into_domain(), range)
        .await
        .map_err(err)?;
    let Some(path) = services.save_where(&export.file_name, "CSV", "csv").await else {
        return Ok(None);
    };
    crate::api::sale::write_replacing(&path, &export.bytes).map_err(ApiError::internal)?;
    export.file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    app.exports.record(&ctx, &export).await.map_err(err)?;
    services.file_dialog.saved(&path);
    Ok(Some(crate::dto::ExportResultDto {
        path: path.display().to_string(),
        file_name: export.file_name.clone(),
        rows: u32::try_from(export.rows).unwrap_or(u32::MAX),
    }))
}

/// E15-T01 (owner): the audit log, newest first, filtered by action, user and dates.
pub async fn audit_list(
    services: &AppServices,
    filter: crate::dto::AuditFilterDto,
    before: Option<String>,
    limit: Option<u32>,
) -> Result<crate::dto::AuditPageDto, ApiError> {
    card_guard::check("audit_list", &json!({"filter": &filter, "before": &before}))?;
    let ctx = services.context().await?;
    let filter = filter.into_filter()?;
    let page = services
        .app()?
        .audit
        .list(&ctx, &filter, before.as_deref(), limit)
        .await
        .map_err(err)?;
    Ok(crate::dto::AuditPageDto::from_page(page))
}

/// Sales across every register, from the cloud or the shop's main till (E14-T05). Offline, the figures last fetched
/// for the same range and grouping, marked stale; `SYNC_OFFLINE` when there are none, and
/// `SYNC_NOT_LINKED` before this register is linked.
pub async fn reports_cloud_sales(
    services: &AppServices,
    range: DateRangeDto,
    group_by: CloudGroupByDto,
) -> Result<CloudSalesReportDto, ApiError> {
    card_guard::check("reports_cloud_sales", &json!({"range": &range}))?;
    let ctx = services.context().await?;
    // The role first, as every command: then whether there is a cloud at all.
    ctx.authorize(pos_domain::Permission::ReportsView).map_err(err)?;
    let (from, to) = range.parse()?;
    let cloud = crate::api::sync::server(services)?;
    let r = cloud
        .reports
        .sales(&ctx, from, to, group_by.into())
        .await
        .map_err(err)?;
    Ok(CloudSalesReportDto::from_report(&r))
}
