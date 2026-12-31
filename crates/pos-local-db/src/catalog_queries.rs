//! Catalogue reads (E06-T04): full aggregates, owner checks, code lookup and FTS search.

use crate::SqliteStore;
use crate::look::{look, look_column};
use pos_application::queries::{
    CatalogHit, CatalogQueries, MatchedBy, ProductFilter, ProductPage, ProductRow, ProductStatusFilter,
    QueryError, Shelf, ShelfCategory, ShelfPage, ShelfProduct, TaxCategorySummary,
};
use pos_domain::catalog::{
    Barcode, BarcodeQualifier, Chosen, Glyph, Look, Product, ProductType, Symbology, Tint, Unit, Variant,
    normalize_barcode, spelling,
};
use pos_domain::{Money, ProductId, Quantity};
use std::collections::BTreeMap;

/// `FROM` an active, stock-tracked variant `lv` of product `p`, with its sellable balance `lb`
/// (no balance row yet means nothing on hand).
macro_rules! tracked_variants_with_stock {
    () => {
        "FROM product_variants lv LEFT JOIN stock_balances lb
           ON lb.variant_id = lv.variant_id AND lb.bucket = 'sellable'
         WHERE lv.product_id = p.product_id AND lv.status = 'active' AND lv.track_stock = 1"
    };
}
macro_rules! sellable {
    () => {
        "coalesce(lb.on_hand_milli, 0)"
    };
}
/// The stock report's rule (`StockStatus::of`): low when at or below a set threshold.
macro_rules! at_or_below_threshold {
    () => {
        "(lv.low_stock_threshold_milli IS NOT NULL AND coalesce(lb.on_hand_milli, 0) <= lv.low_stock_threshold_milli)"
    };
}

/// `arranged`: the places a manager gave the quick items (`catalog.quick_order`).
const QUICK_ORDER_SQL: &str = "arranged AS MATERIALIZED (
    SELECT j.value AS product_id, min(j.key) AS place
      FROM business_settings s, json_each(s.value_json) j
     WHERE s.key = 'catalog.quick_order' GROUP BY j.value)";

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

fn corrupt(what: &str, value: &str) -> QueryError {
    QueryError(format!("unexpected {what} {value:?} in catalogue"))
}

type HitRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    i64,
    String,
    bool,
    i64,
    Option<String>,
    Option<String>,
);

const HIT_COLUMNS: &str = concat!(
    "p.product_id, v.variant_id, p.name, v.label, v.sku, v.price_minor, p.unit_code, v.track_stock, v.scan_qty_milli, v.shelf, ",
    look_column!()
);

fn hit(r: HitRow, matched_by: MatchedBy, scan_qty: Option<i64>) -> Result<CatalogHit, QueryError> {
    Ok(CatalogHit {
        look: look(&r.2, r.10.as_deref())?,
        product_id: r.0.parse().map_err(q)?,
        variant_id: r.1.parse().map_err(q)?,
        name: r.2,
        label: r.3,
        sku: r.4,
        price: Money::from_minor(r.5),
        unit: Unit::from_code(&r.6).ok_or_else(|| corrupt("unit", &r.6))?,
        track_stock: r.7,
        scan_qty: Quantity::from_milli(scan_qty.unwrap_or(r.8)),
        shelf: r.9,
        matched_by,
    })
}

/// The words of what was typed. Only letters and digits, so input can never inject FTS syntax.
fn typed_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(8)
        .map(str::to_lowercase)
        .collect()
}

