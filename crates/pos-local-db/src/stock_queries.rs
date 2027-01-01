//! Stock reads for selling (E11-T04): the negative-stock policy and on-hand balances.

use crate::SqliteStore;
use pos_application::queries::{QueryError, StockQueries};
use pos_domain::inventory::NegativeStockPolicy;
use pos_domain::{LocationId, Quantity, VariantId};
use std::collections::BTreeMap;

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

#[async_trait::async_trait]
impl StockQueries for SqliteStore {
    async fn negative_stock_policy(&self) -> Result<NegativeStockPolicy, QueryError> {
        let v: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM business_settings WHERE key = 'inventory.allow_negative' LIMIT 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        Ok(match v.as_deref().map(str::trim) {
            Some("false") => NegativeStockPolicy::Block,
            // Missing or true: the default (PRD INV-008) sells and flags.
            _ => NegativeStockPolicy::AllowAndFlag,
        })
    }

    async fn on_hand(
        &self,
        location: LocationId,
        variants: &[VariantId],
    ) -> Result<BTreeMap<VariantId, Quantity>, QueryError> {
        self.bucket_on_hand(location, variants, "sellable").await
    }

    async fn suppliers(&self, limit: u32) -> Result<Vec<String>, QueryError> {
        sqlx::query_scalar(
            "SELECT supplier_name FROM inventory_documents
             WHERE doc_type = 'receipt' AND supplier_name IS NOT NULL AND supplier_name <> ''
             GROUP BY supplier_name COLLATE NOCASE ORDER BY max(occurred_at) DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(self.db().readers())
        .await
        .map_err(q)
    }

    async fn stock_history(
        &self,
        variant: VariantId,
        limit: u32,
    ) -> Result<Vec<pos_application::records::StockHistoryRow>, QueryError> {
        type Row = (
            String,
            i64,
            String,
            String,
            i64,
            String,
            String,
            Option<String>,
            String,
            String,
        );
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT m.movement_id, m.occurred_at, m.movement_type, m.bucket, m.quantity_delta_milli, m.source_type,
               m.source_id,
               CASE m.source_type
                 WHEN 'sale' THEN (SELECT receipt_number FROM sales WHERE sale_id = m.source_id)
                 WHEN 'return' THEN (SELECT return_number FROM returns WHERE return_id = m.source_id)
                 ELSE (SELECT document_no FROM inventory_documents WHERE document_id = m.source_id) END,
               coalesce(u.display_name, ''), b.timezone
             FROM stock_movements m
             JOIN businesses b ON b.business_id = m.business_id
             LEFT JOIN staff_users u ON u.user_id = m.actor_user_id
             WHERE m.variant_id = ?
             ORDER BY m.occurred_at DESC, m.rowid DESC LIMIT ?",
        )
        .bind(variant.to_string())
        .bind(i64::from(limit))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter()
            .map(
                |(id, at, kind, bucket, delta, source_type, source_id, number, actor, zone)| {
                    Ok(pos_application::records::StockHistoryRow {
                        movement_id: id.parse().map_err(q)?,
                        occurred_at: pos_domain::Timestamp::from_millis(at),
                        local_time: pos_domain::time::local_date_time(
                            pos_domain::Timestamp::from_millis(at),
                            &zone,
                        )
                        .unwrap_or_default(),
                        movement_type: kind,
                        bucket,
                        delta: Quantity::from_milli(delta),
                        source_type,
                        source_id,
                        source_number: number.unwrap_or_default(),
                        actor_name: actor,
                    })
                },
            )
            .collect()
    }

    async fn stock_document(
        &self,
        document: pos_domain::InventoryDocumentId,
    ) -> Result<Option<pos_application::records::StockDocumentView>, QueryError> {
        type Head = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            String,
            Option<String>,
            String,
        );
        let head: Option<Head> = sqlx::query_as(
            "SELECT d.document_no, d.doc_type, d.reason_code, d.supplier_name, d.reference, d.note, d.occurred_at,
               coalesce(u.display_name, ''), a.display_name, b.timezone
             FROM inventory_documents d
             JOIN businesses b ON b.business_id = d.business_id
             LEFT JOIN staff_users u ON u.user_id = d.actor_user_id
             LEFT JOIN staff_users a ON a.user_id = d.approver_user_id
             WHERE d.document_id = ?",
        )
        .bind(document.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        let Some((no, doc_type, reason, supplier, reference, note, at, actor, approver, zone)) = head else {
            return Ok(None);
        };
        type Line = (
            String,
            String,
            String,
            Option<String>,
            String,
            String,
            i64,
            Option<i64>,
            Option<String>,
        );
        let lines: Vec<Line> = sqlx::query_as(concat!(
            "SELECT m.variant_id, p.name, v.label, v.sku, m.movement_type, m.bucket, m.quantity_delta_milli, m.unit_cost_minor, ",
            crate::look::look_column!(),
            " FROM stock_movements m
             JOIN product_variants v ON v.variant_id = m.variant_id
             JOIN products p ON p.product_id = v.product_id
             WHERE m.source_type = 'inventory_document' AND m.source_id = ?
             ORDER BY m.rowid",
        ))
        .bind(document.to_string())
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let lines = lines
            .into_iter()
            .map(|(v, name, label, sku, kind, bucket, delta, cost, look)| {
                Ok(pos_application::records::StockDocumentLine {
                    look: crate::look::look(&name, look.as_deref())?,
                    variant_id: v.parse().map_err(q)?,
                    name: if label.is_empty() {
                        name
                    } else {
                        format!("{name} · {label}")
                    },
                    sku,
                    movement_type: kind,
                    bucket,
                    delta: Quantity::from_milli(delta),
                    unit_cost: cost.map(pos_domain::Money::from_minor),
                })
            })
            .collect::<Result<_, QueryError>>()?;
        Ok(Some(pos_application::records::StockDocumentView {
            document_id: document,
            document_no: no,
            doc_type,
            reason,
            supplier_name: supplier,
            reference,
            note,
            local_time: pos_domain::time::local_date_time(pos_domain::Timestamp::from_millis(at), &zone)
                .unwrap_or_default(),
            actor_name: actor,
            approver_name: approver,
            lines,
        }))
    }

