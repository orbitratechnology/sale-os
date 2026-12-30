//! Master data (E17-T06, ADR-011): each aggregate's version and last snapshot, the writes that
//! move it to the next version, and which product holds a barcode or SKU. The snapshot is what
//! registers exchange; only what the cloud looks up is kept beside it.

use crate::sql::{DbError, Row, Sql};
use pos_sync::Payload;
use pos_sync::events::{BusinessUpdatedV1, ProductUpsertedV1, RegisterUpsertedV1};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use uuid::Uuid;

/// The master aggregates and where they live: (table, id column).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Business,
    Location,
    Register,
    Setting,
    Staff,
    TaxRate,
    TaxCategory,
    Category,
    Product,
    Deal,
}

impl Kind {
    /// The order a bootstrap snapshot lists them in: what others refer to comes first.
    pub const BOOTSTRAP_ORDER: [Kind; 10] = [
        Kind::Business,
        Kind::Location,
        Kind::Register,
        Kind::TaxRate,
        Kind::TaxCategory,
        Kind::Category,
        Kind::Setting,
        Kind::Staff,
        Kind::Product,
        Kind::Deal,
    ];

    /// The aggregate type in envelopes and the change feed.
    pub fn aggregate_type(self) -> &'static str {
        match self {
            Kind::Business => "business",
            Kind::Location => "location",
            Kind::Register => "register",
            Kind::Setting => "setting",
            Kind::Staff => "staff_user",
            Kind::TaxRate => "tax_rate",
            Kind::TaxCategory => "tax_category",
            Kind::Category => "category",
            Kind::Product => "product",
            Kind::Deal => "deal",
        }
    }

    /// The event type that carries it.
    pub fn event_type(self) -> &'static str {
        match self {
            Kind::Business => "business.updated",
            Kind::Location => "location.upserted",
            Kind::Register => "register.upserted",
            Kind::Setting => "setting.updated",
            Kind::Staff => "staff.upserted",
            Kind::TaxRate => "tax_rate.upserted",
            Kind::TaxCategory => "tax_category.upserted",
            Kind::Category => "category.upserted",
            Kind::Product => "product.upserted",
            Kind::Deal => "deal.upserted",
        }
    }
}

/// The aggregate's version and snapshot (`None` when the cloud has never seen it). One that
/// linking created is at version 0 with a null snapshot.
pub fn current(db: &dyn Sql, kind: Kind, id: &str) -> Result<Option<(i64, Json)>, DbError> {
    db.query(
        "SELECT version, coalesce(snapshot, 'null') FROM master WHERE kind = ? AND id = ?",
        vec![kind.aggregate_type().into(), id.into()],
    )?
    .first()
    .map(|r| Ok((r.int(0)?, r.json(1)?)))
    .transpose()
}

/// Up to `limit` aggregates of `kind` that have a snapshot, after id `after` in id order:
/// `(id, version, snapshot)`.
pub fn snapshot_page(
    db: &dyn Sql,
    kind: Kind,
    after: &str,
    limit: i64,
) -> Result<Vec<(String, i64, Json)>, DbError> {
    db.query(
        "SELECT id, version, snapshot FROM master
          WHERE kind = ? AND id > ? AND snapshot IS NOT NULL ORDER BY id LIMIT ?",
        vec![kind.aggregate_type().into(), after.into(), limit.into()],
    )?
    .iter()
    .map(|r| Ok((r.text(0)?, r.int(1)?, r.json(2)?)))
    .collect()
}

/// Stores the next version of an aggregate the cloud keeps only the snapshot of.
pub fn save(
    db: &dyn Sql,
    kind: Kind,
    id: &str,
    version: i64,
    archived: bool,
    snapshot: &Json,
) -> Result<(), DbError> {
    db.query(
        "INSERT INTO master (kind, id, version, archived, snapshot) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (kind, id) DO UPDATE SET version = excluded.version, archived = excluded.archived,
           snapshot = excluded.snapshot",
        vec![
            kind.aggregate_type().into(),
            id.into(),
            version.into(),
            archived.into(),
            snapshot.into(),
        ],
    )
    .map(|_| ())
}

/// The business's own details, which the cloud answers with.
pub fn describe_business(db: &dyn Sql, p: &BusinessUpdatedV1) -> Result<(), DbError> {
    db.query(
        "UPDATE business SET name = ?, country_code = ?, timezone = ?, currency_code = ?, currency_exponent = ?,
                prices_include_tax = ?",
        vec![
            p.name.as_str().into(),
            p.country_code.as_str().into(),
            p.timezone.as_str().into(),
            p.currency.code.as_str().into(),
            i64::from(p.currency.exponent).into(),
            p.prices_include_tax.into(),
        ],
    )
    .map(|_| ())
}

/// A register's location, name and code.
pub fn describe_register(db: &dyn Sql, p: &RegisterUpsertedV1) -> Result<(), DbError> {
    db.query(
        "UPDATE registers SET location_id = ?, name = ?, code = ? WHERE register_id = ?",
        vec![
            p.location_id.into(),
            p.name.as_str().into(),
            p.code.as_str().into(),
            p.register_id.into(),
        ],
    )
    .map(|_| ())
}

