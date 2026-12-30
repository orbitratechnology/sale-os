//! What the owner should look at in the stock: `GET /v1/stock/below-zero`. Two tills can each sell the
//! last one while the internet is down. The cloud takes both sales, because both happened, and says so
//! here until someone counts.

use crate::Problem;
use crate::business::{Business, Owner};
use crate::extract::ApiQuery;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, SecondsFormat};
use pos_cloud_db::facts::below_zero;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) fn routes() -> Router<Business> {
    Router::new().route("/stock/below-zero", get(list))
}

/// More than this at once is a stock count, not a list to work through.
const MOST: i64 = 200;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Query {
    business_id: Uuid,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    location_id: Uuid,
    variant_id: Uuid,
    /// Thousandths, below zero.
    on_hand_milli: i64,
    /// The whole product, as in `product.upserted` v1; absent while it has not arrived.
    #[serde(skip_serializing_if = "Option::is_none")]
    product: Option<serde_json::Value>,
    /// When it last went below zero, and at which register.
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    register_code: Option<String>,
}

#[derive(Serialize)]
struct Items {
    items: Vec<Item>,
}

async fn list(
    State(b): State<Business>,
    owner: Owner,
    ApiQuery(q): ApiQuery<Query>,
) -> Result<Json<Items>, Problem> {
    owner.of_active(q.business_id)?;
    let items = below_zero(&*b.db, MOST)?
        .into_iter()
        .map(|i| Item {
            location_id: i.location_id,
            variant_id: i.variant_id,
            on_hand_milli: i.on_hand_milli,
            product: i.product,
            since: i
                .since
                .and_then(DateTime::from_timestamp_millis)
                .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true)),
            register_code: i.register_code,
        })
        .collect();
    Ok(Json(Items { items }))
}