    async fn stock_drift(&self) -> Result<Vec<pos_application::records::StockDrift>, QueryError> {
        type Row = (
            String,
            String,
            String,
            i64,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows: Vec<Row> = sqlx::query_as(
            "WITH m AS (SELECT location_id, variant_id, bucket, sum(quantity_delta_milli) AS q
                        FROM stock_movements GROUP BY location_id, variant_id, bucket),
                  d AS (SELECT coalesce(m.location_id, b.location_id) AS location_id,
                               coalesce(m.variant_id, b.variant_id) AS variant_id,
                               coalesce(m.bucket, b.bucket) AS bucket,
                               coalesce(b.on_hand_milli, 0) AS recorded, coalesce(m.q, 0) AS computed
                        FROM m FULL OUTER JOIN stock_balances b
                          ON b.location_id = m.location_id AND b.variant_id = m.variant_id
                         AND b.bucket = m.bucket
                        WHERE coalesce(b.on_hand_milli, 0) <> coalesce(m.q, 0))
             SELECT d.location_id, d.variant_id, d.bucket, d.recorded, d.computed,
                    p.name, v.label, v.sku, l.name
             FROM d
             LEFT JOIN product_variants v ON v.variant_id = d.variant_id
             LEFT JOIN products p ON p.product_id = v.product_id
             LEFT JOIN locations l ON l.location_id = d.location_id
             ORDER BY p.name, v.label, d.variant_id, l.name, d.location_id, d.bucket DESC",
        )
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter()
            .map(|(l, v, bucket, recorded, sum, name, label, sku, location)| {
                let name = name.unwrap_or_default();
                let item_name = match label.as_deref() {
                    Some(label) if !label.is_empty() => format!("{name} {label}"),
                    _ => name,
                };
                Ok(pos_application::records::StockDrift {
                    location_id: l.parse().map_err(q)?,
                    variant_id: v.parse().map_err(q)?,
                    bucket,
                    recorded: Quantity::from_milli(recorded),
                    from_movements: Quantity::from_milli(sum),
                    item_name,
                    sku: sku.filter(|s| !s.is_empty()),
                    location_name: location.unwrap_or_default(),
                })
            })
            .collect()
    }

    async fn damaged_on_hand(
        &self,
        location: LocationId,
        variants: &[VariantId],
    ) -> Result<BTreeMap<VariantId, Quantity>, QueryError> {
        self.bucket_on_hand(location, variants, "damaged").await
    }
}

impl SqliteStore {
    async fn bucket_on_hand(
        &self,
        location: LocationId,
        variants: &[VariantId],
        bucket: &'static str,
    ) -> Result<BTreeMap<VariantId, Quantity>, QueryError> {
        let mut out = BTreeMap::new();
        if variants.is_empty() {
            return Ok(out);
        }
        let mut b =
            sqlx::QueryBuilder::new("SELECT variant_id, on_hand_milli FROM stock_balances WHERE bucket = ");
        b.push_bind(bucket).push(" AND location_id = ");
        b.push_bind(location.to_string()).push(" AND variant_id IN (");
        let mut list = b.separated(", ");
        for v in variants {
            list.push_bind(v.to_string());
        }
        b.push(")");
        let rows: Vec<(String, i64)> = b
            .build_query_as()
            .fetch_all(self.db().readers())
            .await
            .map_err(q)?;
        for (v, milli) in rows {
            out.insert(v.parse().map_err(q)?, Quantity::from_milli(milli));
        }
        Ok(out)
    }
}

/// What the startup stock check found (E11-T06).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupStockCheck {
    /// `quick_check` passed and every balance equals its movements.
    Healthy,
    /// This many balances differ from their movements (rebuild from diagnostics).
    Drift(usize),
    /// `quick_check` reported a problem: the stock check was not run.
    IntegrityProblem(String),
    /// The budget ran out before the check finished; it is left for later.
    Deferred,
}

impl SqliteStore {
    /// At startup: `PRAGMA quick_check`, then the stock verify, within `budget`.
    pub async fn startup_stock_check(
        &self,
        budget: std::time::Duration,
    ) -> Result<StartupStockCheck, QueryError> {
        // The budget is checked before each step as well as by the timeout: tokio polls the
        // check before looking at its deadline, and its timer rounds deadlines up to its tick
        // (about 15.6 ms on Windows), so fast steps could otherwise run past a spent budget.
        let start = std::time::Instant::now();
        let spent = || start.elapsed() >= budget;
        let check = async {
            if spent() {
                return Ok(StartupStockCheck::Deferred);
            }
            let quick: String = sqlx::query_scalar("PRAGMA quick_check")
                .fetch_one(self.db().readers())
                .await
                .map_err(q)?;
            if quick != "ok" {
                return Ok(StartupStockCheck::IntegrityProblem(quick));
            }
            if spent() {
                return Ok(StartupStockCheck::Deferred);
            }
            let drift = self.stock_drift().await?;
            Ok(if drift.is_empty() {
                StartupStockCheck::Healthy
            } else {
                StartupStockCheck::Drift(drift.len())
            })
        };
        match tokio::time::timeout(budget, check).await {
            Ok(result) => result,
            Err(_) => Ok(StartupStockCheck::Deferred),
        }
    }
}