// ---------- products ----------

/// What a product's active variants hold: `(kind, value)`. A SKU is compared without case.
fn claims(p: &ProductUpsertedV1) -> Result<BTreeSet<(&'static str, String)>, DbError> {
    let mut all = BTreeSet::new();
    if p.archived {
        return Ok(all);
    }
    for v in p.variants.iter().filter(|v| !v.archived) {
        let codes = v.barcodes.iter().map(|c| ("barcode", c.value.clone()));
        let sku = v.sku.iter().map(|s| ("sku", s.to_lowercase()));
        for claim in codes.chain(sku) {
            let (kind, value) = claim.clone();
            if !all.insert(claim) {
                return Err(DbError::Taken(format!("{kind} {value} is on this product twice")));
            }
        }
    }
    Ok(all)
}

/// Another product that holds one of the barcodes or SKUs of `p`: which, and whether it is a
/// barcode.
pub fn holder(db: &dyn Sql, p: &ProductUpsertedV1) -> Result<Option<(Uuid, bool)>, DbError> {
    for (kind, value) in claims(p)? {
        let rows = db.query(
            "SELECT product_id FROM claims WHERE kind = ? AND value = ? AND product_id <> ?",
            vec![kind.into(), value.into(), p.id.into()],
        )?;
        if let Some(r) = rows.first() {
            return Ok(Some((r.uuid(0)?, kind == "barcode")));
        }
    }
    Ok(None)
}

/// Stores the next version of a product. `before` is its last snapshot: only the barcodes and
/// SKUs that changed are written.
pub fn save_product(
    db: &dyn Sql,
    p: &ProductUpsertedV1,
    version: i64,
    before: &Json,
    snapshot: &Json,
) -> Result<(), DbError> {
    let had = match pos_sync::parse_payload("product.upserted", 1, before) {
        Ok(Payload::ProductUpsertedV1(old)) => claims(&old)?,
        _ => BTreeSet::new(),
    };
    let has = claims(p)?;
    for (kind, value) in had.difference(&has) {
        db.query(
            "DELETE FROM claims WHERE kind = ? AND value = ? AND product_id = ?",
            vec![(*kind).into(), value.into(), p.id.into()],
        )?;
    }
    for (kind, value) in has.difference(&had) {
        db.query(
            "INSERT INTO claims (kind, value, product_id) VALUES (?, ?, ?)",
            vec![(*kind).into(), value.into(), p.id.into()],
        )?;
    }
    let name = p.name.to_lowercase();
    let mut search = name.clone();
    let mut codes = String::from("\n");
    for v in &p.variants {
        if let Some(sku) = &v.sku {
            search.push('\n');
            search.push_str(&sku.to_lowercase());
        }
        for c in &v.barcodes {
            for code in [&c.value, &c.raw] {
                codes.push_str(code);
                codes.push('\n');
            }
        }
    }
    save(
        db,
        Kind::Product,
        &p.id.to_string(),
        version,
        p.archived,
        snapshot,
    )?;
    db.query(
        "UPDATE master SET sort = ?, search = ?, codes = ? WHERE kind = 'product' AND id = ?",
        vec![name.into(), search.into(), codes.into(), p.id.into()],
    )
    .map(|_| ())
}

/// One product as the cloud holds it: its latest `product.upserted` snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredProduct {
    pub product_id: Uuid,
    pub version: i64,
    pub snapshot: Json,
}

/// The business's products by name (archived ones too), `query` matching part of the name or
/// a SKU, or a whole barcode; and how many match in all.
pub fn list_products(
    db: &dyn Sql,
    query: &str,
    limit: i64,
    offset: i64,
) -> Result<(Vec<StoredProduct>, i64), DbError> {
    const MATCHING: &str = "FROM master WHERE kind = 'product' AND snapshot IS NOT NULL
        AND (?1 = '' OR instr(search, ?1) > 0 OR instr(codes, ?2) > 0)";
    let text = query.to_lowercase();
    let code = format!("\n{query}\n");
    let total = db
        .query(
            &format!("SELECT count(*) {MATCHING}"),
            vec![text.as_str().into(), code.as_str().into()],
        )?
        .first()
        .map_or(Ok(0), |r| r.int(0))?;
    let product = |r: &Row| {
        Ok(StoredProduct {
            product_id: r.uuid(0)?,
            version: r.int(1)?,
            snapshot: r.json(2)?,
        })
    };
    let items = db
        .query(
            &format!("SELECT id, version, snapshot {MATCHING} ORDER BY sort, id LIMIT ?3 OFFSET ?4"),
            vec![text.into(), code.into(), limit.into(), offset.into()],
        )?
        .iter()
        .map(product)
        .collect::<Result<_, DbError>>()?;
    Ok((items, total))
}