/// FTS5 query from free text: each word is the beginning of one, and all have to be there.
fn fts_query(text: &str) -> Option<String> {
    let terms: Vec<String> = typed_words(text).iter().map(|t| format!("\"{t}\"*")).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// Words one typed word may have meant: as many as anybody reads.
const MEANT: usize = 5;

impl SqliteStore {
    /// The query for what was nearly typed (CAT-012), or `None` where no word is near. Words the
    /// catalogue has stay as they are. Numbers do too: the nearest number is another thing.
    async fn forgiving_query(&self, text: &str) -> Result<Option<String>, QueryError> {
        let typed = typed_words(text);
        // Digits come before letters: every barcode and number of the shop is passed over at once.
        let words: Vec<String> =
            sqlx::query_scalar("SELECT term FROM product_search_words WHERE term >= 'a'")
                .fetch_all(self.db().readers())
                .await
                .map_err(q)?;
        let mut terms = Vec::with_capacity(typed.len());
        let mut changed = false;
        for word in &typed {
            if word.chars().any(|c| c.is_ascii_digit()) || words.iter().any(|w| w.starts_with(word.as_str()))
            {
                terms.push(format!("\"{word}\"*"));
                continue;
            }
            let near = spelling::nearest(word, words.iter().map(String::as_str), MEANT);
            if near.is_empty() {
                return Ok(None);
            }
            changed = true;
            let any: Vec<String> = near.iter().map(|w| format!("\"{w}\"")).collect();
            terms.push(format!("({})", any.join(" OR ")));
        }
        Ok(changed.then(|| terms.join(" AND ")))
    }

    async fn matching(
        &self,
        fts: &str,
        typed: &str,
        limit: u32,
        by: MatchedBy,
    ) -> Result<Vec<CatalogHit>, QueryError> {
        let rows: Vec<HitRow> = sqlx::query_as(&format!(
            "SELECT {HIT_COLUMNS} FROM product_search s
             JOIN product_variants v ON v.variant_id = s.variant_id JOIN products p USING (product_id)
             WHERE product_search MATCH ? AND v.status = 'active' AND p.status = 'active'
             ORDER BY (lower(v.sku) = lower(?)) DESC, bm25(product_search) LIMIT ?"
        ))
        .bind(fts)
        .bind(typed.trim())
        .bind(i64::from(limit.clamp(1, 200)))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(|row| hit(row, by, None)).collect()
    }
}

#[async_trait::async_trait]
impl CatalogQueries for SqliteStore {
    async fn new_product_defaults(&self) -> Result<pos_application::queries::NewProductDefaults, QueryError> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT key, value_json FROM business_settings
             WHERE key IN ('catalog.default_unit', 'catalog.default_track_stock')",
        )
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let mut out = pos_application::queries::NewProductDefaults::default();
        for (key, value) in rows {
            match key.as_str() {
                "catalog.default_unit" => {
                    // Stored as JSON (`"kg"`); an unknown code keeps the default.
                    if let Some(u) = serde_json::from_str::<String>(&value)
                        .ok()
                        .and_then(|c| pos_domain::catalog::Unit::from_code(&c))
                    {
                        out.unit = u;
                    }
                }
                _ => out.track_stock = value.trim() != "false",
            }
        }
        Ok(out)
    }

    async fn product(&self, id: ProductId) -> Result<Option<Product>, QueryError> {
        let r = self.db().readers();
        type Row = (
            String,
            Option<String>,
            Option<String>,
            String,
            String,
            String,
            bool,
            String,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let row: Option<Row> = sqlx::query_as(
            "SELECT name, description, category_id, product_type, unit_code, tax_category_id, quick_select, status, version,
               icon, colour, other_name
             FROM products WHERE product_id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(r)
        .await
        .map_err(q)?;
        let Some((
            name,
            description,
            category,
            ptype,
            unit,
            tax,
            quick,
            status,
            version,
            icon,
            colour,
            other_name,
        )) = row
        else {
            return Ok(None);
        };
        type VariantRow = (
            String,
            bool,
            Option<String>,
            String,
            i64,
            Option<i64>,
            bool,
            Option<i64>,
            i64,
            String,
            Option<i64>,
            Option<String>,
        );
        let vrows: Vec<VariantRow> = sqlx::query_as(
            "SELECT variant_id, is_default, sku, options_json, price_minor, cost_minor, track_stock,
                    low_stock_threshold_milli, scan_qty_milli, status, wholesale_price_minor, shelf
             FROM product_variants WHERE product_id = ? ORDER BY is_default DESC, sort_order",
        )
        .bind(id.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        let brows: Vec<(String, String, String, String, String, String, i64, String)> = sqlx::query_as(
            "SELECT b.barcode_id, b.variant_id, b.value_normalized, b.value_raw, b.symbology, b.qualifier, b.pack_qty_milli, b.status
             FROM product_barcodes b JOIN product_variants v USING (variant_id) WHERE v.product_id = ? ORDER BY b.created_at, b.barcode_id",
        )
        .bind(id.to_string())
        .fetch_all(r)
        .await
        .map_err(q)?;
        let mut variants = Vec::with_capacity(vrows.len());
        for (vid, is_default, sku, options, price, cost, track, low, scan, vstatus, wholesale, shelf) in vrows
        {
            let options: BTreeMap<String, String> = serde_json::from_str(&options).map_err(q)?;
            let barcodes = brows
                .iter()
                .filter(|b| b.1 == vid && b.7 == "active")
                .map(|b| {
                    Ok(Barcode {
                        id: b.0.parse().map_err(q)?,
                        value: b.2.clone(),
                        raw: b.3.clone(),
                        symbology: Symbology::from_code(&b.4).ok_or_else(|| corrupt("symbology", &b.4))?,
                        qualifier: BarcodeQualifier::from_code(&b.5)
                            .ok_or_else(|| corrupt("qualifier", &b.5))?,
                        pack_qty: Quantity::from_milli(b.6),
                    })
                })
                .collect::<Result<Vec<_>, QueryError>>()?;
            variants.push(Variant {
                id: vid.parse().map_err(q)?,
                is_default,
                sku,
                options,
                price: Money::from_minor(price),
                wholesale_price: wholesale.map(Money::from_minor),
                cost: cost.map(Money::from_minor),
                track_stock: track,
                low_stock_threshold: low.map(Quantity::from_milli),
                scan_qty: Quantity::from_milli(scan),
                shelf,
                barcodes,
                archived: vstatus != "active",
            });
        }
        Ok(Some(Product {
            id,
            name,
            other_name,
            description,
            category_id: category.map(|c| c.parse()).transpose().map_err(q)?,
            product_type: ProductType::from_code(&ptype).ok_or_else(|| corrupt("product type", &ptype))?,
            unit: Unit::from_code(&unit).ok_or_else(|| corrupt("unit", &unit))?,
            tax_category_id: tax.parse().map_err(q)?,
            quick_select: quick,
            icon: icon.as_deref().and_then(Glyph::from_code),
            colour: colour.as_deref().and_then(Tint::from_code),
            archived: status != "active",
            variants,
            version: u64::try_from(version).map_err(q)?,
        }))
    }

    async fn barcode_owner(&self, value: &str) -> Result<Option<ProductId>, QueryError> {
        let row: Option<String> = sqlx::query_scalar(BARCODE_OWNER_SQL)
            .bind(value)
            .fetch_optional(self.db().readers())
            .await
            .map_err(q)?;
        row.map(|s| s.parse().map_err(q)).transpose()
    }

    async fn sku_owner(&self, sku: &str) -> Result<Option<ProductId>, QueryError> {
        let row: Option<String> = sqlx::query_scalar(SKU_OWNER_SQL)
            .bind(sku.trim())
            .fetch_optional(self.db().readers())
            .await
            .map_err(q)?;
        row.map(|s| s.parse().map_err(q)).transpose()
    }

    async fn lookup_barcodes(&self, values: &[String]) -> Result<Option<(usize, CatalogHit)>, QueryError> {
        for (i, value) in values.iter().enumerate() {
            if let Some(h) = self.barcode_hit(value).await? {
                return Ok(Some((i, h)));
            }
        }
        // Codabar: the shop registered `A40156B` but the scanner strips start/stop (or the
        // other way round, handled by the decoder). Only the not-found path pays for this
        // unindexed match, and only an unambiguous single product counts.
        if let Some(first) = values.first()
            && !first.is_empty()
            && first.len() <= 60
            && first
                .bytes()
                .all(|b| b.is_ascii_digit() || b"$:/.+-".contains(&b))
        {
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT b.value_normalized FROM product_barcodes b
                 WHERE b.status = 'active' AND b.value_normalized GLOB '[ABCD]' || ?1 || '[ABCD]' LIMIT 2",
            )
            .bind(first)
            .fetch_all(self.db().readers())
            .await
            .map_err(q)?;
            if let [only] = ids.as_slice()
                && let Some(h) = self.barcode_hit(only).await?
            {
                return Ok(Some((0, h)));
            }
        }
        Ok(None)
    }

    async fn lookup_code(&self, raw: &str) -> Result<Option<CatalogHit>, QueryError> {
        let r = self.db().readers();
        if let Ok(n) = normalize_barcode(raw, None)
            && let Some(h) = self.barcode_hit(&n.value).await?
        {
            return Ok(Some(h));
        }
        let row: Option<HitRow> = sqlx::query_as(&sku_hit_sql())
            .bind(raw.trim())
            .fetch_optional(r)
            .await
            .map_err(q)?;
        row.map(|row| hit(row, MatchedBy::Sku, None)).transpose()
    }

    async fn search(&self, query: &str, limit: u32) -> Result<Vec<CatalogHit>, QueryError> {
        let Some(fts) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let found = self.matching(&fts, query, limit, MatchedBy::Search).await?;
        if !found.is_empty() {
            return Ok(found);
        }
        match self.forgiving_query(query).await? {
            Some(fts) => self.matching(&fts, query, limit, MatchedBy::Similar).await,
            None => Ok(Vec::new()),
        }
    }

    async fn shelf(&self, on: Shelf, offset: u32, limit: u32) -> Result<ShelfPage, QueryError> {
        let r = self.db().readers();
        // `?1`: a category, with everything below it (three levels at most).
        const SELLS: &str = "p.status = 'active'
            AND EXISTS (SELECT 1 FROM product_variants v WHERE v.product_id = p.product_id AND v.status = 'active')";
        const WITHIN: &str = "p.category_id IN (
            SELECT g.category_id FROM categories g
              LEFT JOIN categories g1 ON g1.category_id = g.parent_id
             WHERE g.category_id = {top} OR g.parent_id = {top} OR g1.parent_id = {top})";
        let (only, category) = match on {
            Shelf::Quick => ("p.quick_select = 1 AND ?1 IS NULL".to_owned(), None),
            Shelf::All => ("?1 IS NULL".to_owned(), None),
            Shelf::Category(c) => (WITHIN.replace("{top}", "?1"), Some(c.to_string())),
        };
        let (all, quick): (i64, i64) = sqlx::query_as(&format!(
            "SELECT count(*), coalesce(sum(p.quick_select), 0) FROM products p WHERE {SELLS}"
        ))
        .fetch_one(r)
        .await
        .map_err(q)?;
        let within = WITHIN.replace("{top}", "c.category_id");
        type Row = (String, String, Option<String>, Option<String>, i64);
        let categories: Vec<Row> = sqlx::query_as(&format!(
            "SELECT * FROM (
               SELECT c.category_id, c.name, c.icon, c.colour,
                      (SELECT count(*) FROM products p WHERE {within} AND {SELLS}) AS n
                 FROM categories c
                WHERE c.parent_id IS NULL AND c.status = 'active'
                ORDER BY c.sort_order, c.name COLLATE NOCASE)
              WHERE n > 0"
        ))
        .fetch_all(r)
        .await
        .map_err(q)?;
        let total: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM products p WHERE {only} AND {SELLS}"
        ))
        .bind(&category)
        .fetch_one(r)
        .await
        .map_err(q)?;
        // Quick items stand where somebody put them; the rest by name.
        let place = if on == Shelf::Quick {
            "(SELECT a.place FROM arranged a WHERE a.product_id = p.product_id)"
        } else {
            "NULL"
        };
        let rows: Vec<HitRow> = sqlx::query_as(&format!(
            "WITH {QUICK_ORDER_SQL}, page AS (
               SELECT p.product_id, {place} AS place FROM products p WHERE {only} AND {SELLS}
                ORDER BY place IS NULL, place, p.name COLLATE NOCASE, p.product_id LIMIT ?2 OFFSET ?3)
             SELECT {HIT_COLUMNS} FROM page JOIN products p USING (product_id)
               JOIN product_variants v ON v.product_id = p.product_id AND v.status = 'active'
              ORDER BY page.place IS NULL, page.place, p.name COLLATE NOCASE, p.product_id, v.is_default DESC, v.sort_order, v.variant_id"
        ))
        .bind(&category)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_all(r)
        .await
        .map_err(q)?;
        let mut products: Vec<ShelfProduct> = Vec::new();
        for row in rows {
            let h = hit(row, MatchedBy::Search, None)?;
            match products.last_mut() {
                Some(last) if last.product_id == h.product_id => last.variants.push(h),
                _ => products.push(ShelfProduct {
                    product_id: h.product_id,
                    name: h.name.clone(),
                    look: h.look,
                    variants: vec![h],
                }),
            }
        }
        Ok(ShelfPage {
            categories: categories
                .into_iter()
                .map(|(id, name, icon, colour, count)| {
                    let chosen = Chosen {
                        icon: icon.as_deref().and_then(Glyph::from_code),
                        colour: colour.as_deref().and_then(Tint::from_code),
                    };
                    Ok(ShelfCategory {
                        category_id: id.parse().map_err(q)?,
                        look: Look::of(&name, ProductType::Stock, chosen, &[]),
                        name,
                        count: u32::try_from(count).unwrap_or(u32::MAX),
                    })
                })
                .collect::<Result<_, QueryError>>()?,
            quick: u32::try_from(quick).unwrap_or(u32::MAX),
            all: u32::try_from(all).unwrap_or(u32::MAX),
            total: u32::try_from(total).unwrap_or(u32::MAX),
            products,
        })
    }

    async fn quick_order(&self) -> Result<(Vec<ProductId>, u64), QueryError> {
        let r = self.db().readers();
        let version: Option<i64> = sqlx::query_scalar(
            "SELECT version FROM business_settings WHERE key = 'catalog.quick_order' LIMIT 1",
        )
        .fetch_optional(r)
        .await
        .map_err(q)?;
        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "WITH {QUICK_ORDER_SQL}
             SELECT p.product_id FROM products p LEFT JOIN arranged a ON a.product_id = p.product_id
              WHERE p.quick_select = 1 AND p.status = 'active'
              ORDER BY a.place IS NULL, a.place, p.name COLLATE NOCASE, p.product_id"
        ))
        .fetch_all(r)
        .await
        .map_err(q)?;
        Ok((
            ids.iter()
                .map(|id| id.parse().map_err(q))
                .collect::<Result<_, _>>()?,
            u64::try_from(version.unwrap_or(0)).map_err(q)?,
        ))
    }

    async fn product_photo(&self, id: ProductId) -> Result<Option<Vec<u8>>, QueryError> {
        sqlx::query_scalar("SELECT jpeg FROM product_photos WHERE product_id = ?")
            .bind(id.to_string())
            .fetch_optional(self.db().readers())
            .await
            .map_err(q)
    }

    async fn tax_categories(&self) -> Result<Vec<TaxCategorySummary>, QueryError> {
        let rows: Vec<(String, String, bool, Option<String>, Option<i64>)> = sqlx::query_as(
            "SELECT c.tax_category_id, c.name, c.is_default, r.name, r.rate_ppm
             FROM tax_categories c
             LEFT JOIN tax_category_rates cr ON cr.tax_category_id = c.tax_category_id
             LEFT JOIN tax_rates r ON r.tax_rate_id = cr.tax_rate_id AND r.status = 'active'
             WHERE c.status = 'active'
             ORDER BY c.is_default DESC, c.name COLLATE NOCASE, c.tax_category_id, r.name",
        )
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let mut out: Vec<TaxCategorySummary> = Vec::new();
        for (id, name, is_default, rate_name, rate) in rows {
            let id: pos_domain::TaxCategoryId = id.parse().map_err(q)?;
            if out.last().is_none_or(|c| c.tax_category_id != id) {
                out.push(TaxCategorySummary {
                    tax_category_id: id,
                    name,
                    is_default,
                    rates: Vec::new(),
                });
            }
            if let (Some(n), Some(r), Some(cat)) = (rate_name, rate, out.last_mut()) {
                let rate = pos_domain::RatePpm::new(u32::try_from(r).map_err(q)?).map_err(q)?;
                cat.rates.push((n, rate));
            }
        }
        Ok(out)
    }

    async fn list_products(
        &self,
        filter: &ProductFilter,
        offset: u32,
        limit: u32,
    ) -> Result<ProductPage, QueryError> {
        // Shared WHERE clause; every value is bound, never spliced in.
        fn filtered<'a>(
            b: &mut sqlx::QueryBuilder<'a, sqlx::Sqlite>,
            f: &'a ProductFilter,
            fts: Option<String>,
        ) {
            b.push(" WHERE 1 = 1");
            match f.status {
                ProductStatusFilter::Active => b.push(" AND p.status = 'active'"),
                ProductStatusFilter::Archived => b.push(" AND p.status = 'archived'"),
                ProductStatusFilter::All => b,
            };
            if let Some(c) = f.category_id {
                b.push(" AND p.category_id = ").push_bind(c.to_string());
            }
            if let Some(t) = f.track_stock {
                b.push(" AND EXISTS (SELECT 1 FROM product_variants tv WHERE tv.product_id = p.product_id AND tv.status = 'active' AND tv.track_stock = ")
                    .push_bind(t)
                    .push(")");
            }
            if f.low_stock {
                b.push(concat!(
                    " AND EXISTS (SELECT 1 ",
                    tracked_variants_with_stock!(),
                    " AND (",
                    sellable!(),
                    " < 0 OR ",
                    at_or_below_threshold!(),
                    "))"
                ));
            }
            if let Some(q) = fts {
                b.push(
                    " AND p.product_id IN (SELECT sv.product_id FROM product_search s
                       JOIN product_variants sv ON sv.variant_id = s.variant_id WHERE product_search MATCH ",
                )
                .push_bind(q)
                .push(")");
            }
        }
        let mut fts = if filter.query.trim().is_empty() {
            None
        } else {
            match fts_query(&filter.query) {
                Some(q) => Some(q),
                // Only punctuation: nothing can match.
                None => {
                    return Ok(ProductPage {
                        rows: Vec::new(),
                        total: 0,
                    });
                }
            }
        };

        let count = async |fts: Option<String>| -> Result<i64, QueryError> {
            let mut count = sqlx::QueryBuilder::new("SELECT count(*) FROM products p");
            filtered(&mut count, filter, fts);
            count
                .build_query_scalar()
                .fetch_one(self.db().readers())
                .await
                .map_err(q)
        };
        let mut total = count(fts.clone()).await?;
        if total == 0
            && fts.is_some()
            && let Some(near) = self.forgiving_query(&filter.query).await?
        {
            total = count(Some(near.clone())).await?;
            fts = Some(near);
        }

        // First which products, from the index of the names; what belongs to them is then read for one
        // page, not for all that come before it.
        let mut b = sqlx::QueryBuilder::new("WITH page AS MATERIALIZED (SELECT p.product_id FROM products p");
        filtered(&mut b, filter, fts);
        b.push(" ORDER BY p.name COLLATE NOCASE, p.product_id LIMIT ")
            .push_bind(i64::from(limit))
            .push(" OFFSET ")
            .push_bind(i64::from(offset))
            .push(") ");
        b.push(concat!(
            "SELECT p.product_id, p.name, p.status = 'archived', p.version, p.quick_select,
               (SELECT count(*) FROM product_variants v WHERE v.product_id = p.product_id AND v.status = 'active'),
               (SELECT v.sku FROM product_variants v WHERE v.product_id = p.product_id AND v.is_default = 1),
               (SELECT min(v.price_minor) FROM product_variants v WHERE v.product_id = p.product_id AND v.status = 'active'),
               (SELECT max(v.price_minor) FROM product_variants v WHERE v.product_id = p.product_id AND v.status = 'active'),
               (SELECT count(*) FROM product_barcodes bc JOIN product_variants v ON v.variant_id = bc.variant_id
                 WHERE v.product_id = p.product_id AND v.status = 'active' AND bc.status = 'active'),
               EXISTS (SELECT 1 FROM product_variants v WHERE v.product_id = p.product_id AND v.status = 'active' AND v.track_stock = 1),
               (SELECT coalesce(sum(b.on_hand_milli), 0) FROM stock_balances b JOIN product_variants v ON v.variant_id = b.variant_id
                 WHERE v.product_id = p.product_id AND v.status = 'active' AND v.track_stock = 1 AND b.bucket = 'sellable'),
               EXISTS (SELECT 1 FROM stock_balances b JOIN product_variants v ON v.variant_id = b.variant_id
                 WHERE v.product_id = p.product_id AND v.status = 'active' AND v.track_stock = 1 AND b.bucket = 'sellable'
                   AND b.on_hand_milli < 0),
               p.sync_status = 'conflict',
               EXISTS (SELECT 1 ",
            tracked_variants_with_stock!(),
            " AND ",
            sellable!(),
            " >= 0 AND ",
            at_or_below_threshold!(),
            "), ",
            look_column!(),
            " FROM page JOIN products p ON p.product_id = page.product_id
              ORDER BY p.name COLLATE NOCASE, p.product_id",
        ));
        type Row = (
            String,
            String,
            bool,
            i64,
            bool,
            i64,
            Option<String>,
            Option<i64>,
            Option<i64>,
            i64,
            bool,
            i64,
            bool,
            bool,
            bool,
            Option<String>,
        );
        let rows: Vec<Row> = b
            .build_query_as()
            .fetch_all(self.db().readers())
            .await
            .map_err(q)?;
        let rows = rows
            .into_iter()
            .map(
                |(
                    id,
                    name,
                    archived,
                    version,
                    quick,
                    variants,
                    sku,
                    min,
                    max,
                    barcodes,
                    track,
                    on_hand,
                    negative,
                    conflict,
                    low,
                    column,
                )| {
                    Ok(ProductRow {
                        look: look(&name, column.as_deref())?,
                        product_id: id.parse().map_err(q)?,
                        name,
                        archived,
                        version: u64::try_from(version).map_err(q)?,
                        variant_count: u32::try_from(variants).map_err(q)?,
                        sku,
                        price_min: Money::from_minor(min.unwrap_or(0)),
                        price_max: Money::from_minor(max.unwrap_or(0)),
                        barcode_count: u32::try_from(barcodes).map_err(q)?,
                        track_stock: track,
                        quick_select: quick,
                        on_hand: track.then(|| pos_domain::Quantity::from_milli(on_hand)),
                        negative_stock: negative,
                        low_stock: low,
                        sync_conflict: conflict,
                    })
                },
            )
            .collect::<Result<_, QueryError>>()?;
        Ok(ProductPage {
            rows,
            total: u32::try_from(total).map_err(q)?,
        })
    }
}

