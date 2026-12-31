//! What there is in stock when a till joins a shop, or finds its main till or itself brought back from a
//! backup: the server's figures as they were at one point of its feed, and what this till did that the
//! server did not have then. The till's ledger is brought to that; every fact after that point then
//! counts once. No event is written: the others know it from the same source.

use crate::sync_store::erased::Tag;
use pos_domain::Timestamp;
use pos_sync::pull::{BootstrapPage, StockTaken};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;
use uuid::Uuid;

/// Keeps the server's figures of a first page until every page is in, in place of those of one before.
pub(crate) async fn keep(c: &mut SqliteConnection, page: &BootstrapPage) -> Result<(), sqlx::Error> {
    let Some(stock) = &page.stock else { return Ok(()) };
    let json = serde_json::to_string(stock).map_err(|e| sqlx::Error::Encode(e.into()))?;
    sqlx::query("DELETE FROM bootstrap_staging WHERE entity_json ->> 'ackSequence' IS NOT NULL")
        .execute(&mut *c)
        .await?;
    sqlx::query("INSERT INTO bootstrap_staging (entity_json) VALUES (?)")
        .bind(json)
        .execute(c)
        .await
        .map(drop)
}

/// Those kept, once. `None`: the server did not send any.
pub(crate) async fn kept(c: &mut SqliteConnection) -> Result<Option<StockTaken>, sqlx::Error> {
    let json: Option<String> = sqlx::query_scalar(
        "DELETE FROM bootstrap_staging WHERE entity_json ->> 'ackSequence' IS NOT NULL RETURNING entity_json",
    )
    .fetch_optional(c)
    .await?;
    json.map(|j| serde_json::from_str(&j).map_err(|e| sqlx::Error::Decode(e.into())))
        .transpose()
}

/// Brings the ledger, and the balances with it, to those figures. In a till that is new they are its
/// opening stock, else a correction.
pub(crate) async fn take(
    c: &mut SqliteConnection,
    taken: &StockTaken,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    type Item = (String, String, String);
    let mut to_be: BTreeMap<Item, i64> = taken
        .items
        .iter()
        .map(|s| {
            let item = (
                s.location_id.to_string(),
                s.variant_id.to_string(),
                s.bucket.tag(),
            );
            (item, s.on_hand)
        })
        .collect();
    let own: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT m.location_id, m.variant_id, m.bucket, sum(m.quantity_delta_milli)
           FROM outbox_events e JOIN stock_movements m ON m.source_id = e.aggregate_id
          WHERE e.local_sequence > ? AND m.register_id = e.register_id
            AND e.event_type IN ('sale.completed', 'return.completed', 'inventory.document_posted')
          GROUP BY 1, 2, 3",
    )
    .bind(i64::try_from(taken.ack_sequence).unwrap_or(i64::MAX))
    .fetch_all(&mut *c)
    .await?;
    for (location, variant, bucket, delta) in own {
        *to_be.entry((location, variant, bucket)).or_default() += delta;
    }
    let is: Vec<(String, String, String, i64)> =
        sqlx::query_as("SELECT location_id, variant_id, bucket, on_hand_milli FROM stock_balances")
            .fetch_all(&mut *c)
            .await?;
    let new = is.is_empty();
    for (location, variant, bucket, on_hand) in is {
        *to_be.entry((location, variant, bucket)).or_default() -= on_hand;
    }

    // As at a till the day is the shop's.
    let (business, register, zone): (String, String, String) = sqlx::query_as(
        "SELECT d.business_id, d.register_id, b.timezone
           FROM device_identity d JOIN businesses b ON b.business_id = d.business_id WHERE d.id = 1",
    )
    .fetch_one(&mut *c)
    .await?;
    let zone = pos_domain::time::parse_time_zone(&zone).map_err(|e| sqlx::Error::Decode(e.into()))?;
    let day = pos_domain::time::business_date(at, zone)
        .map_err(|e| sqlx::Error::Decode(e.into()))?
        .to_string();
    let source = Uuid::now_v7().to_string();
    for ((location, variant, bucket), delta) in to_be {
        if delta == 0 {
            continue;
        }
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM product_variants WHERE variant_id = ?1)
                AND EXISTS (SELECT 1 FROM locations WHERE location_id = ?2)",
        )
        .bind(&variant)
        .bind(&location)
        .fetch_one(&mut *c)
        .await?;
        if !known {
            tracing::warn!(variant, "stock of an item that is not here was left out");
            continue;
        }
        sqlx::query(
            "INSERT INTO stock_movements (movement_id, business_id, location_id, variant_id, bucket, movement_type,
               quantity_delta_milli, source_type, source_id, register_id, actor_user_id, occurred_at,
               business_date, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'inventory_document', ?8, ?9, '', ?10, ?11, ?10)",
        )
        .bind(Uuid::now_v7().to_string())
        .bind(&business)
        .bind(&location)
        .bind(&variant)
        .bind(&bucket)
        .bind(if new { "opening" } else { "correction" })
        .bind(delta)
        .bind(&source)
        .bind(&register)
        .bind(at.as_millis())
        .bind(&day)
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "INSERT INTO stock_balances (business_id, location_id, variant_id, bucket, on_hand_milli,
               last_movement_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT (location_id, variant_id, bucket) DO UPDATE SET
               on_hand_milli = on_hand_milli + ?5, last_movement_at = max(last_movement_at, ?6), updated_at = ?6",
        )
        .bind(&business)
        .bind(&location)
        .bind(&variant)
        .bind(&bucket)
        .bind(delta)
        .bind(at.as_millis())
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}
