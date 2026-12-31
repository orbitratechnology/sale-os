//! What to order (INV-012) as something to take along: on the receipt printer, as a PDF, or as a CSV
//! file for the supplier or a spreadsheet.

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::export::{Cell, Table, decimal, quantity};
use crate::printing::{columns_for, encode_for};
use crate::queries::{CartQueries, ReceiptQueries};
use crate::reports::{OrderFor, OrderRow, ReportService};
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_device_ports::{PrintResult, ReceiptOutputPort};
use pos_domain::{BusinessDate, Money, Permission};
use pos_receipts::order_list::{self, OrderLine, OrderList};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

pub struct OrderingService {
    pub store: Arc<dyn LocalStore>,
    pub reports: ReportService,
    /// For the shop's time zone.
    pub pricing: Arc<dyn CartQueries>,
    pub receipts: Arc<dyn ReceiptQueries>,
    pub printer: Arc<dyn ReceiptOutputPort>,
}

/// The list, and what all of it costs about, where the shop knows what things cost.
#[derive(Clone, Debug, PartialEq)]
pub struct ToOrder {
    pub day: BusinessDate,
    /// Everyone something is to be ordered from, whoever was asked for.
    pub suppliers: Vec<String>,
    pub rows: Vec<OrderRow>,
    pub cost: Option<Money>,
    pub currency_exponent: u8,
}

impl OrderingService {
    pub async fn list(&self, ctx: &CommandContext, what: &OrderFor) -> Result<ToOrder, AppError> {
        let zone = pos_domain::time::parse_time_zone(&self.pricing.timezone().await?)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let day = pos_domain::time::business_date(ctx.now(), zone)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let mut rows = self.reports.to_order(ctx, day, what).await?;
        let suppliers: BTreeSet<String> = rows.iter().filter_map(|r| r.item.supplier.clone()).collect();
        if what.supplier.is_some() {
            rows.retain(|r| r.item.supplier == what.supplier);
        }
        let known: Vec<Money> = rows.iter().filter_map(OrderRow::cost).collect();
        let (_, currency_exponent) = self.reports.reports.report_settings().await?;
        Ok(ToOrder {
            day,
            suppliers: suppliers.into_iter().collect(),
            cost: (!known.is_empty())
                .then(|| Money::checked_sum(known).map_err(|e| AppError::Internal(e.to_string())))
                .transpose()?,
            rows,
            currency_exponent,
        })
    }

    /// As it is printed: together what comes from the same place, in the order of the shelves.
    async fn on_paper(&self, ctx: &CommandContext, what: &OrderFor) -> Result<(OrderList, usize), AppError> {
        let list = self.list(ctx, what).await?;
        let info = self
            .receipts
            .receipt_info(ctx.register.register_id, ctx.actor()?.user_id)
            .await?;
        let mut rows = list.rows;
        rows.sort_by_key(|r| {
            let i = &r.item;
            (
                i.supplier.is_none(),
                i.supplier.clone().map(|s| s.to_lowercase()),
                i.shelf.is_none(),
                i.shelf.clone(),
                i.name.to_lowercase(),
            )
        });
        let weeks = |n: u32| {
            if n == 1 {
                "1 week".to_owned()
            } else {
                format!("{n} weeks")
            }
        };
        let paper = OrderList {
            shop: info.business_name.clone(),
            about: format!(
                "For {}, from what sold in {}",
                weeks(what.cover_weeks),
                weeks(what.look_back_weeks)
            ),
            date: list.day.to_string(),
            lines: rows.iter().map(line).collect(),
            cost: list.cost.map(|c| {
                let amount = decimal(c.minor(), u32::from(list.currency_exponent));
                format!("Costs about {amount}, where the cost is known")
            }),
        };
        let mm = usize::try_from(info.paper_width_mm).unwrap_or(80);
        Ok((paper, mm))
    }

