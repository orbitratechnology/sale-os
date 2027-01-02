//! Report queries (E14-T01/T02). Definitions: docs/reporting-definitions.md. Every query
//! filters on `business_date` (indexed) and `mode = 'live'`.

use crate::SqliteStore;
use pos_application::queries::QueryError;
use pos_application::reports::{
    DayFigures, ReportQueries, SalesFigures, SellingRow, StockRow, StockStatus, TaxInvoiceRow, TenderMixRow,
    TopBy, TopProductRow, VatReport, VatRow,
};
use pos_domain::catalog::Unit;
use pos_domain::pricing::TaxLine;
use pos_domain::reorder::Selling;
use pos_domain::settlement::TenderKind;
use pos_domain::time::BusinessDate;
use pos_domain::{Money, Quantity, Timestamp};
use std::collections::BTreeMap;

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

fn count(v: i64) -> Result<u32, QueryError> {
    u32::try_from(v).map_err(q)
}

/// The tax invoices that were issued on these days, in the order of their numbers.
async fn tax_invoices(
    store: &SqliteStore,
    (from, to): (BusinessDate, BusinessDate),
    timezone: &str,
) -> Result<Vec<TaxInvoiceRow>, QueryError> {
    type Row = (
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        Option<Vec<u8>>,
        i64,
    );
    let zone = pos_domain::time::parse_time_zone(timezone).map_err(q)?;
    // The day of an instant differs between zones by less than one: a day on either side is enough.
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.sale_id, i.invoice_number, i.issued_at, i.purchaser_tin, i.purchaser_name, s.receipt_number,
                d.document_json, d.packed,
                coalesce((SELECT sum(r.tax_minor) FROM returns r WHERE r.original_sale_id = i.sale_id), 0)
           FROM tax_invoices i JOIN sales s ON s.sale_id = i.sale_id
           JOIN receipts d ON d.source_type = 'tax_invoice' AND d.source_id = i.sale_id
          WHERE s.mode = 'live' AND i.issued_at BETWEEN ? AND ? ORDER BY i.invoice_seq",
    )
    .bind(from.began_utc().as_millis() - DAY)
    .bind(to.began_utc().as_millis() + 2 * DAY)
    .fetch_all(store.db().readers())
    .await
    .map_err(q)?;
    let mut all = Vec::new();
    for (sale, number, issued, tin, name, receipt, text, packed, refunded) in rows {
        let issued_on = pos_domain::time::business_date(Timestamp::from_millis(issued), zone).map_err(q)?;
        if issued_on < from || issued_on > to {
            continue;
        }
        let text = crate::packed::text(text, packed).map_err(q)?;
        let document: serde_json::Value = serde_json::from_str(&text).map_err(q)?;
        let amount = |name: &str| {
            document["taxInvoice"][name]
                .as_i64()
                .ok_or_else(|| q(format!("tax invoice {number} has no {name}")))
        };
        let (value, total) = (amount("valueOfSupply")?, amount("total")?);
        all.push(TaxInvoiceRow {
            sale_id: sale.parse().map_err(q)?,
            number,
            issued_on,
            purchaser_tin: tin,
            purchaser_name: name,
            receipt_number: receipt,
            value: Money::from_minor(value),
            vat: Money::from_minor(total - value),
            total: Money::from_minor(total),
            refunded_vat: Money::from_minor(refunded),
        });
    }
    Ok(all)
}