impl SqliteStore {
    /// The active product with this canonical barcode value, if any.
    async fn barcode_hit(&self, value: &str) -> Result<Option<CatalogHit>, QueryError> {
        type BarcodeHitRow = (
            String,
            String,
            String,
            String,
            Option<String>,
            i64,
            String,
            bool,
            i64,
            Option<String>,
            Option<String>,
            String,
            i64,
        );
        let row: Option<BarcodeHitRow> = sqlx::query_as(&barcode_hit_sql())
            .bind(value)
            .fetch_optional(self.db().readers())
            .await
            .map_err(q)?;
        row.map(|row| {
            let pack = (row.11 == "pack").then_some(row.12);
            let base = (
                row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9, row.10,
            );
            hit(base, MatchedBy::Barcode, pack)
        })
        .transpose()
    }
}

// The code lookups. Their unique indexes lead with `business_id` (ux_barcode_value,
// ux_variant_sku), so each query names the till's business: without it SQLite walks the whole
// index, about 6 ms per lookup at 100,000 barcodes, paid on every scan candidate and every
// product save. `queries_search_their_unique_index` keeps it that way.

const BARCODE_OWNER_SQL: &str =
    "SELECT v.product_id FROM product_barcodes b JOIN product_variants v USING (variant_id)
     WHERE b.business_id IN (SELECT business_id FROM businesses)
       AND b.value_normalized = ? AND b.status = 'active'";