    pub async fn pdf(&self, ctx: &CommandContext, what: &OrderFor) -> Result<Vec<u8>, AppError> {
        ctx.authorize(Permission::ReportsExport)?;
        let (paper, _) = self.on_paper(ctx, what).await?;
        order_list::pdf(&paper).map_err(|e| AppError::Internal(e.to_string()))
    }

    pub async fn print(&self, ctx: &CommandContext, what: &OrderFor) -> Result<PrintResult, AppError> {
        let (paper, mm) = self.on_paper(ctx, what).await?;
        let caps = self.printer.capabilities();
        let columns = columns_for(&caps, u16::try_from(mm).unwrap_or(80));
        let lines = order_list::lines(&paper, columns);
        let bytes = encode_for(&caps, &lines, columns);
        // A slow printer needs about a tenth of a second for each line.
        let timeout = crate::printing::DEFAULT_PRINT_TIMEOUT
            + Duration::from_millis(100) * u32::try_from(lines.len()).unwrap_or(0);
        Ok(
            tokio::time::timeout(timeout, self.printer.submit("to-order", &bytes))
                .await
                .unwrap_or_else(|_| PrintResult::Uncertain("the printer did not answer".into())),
        )
    }

    pub async fn csv(&self, ctx: &CommandContext, what: &OrderFor) -> Result<Vec<u8>, AppError> {
        ctx.authorize(Permission::ReportsExport)?;
        let list = self.list(ctx, what).await?;
        let table = Table {
            header: vec![
                "name",
                "variant",
                "sku",
                "supplier",
                "shelf",
                "unit",
                "on_hand",
                "sold_per_week",
                "days_left",
                "order",
                "cost",
            ],
            rows: list
                .rows
                .iter()
                .map(|r| {
                    let i = &r.item;
                    vec![
                        Cell::Text(i.name.clone()),
                        Cell::Text(i.label.clone()),
                        i.sku.clone().into(),
                        i.supplier.clone().into(),
                        i.shelf.clone().into(),
                        Cell::from(i.unit.code()),
                        Cell::Qty(i.selling.on_hand.milli()),
                        Cell::Qty(r.advice.a_week.milli()),
                        r.advice
                            .days_left
                            .map_or(Cell::Empty, |d| Cell::Int(i64::from(d))),
                        Cell::Qty(r.advice.order.milli()),
                        r.cost().map_or(Cell::Empty, |c| Cell::Money(c.minor())),
                    ]
                })
                .collect(),
        };
        Ok(table.to_csv(u32::from(list.currency_exponent)))
    }

    /// The list left the till as a file (`report.exported`).
    pub async fn saved(&self, ctx: &CommandContext, file: &str) -> Result<(), AppError> {
        let ids = ctx.ids.as_ref();
        let entry = AuditEntry::new(ids, audit::REPORT_EXPORTED, "export", "to_order")
            .with_metadata(serde_json::json!({ "dataset": "to_order", "file": file }));
        let set = WriteSet::builder(ctx.write_context())
            .outbox(OutboxDraft::audit_recorded(ids, &entry)?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }
}

fn line(r: &OrderRow) -> OrderLine {
    let i = &r.item;
    let unit = if i.unit == pos_domain::catalog::Unit::Ea {
        String::new()
    } else {
        format!(" {}", i.unit.code())
    };
    OrderLine {
        name: if i.label.is_empty() {
            i.name.clone()
        } else {
            format!("{} {}", i.name, i.label)
        },
        order: format!("{}{unit}", quantity(r.advice.order.milli())),
        left: quantity(i.selling.on_hand.milli()),
        a_week: a_week(r.advice.a_week.milli()),
        shelf: i.shelf.clone(),
        supplier: i.supplier.clone(),
    }
}

/// Of what sells by the dozen nobody needs the tenths.
pub fn a_week(milli: i64) -> String {
    if milli >= 10_000 {
        ((milli + 500) / 1000).to_string()
    } else {
        quantity((milli + 50) / 100 * 100)
    }
}