#[async_trait::async_trait]
impl ReportQueries for SqliteStore {
    async fn daily_figures(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Vec<DayFigures>, QueryError> {
        let r = self.db().readers();
        let sales: Vec<(String, i64, i64, i64, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT business_date, count(*), sum(subtotal_minor), sum(line_discount_total_minor),
               sum(order_discount_total_minor), sum(tax_total_minor), sum(rounding_minor), sum(total_minor),
               sum(service_charge_minor), sum(levy_minor)
             FROM sales WHERE mode = 'live' AND business_date BETWEEN ? AND ?
             GROUP BY business_date",
        )
        .bind(from.to_string())
        .bind(to.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        // Returns count on their own business date; a return of a sandbox sale is sandbox too.
        let returns: Vec<(String, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT r.business_date, count(*),
               coalesce(sum((SELECT sum(f.amount_minor) FROM refunds f WHERE f.return_id = r.return_id)), 0),
               sum(r.tax_minor), sum(r.rounding_minor),
               coalesce(sum((SELECT sum(l.service_charge_minor) FROM return_lines l WHERE l.return_id = r.return_id)), 0),
               coalesce(sum((SELECT sum(l.levy_minor) FROM return_lines l WHERE l.return_id = r.return_id)), 0)
             FROM returns r JOIN sales s ON s.sale_id = r.original_sale_id
             WHERE s.mode = 'live' AND r.business_date BETWEEN ? AND ?
             GROUP BY r.business_date",
        )
        .bind(from.to_string())
        .bind(to.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        let mut days: BTreeMap<String, SalesFigures> = BTreeMap::new();
        for (date, n, gross, line, order, tax, rounding, total, service, levy) in sales {
            let f = days.entry(date).or_default();
            f.sales_count = count(n)?;
            f.gross = Money::from_minor(gross);
            f.line_discounts = Money::from_minor(line);
            f.order_discounts = Money::from_minor(order);
            f.tax = Money::from_minor(tax);
            f.rounding = Money::from_minor(rounding);
            f.sales_total = Money::from_minor(total);
            f.service_charge = Money::from_minor(service);
            f.levy = Money::from_minor(levy);
        }
        for (date, n, refunds, tax, rounding, service, levy) in returns {
            let f = days.entry(date).or_default();
            f.returns_count = count(n)?;
            f.refunds = Money::from_minor(refunds);
            f.refunded_tax = Money::from_minor(tax);
            for (figure, back) in [
                (&mut f.rounding, rounding),
                (&mut f.service_charge, service),
                (&mut f.levy, levy),
            ] {
                *figure = Money::from_minor(figure.minor() - back);
            }
        }
        days.into_iter()
            .map(|(date, figures)| {
                Ok(DayFigures {
                    date: date.parse().map_err(q)?,
                    figures,
                })
            })
            .collect()
    }

    async fn tender_mix(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Vec<TenderMixRow>, QueryError> {
        let r = self.db().readers();
        let taken: Vec<(String, String, i64, i64)> = sqlx::query_as(
            "SELECT t.tender_type, t.confirmation_source, count(*), sum(t.amount_minor)
             FROM payments t JOIN sales s ON s.sale_id = t.sale_id
             WHERE s.mode = 'live' AND s.business_date BETWEEN ? AND ? AND t.status = 'confirmed'
             GROUP BY t.tender_type, t.confirmation_source",
        )
        .bind(from.to_string())
        .bind(to.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        let refunded: Vec<(String, String, i64, i64)> = sqlx::query_as(
            "SELECT f.tender_type, f.confirmation_source, count(*), sum(f.amount_minor)
             FROM refunds f JOIN returns x ON x.return_id = f.return_id JOIN sales s ON s.sale_id = x.original_sale_id
             WHERE s.mode = 'live' AND x.business_date BETWEEN ? AND ? AND f.status = 'confirmed'
             GROUP BY f.tender_type, f.confirmation_source",
        )
        .bind(from.to_string())
        .bind(to.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        let mut rows: BTreeMap<(String, String), TenderMixRow> = BTreeMap::new();
        let mut row = |kind: &str, source: &str| -> Result<(String, String), QueryError> {
            let key = (kind.to_owned(), source.to_owned());
            if !rows.contains_key(&key) {
                rows.insert(
                    key.clone(),
                    TenderMixRow {
                        kind: TenderKind::from_code(kind)
                            .ok_or_else(|| QueryError(format!("unknown tender {kind:?}")))?,
                        confirmation_source: source.to_owned(),
                        count: 0,
                        taken: Money::ZERO,
                        refund_count: 0,
                        refunded: Money::ZERO,
                    },
                );
            }
            Ok(key)
        };
        let mut keys = Vec::new();
        for (kind, source, n, amount) in taken {
            keys.push((row(&kind, &source)?, n, amount, false));
        }
        for (kind, source, n, amount) in refunded {
            keys.push((row(&kind, &source)?, n, amount, true));
        }
        for (key, n, amount, refund) in keys {
            let r = rows.get_mut(&key).expect("inserted above");
            if refund {
                r.refund_count = count(n)?;
                r.refunded = Money::from_minor(amount);
            } else {
                r.count = count(n)?;
                r.taken = Money::from_minor(amount);
            }
        }
        Ok(rows.into_values().collect())
    }

    async fn top_products(
        &self,
        from: BusinessDate,
        to: BusinessDate,
        by: TopBy,
        limit: u32,
    ) -> Result<Vec<TopProductRow>, QueryError> {
        let order = match by {
            TopBy::Quantity => "qty DESC, value DESC",
            TopBy::Value => "value DESC, qty DESC",
        };
        let rows: Vec<(String, String, String, i64, i64, Option<String>)> = sqlx::query_as(&format!(
            "WITH sold AS (
               SELECT l.variant_id, l.quantity_milli AS qty, l.total_minor AS value, s.occurred_at AS at,
                      l.name_snapshot AS name, l.variant_label_snapshot AS label
               FROM sales s JOIN sale_lines l ON l.sale_id = s.sale_id
               WHERE s.mode = 'live' AND s.business_date BETWEEN ?1 AND ?2),
             back AS (
               SELECT l.variant_id, -rl.quantity_milli AS qty, -rl.refund_minor AS value, NULL AS at,
                      l.name_snapshot AS name, l.variant_label_snapshot AS label
               FROM returns r JOIN return_lines rl ON rl.return_id = r.return_id
               JOIN sale_lines l ON l.sale_line_id = rl.original_sale_line_id
               JOIN sales s ON s.sale_id = r.original_sale_id
               WHERE s.mode = 'live' AND r.business_date BETWEEN ?1 AND ?2),
             movement AS (SELECT * FROM sold UNION ALL SELECT * FROM back),
             named AS (
               SELECT variant_id, name, label, row_number() OVER (PARTITION BY variant_id ORDER BY at DESC NULLS LAST) AS n
               FROM movement)
             SELECT m.variant_id, (SELECT name FROM named WHERE named.variant_id = m.variant_id AND n = 1),
                    (SELECT label FROM named WHERE named.variant_id = m.variant_id AND n = 1),
                    sum(m.qty) AS qty, sum(m.value) AS value,
                    (SELECT {} FROM products p JOIN product_variants v USING (product_id) WHERE v.variant_id = m.variant_id)
             FROM movement m GROUP BY m.variant_id
             ORDER BY {order}, 2 LIMIT ?3",
            crate::look::look_column!()
        ))
        .bind(from.to_string())
        .bind(to.to_string())
        .bind(i64::from(limit))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter()
            .map(|(v, name, label, qty, value, look)| {
                Ok(TopProductRow {
                    look: crate::look::look(&name, look.as_deref())?,
                    variant_id: v.parse().map_err(q)?,
                    name,
                    label,
                    quantity: Quantity::from_milli(qty),
                    value: Money::from_minor(value),
                })
            })
            .collect()
    }

    async fn stock_rows(&self) -> Result<Vec<StockRow>, QueryError> {
        type Row = (
            String,
            String,
            String,
            Option<String>,
            String,
            i64,
            i64,
            Option<i64>,
            Option<i64>,
            Option<String>,
            Option<String>,
        );
        // CROSS JOIN: along the variants as they stand, so that no page is read twice.
        let rows: Vec<Row> = sqlx::query_as(concat!(
            "SELECT v.variant_id, p.name, v.label, v.sku, p.unit_code,
               coalesce(b.sellable, 0), coalesce(b.damaged, 0), v.low_stock_threshold_milli, b.last_at, v.shelf, ",
            crate::look::look_column!(),
            " FROM product_variants v CROSS JOIN products p ON p.product_id = v.product_id
               LEFT JOIN (SELECT variant_id, max(last_movement_at) AS last_at,
                                 sum(CASE bucket WHEN 'sellable' THEN on_hand_milli END) AS sellable,
                                 sum(CASE bucket WHEN 'damaged' THEN on_hand_milli END) AS damaged
                            FROM stock_balances GROUP BY variant_id) b ON b.variant_id = v.variant_id
             WHERE v.track_stock = 1 AND v.status = 'active' AND p.status = 'active'",
        ))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let mut rows = rows
            .into_iter()
            .map(
                |(v, name, label, sku, unit, sellable, damaged, threshold, last, shelf, look)| {
                    let sellable = Quantity::from_milli(sellable);
                    let threshold = threshold.map(Quantity::from_milli);
                    Ok(StockRow {
                        look: crate::look::look(&name, look.as_deref())?,
                        variant_id: v.parse().map_err(q)?,
                        name,
                        label,
                        sku,
                        shelf,
                        unit: Unit::from_code(&unit)
                            .ok_or_else(|| QueryError(format!("unknown unit {unit:?}")))?,
                        sellable,
                        damaged: Quantity::from_milli(damaged),
                        low_stock_threshold: threshold,
                        status: StockStatus::of(sellable, threshold),
                        last_movement_at: last.map(Timestamp::from_millis),
                    })
                },
            )
            .collect::<Result<Vec<_>, QueryError>>()?;
        // Here, not in the database: it would carry all of every row through its sorting.
        rows.sort_by_cached_key(|r| (r.name.to_ascii_lowercase(), r.label.clone()));
        Ok(rows)
    }

    async fn vat(&self, from: BusinessDate, to: BusinessDate) -> Result<VatReport, QueryError> {
        let r = self.db().readers();
        let (from_day, to_day) = (from.to_string(), to.to_string());
        let mut rows: BTreeMap<(std::cmp::Reverse<u32>, String), VatRow> = BTreeMap::new();
        fn at(
            rows: &mut BTreeMap<(std::cmp::Reverse<u32>, String), VatRow>,
            rate: u32,
            name: String,
        ) -> &mut VatRow {
            rows.entry((std::cmp::Reverse(rate), name.clone()))
                .or_insert_with(|| VatRow {
                    name,
                    rate_ppm: rate,
                    taxable: Money::ZERO,
                    tax: Money::ZERO,
                    refunded_taxable: Money::ZERO,
                    refunded_tax: Money::ZERO,
                })
        }
        let plus = |a: Money, b: Money| a.checked_add(b).map_err(q);
        let sold: Vec<(i64, String, i64, i64)> = sqlx::query_as(
            "SELECT json_extract(t.value, '$.rate'), json_extract(t.value, '$.name'),
                    sum(json_extract(t.value, '$.taxable')), sum(json_extract(t.value, '$.tax'))
               FROM sales s, json_each(s.tax_breakdown_json) t
              WHERE s.mode = 'live' AND s.business_date BETWEEN ? AND ? GROUP BY 1, 2",
        )
        .bind(&from_day)
        .bind(&to_day)
        .fetch_all(r)
        .await
        .map_err(q)?;
        for (rate, name, taxable, tax) in sold {
            let row = at(&mut rows, u32::try_from(rate).map_err(q)?, name);
            row.taxable = Money::from_minor(taxable);
            row.tax = Money::from_minor(tax);
        }
        let (taxable, untaxed): (i64, i64) = sqlx::query_as(
            "SELECT coalesce(sum(CASE WHEN l.tax_lines_json <> '[]' THEN l.total_minor - l.tax_minor END), 0),
                    coalesce(sum(CASE WHEN l.tax_lines_json = '[]' THEN l.total_minor END), 0)
               FROM sales s JOIN sale_lines l ON l.sale_id = s.sale_id
              WHERE s.mode = 'live' AND s.business_date BETWEEN ? AND ?",
        )
        .bind(&from_day)
        .bind(&to_day)
        .fetch_one(r)
        .await
        .map_err(q)?;
        // A return keeps its tax in one sum; the line it was sold on says which rates that was.
        let back: Vec<(i64, i64, String)> = sqlx::query_as(
            "SELECT rl.refund_minor, rl.tax_minor, l.tax_lines_json
               FROM returns x JOIN sales s ON s.sale_id = x.original_sale_id
               JOIN return_lines rl ON rl.return_id = x.return_id
               JOIN sale_lines l ON l.sale_line_id = rl.original_sale_line_id
              WHERE s.mode = 'live' AND x.business_date BETWEEN ? AND ?",
        )
        .bind(&from_day)
        .bind(&to_day)
        .fetch_all(r)
        .await
        .map_err(q)?;
        let (mut refunded_taxable, mut refunded_untaxed) = (Money::ZERO, Money::ZERO);
        for (refund, tax, lines) in back {
            let (refund, tax) = (Money::from_minor(refund), Money::from_minor(tax));
            let lines: Vec<TaxLine> = serde_json::from_str(&lines).map_err(q)?;
            if lines.is_empty() {
                refunded_untaxed = plus(refunded_untaxed, refund)?;
                continue;
            }
            let weights: Vec<Money> = lines.iter().map(|l| l.tax).collect();
            // Zero-rated: there is nothing to share out.
            let shares = if tax.is_zero() {
                vec![Money::ZERO; lines.len()]
            } else {
                pos_domain::allocate(tax, &weights).map_err(q)?
            };
            let net = refund.checked_sub(tax).map_err(q)?;
            refunded_taxable = plus(refunded_taxable, net)?;
            for (line, share) in lines.into_iter().zip(shares) {
                let row = at(&mut rows, line.rate.ppm(), line.name);
                row.refunded_taxable = plus(row.refunded_taxable, net)?;
                row.refunded_tax = plus(row.refunded_tax, share)?;
            }
        }
        let (timezone, exponent): (String, i64) =
            sqlx::query_as("SELECT timezone, currency_exponent FROM businesses LIMIT 1")
                .fetch_one(r)
                .await
                .map_err(q)?;
        let registered: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM business_settings WHERE key = 'tax.registered'")
                .fetch_optional(r)
                .await
                .map_err(q)?;
        Ok(VatReport {
            rows: rows.into_values().collect(),
            taxable: Money::from_minor(taxable),
            refunded_taxable,
            untaxed: Money::from_minor(untaxed),
            refunded_untaxed,
            invoices: tax_invoices(self, (from, to), &timezone).await?,
            registered: registered.as_deref().map(str::trim) != Some("false"),
            currency_exponent: u8::try_from(exponent).map_err(q)?,
        })
    }

    async fn selling(&self, today: BusinessDate, days: u32) -> Result<Vec<SellingRow>, QueryError> {
        type Row = (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            Option<i64>,
            Option<i64>,
            i64,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let first = today.days_before(days.saturating_sub(1));
        // Practice sales are no reason to buy anything. Sales of the shop's other tills arrive as
        // movements alone, and count.
        let rows: Vec<Row> = sqlx::query_as(concat!(
            "WITH sold AS (
               SELECT m.variant_id, min(m.business_date) AS day,
                      sum(CASE WHEN m.movement_type IN ('sale', 'return_restock', 'return_damaged')
                               THEN -m.quantity_delta_milli ELSE 0 END) AS milli
                 FROM stock_movements m INDEXED BY ix_movements_day
                WHERE m.business_date BETWEEN ?1 AND ?2
                  AND NOT EXISTS (SELECT 1 FROM sales s WHERE m.source_type = 'sale' AND s.sale_id = m.source_id
                                     AND s.mode <> 'live')
                  AND NOT EXISTS (SELECT 1 FROM returns r JOIN sales s ON s.sale_id = r.original_sale_id
                                   WHERE m.source_type = 'return' AND r.return_id = m.source_id AND s.mode <> 'live')
                GROUP BY m.variant_id),
             paid AS (
               SELECT variant_id, unit_cost_minor, row_number() OVER (PARTITION BY variant_id ORDER BY occurred_at DESC) AS n
                 FROM stock_movements WHERE source_type = 'inventory_document' AND movement_type = 'receipt'
                  AND unit_cost_minor IS NOT NULL),
             came AS (
               SELECT m.variant_id, d.supplier_name,
                      row_number() OVER (PARTITION BY m.variant_id ORDER BY d.occurred_at DESC) AS n
                 FROM inventory_documents d JOIN stock_movements m
                   ON m.source_type = 'inventory_document' AND m.source_id = d.document_id
                WHERE d.doc_type = 'receipt' AND d.supplier_name IS NOT NULL AND d.supplier_name <> '')
             SELECT v.variant_id, p.name, v.label, v.sku, v.shelf, p.unit_code,
                    coalesce(paid.unit_cost_minor, v.cost_minor), v.low_stock_threshold_milli,
                    coalesce((SELECT sum(on_hand_milli) FROM stock_balances b
                               WHERE b.variant_id = v.variant_id AND b.bucket = 'sellable'), 0),
                    coalesce(sold.milli, 0),
                    -- Its first day, where it is one of these: the index alone says whether it was here before.
                    CASE WHEN EXISTS (SELECT 1 FROM locations l JOIN stock_movements m
                                        ON m.variant_id = v.variant_id AND m.location_id = l.location_id
                                       WHERE m.occurred_at < ?3) THEN NULL ELSE sold.day END,
                    came.supplier_name, ",
            crate::look::look_column!(),
            " FROM product_variants v CROSS JOIN products p ON p.product_id = v.product_id
               LEFT JOIN sold ON sold.variant_id = v.variant_id
               LEFT JOIN paid ON paid.variant_id = v.variant_id AND paid.n = 1
               LEFT JOIN came ON came.variant_id = v.variant_id AND came.n = 1
              WHERE v.track_stock = 1 AND v.status = 'active' AND p.status = 'active'
                AND (sold.milli > 0 OR v.low_stock_threshold_milli IS NOT NULL)",
        ))
        .bind(first.to_string())
        .bind(today.to_string())
        // The first day is over everywhere: a new item is off by a day at most.
        .bind(first.began_utc().as_millis() + 24 * 60 * 60 * 1000)
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter()
            .map(
                |(id, name, label, sku, shelf, unit, cost, low, on_hand, sold, since, supplier, look)| {
                    // Counted from its first day in the shop, where that is later.
                    let since = since
                        .map(|d| d.parse::<BusinessDate>().map_err(q))
                        .transpose()?
                        .map_or(first, |d| d.max(first));
                    let over = (today.as_naive() - since.as_naive()).num_days() + 1;
                    Ok(SellingRow {
                        look: crate::look::look(&name, look.as_deref())?,
                        variant_id: id.parse().map_err(q)?,
                        name,
                        label,
                        sku,
                        shelf,
                        unit: Unit::from_code(&unit)
                            .ok_or_else(|| QueryError(format!("unknown unit {unit:?}")))?,
                        supplier,
                        cost: cost.map(Money::from_minor),
                        selling: Selling {
                            on_hand: Quantity::from_milli(on_hand),
                            sold: Quantity::from_milli(sold),
                            days: u32::try_from(over).unwrap_or(1).clamp(1, days.max(1)),
                            low_at: low.map(Quantity::from_milli),
                        },
                    })
                },
            )
            .collect()
    }

    async fn report_settings(&self) -> Result<(bool, u8), QueryError> {
        let (inclusive, exponent): (bool, i64) =
            sqlx::query_as("SELECT prices_include_tax, currency_exponent FROM businesses LIMIT 1")
                .fetch_one(self.db().readers())
                .await
                .map_err(q)?;
        Ok((inclusive, u8::try_from(exponent).map_err(q)?))
    }
}