const SKU_OWNER_SQL: &str = "SELECT product_id FROM product_variants
     WHERE business_id IN (SELECT business_id FROM businesses)
       AND sku = ? COLLATE NOCASE AND status = 'active'";

fn sku_hit_sql() -> String {
    format!(
        "SELECT {HIT_COLUMNS} FROM product_variants v JOIN products p USING (product_id)
         WHERE v.business_id IN (SELECT business_id FROM businesses)
           AND v.sku = ? COLLATE NOCASE AND v.status = 'active' AND p.status = 'active'"
    )
}

fn barcode_hit_sql() -> String {
    format!(
        "SELECT {HIT_COLUMNS}, b.qualifier, b.pack_qty_milli
         FROM product_barcodes b JOIN product_variants v USING (variant_id) JOIN products p USING (product_id)
         WHERE b.business_id IN (SELECT business_id FROM businesses)
           AND b.value_normalized = ? AND b.status = 'active' AND v.status = 'active' AND p.status = 'active'"
    )
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn fts_queries_are_sanitised_prefix_terms() {
        assert_eq!(fts_query("Coca cola").as_deref(), Some("\"coca\"* \"cola\"*"));
        assert_eq!(
            fts_query("name:x OR \"y\" NEAR(a b)").as_deref(),
            Some("\"name\"* \"x\"* \"or\"* \"y\"* \"near\"* \"a\"* \"b\"*")
        );
        assert_eq!(fts_query("  -- ").as_deref(), None);
    }

    /// Every code lookup searches its unique index; none walks it (see the note above).
    #[tokio::test]
    async fn queries_search_their_unique_index() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = crate::LocalDb::open(&crate::DbOptions::in_dir(dir.path()))
            .await
            .unwrap();
        for (sql, index) in [
            (super::BARCODE_OWNER_SQL.to_owned(), "ux_barcode_value"),
            (super::SKU_OWNER_SQL.to_owned(), "ux_variant_sku"),
            (super::sku_hit_sql(), "ux_variant_sku"),
            (super::barcode_hit_sql(), "ux_barcode_value"),
        ] {
            let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!("EXPLAIN QUERY PLAN {sql}"))
                .bind("x")
                .fetch_all(db.readers())
                .await
                .unwrap();
            let lines: Vec<&str> = plan.iter().map(|p| p.3.as_str()).collect();
            assert!(
                lines.iter().any(|l| l.starts_with("SEARCH") && l.contains(index)),
                "{sql}\nplan: {lines:?}"
            );
            assert!(
                !lines.iter().any(|l| l.starts_with("SCAN")),
                "{sql}\nplan: {lines:?}"
            );
        }
    }
}
