//! What price labels say (CAT-014).

use crate::SqliteStore;
use crate::look::{look, look_column};
use pos_application::labels::{LabelItem, LabelQueries};
use pos_application::queries::QueryError;
use pos_domain::catalog::Unit;
use pos_domain::{Money, VariantId};
use std::collections::HashMap;

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

type Row = (
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    i64,
    String,
    Option<String>,
    Option<String>,
);

/// `FROM` everything sold today, with its first barcode that means one of it.
const ITEMS: &str = concat!(
    "SELECT p.product_id, v.variant_id, p.name, p.other_name, v.label, v.sku, v.price_minor, p.unit_code,
        (SELECT b.value_normalized FROM product_barcodes b
          WHERE b.variant_id = v.variant_id AND b.status = 'active' AND b.qualifier <> 'pack'
          ORDER BY b.qualifier = 'primary' DESC, b.created_at, b.barcode_id LIMIT 1), ",
    look_column!(),
    " FROM product_variants v JOIN products p USING (product_id)
      WHERE v.status = 'active' AND p.status = 'active'"
);

fn item(r: Row) -> Result<LabelItem, QueryError> {
    Ok(LabelItem {
        product_id: r.0.parse().map_err(q)?,
        variant_id: r.1.parse().map_err(q)?,
        look: look(&r.2, r.9.as_deref())?,
        name: r.2,
        other_name: r.3,
        label: r.4,
        sku: r.5,
        price: Money::from_minor(r.6),
        unit: Unit::from_code(&r.7).ok_or_else(|| QueryError(format!("unknown unit {:?}", r.7)))?,
        barcode: r.8,
    })
}

#[async_trait::async_trait]
impl LabelQueries for SqliteStore {
    async fn label_items(&self, variants: &[VariantId]) -> Result<Vec<LabelItem>, QueryError> {
        let mut found: HashMap<VariantId, LabelItem> = HashMap::with_capacity(variants.len());
        for some in variants.chunks(10_000) {
            let mut b = sqlx::QueryBuilder::new(ITEMS);
            b.push(" AND v.variant_id IN (");
            let mut list = b.separated(", ");
            for v in some {
                list.push_bind(v.to_string());
            }
            b.push(")");
            let rows: Vec<Row> = b
                .build_query_as()
                .fetch_all(self.db().readers())
                .await
                .map_err(q)?;
            for row in rows {
                let item = item(row)?;
                found.insert(item.variant_id, item);
            }
        }
        Ok(variants.iter().filter_map(|v| found.remove(v)).collect())
    }

    async fn without_barcode(&self, limit: u32) -> Result<Vec<LabelItem>, QueryError> {
        let rows: Vec<Row> = sqlx::query_as(&format!(
            "{ITEMS} AND p.product_type <> 'service'
               AND NOT EXISTS (SELECT 1 FROM product_barcodes b WHERE b.variant_id = v.variant_id
                                AND b.status = 'active' AND b.qualifier <> 'pack')
             ORDER BY p.name COLLATE NOCASE, p.product_id, v.is_default DESC, v.sort_order LIMIT ?"
        ))
        .bind(i64::from(limit))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(item).collect()
    }

    async fn last_own_barcode(&self, range: &str) -> Result<Option<String>, QueryError> {
        // `:` comes after `9`: everything that begins with the range.
        sqlx::query_scalar(
            "SELECT max(value_normalized) FROM product_barcodes
              WHERE value_normalized >= ?1 AND value_normalized < ?1 || ':' AND length(value_normalized) = 13",
        )
        .bind(range)
        .fetch_one(self.db().readers())
        .await
        .map_err(q)
    }
}
