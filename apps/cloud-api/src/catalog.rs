//! The catalogue in the cloud. Edits (E17-T06, `POST /v1/catalog/products`) go through the
//! same version check, uniqueness rules and change feed as a register's `product.upserted`,
//! with the cloud as their origin, so registers pull them like any other change. The list
//! (E16-T06, `GET /v1/catalog/products`) is read-only for the owner in the MVP.

use crate::Problem;
use crate::business::{Business, Owner, problem};
use crate::extract::{ApiJson, ApiQuery};
use crate::sync::master::{Origin, upsert};
use crate::sync::{ApplyError, ApplyOutcome};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use pos_cloud_db::master::list_products;
use pos_cloud_db::transaction;
use pos_domain::ErrorCode;
use pos_sync::{Payload, codes};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) fn routes() -> Router<Business> {
    Router::new().route("/catalog/products", post(save_product).get(products))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SaveProduct {
    pub business_id: Uuid,
    /// The whole product, as in `product.upserted` v1, with `version = expectedVersion + 1`.
    product: serde_json::Value,
    /// The version the edit was based on (0 to create).
    expected_version: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedProduct {
    product_id: Uuid,
    version: u64,
    product: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProductsQuery {
    business_id: Uuid,
    #[serde(default)]
    query: String,
    /// 1-based.
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductPage {
    items: Vec<SavedProduct>,
    page: i64,
    page_size: i64,
    /// Products matching the query, across all pages.
    total: i64,
}

const PAGE_SIZE_DEFAULT: i64 = 50;
const PAGE_SIZE_MAX: i64 = 200;

async fn products(
    State(b): State<Business>,
    owner: Owner,
    ApiQuery(q): ApiQuery<ProductsQuery>,
) -> Result<Json<ProductPage>, Problem> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(PAGE_SIZE_DEFAULT);
    if page < 1 || !(1..=PAGE_SIZE_MAX).contains(&page_size) {
        return Err(Problem::validation(format!(
            "page starts at 1 and pageSize is 1 to {PAGE_SIZE_MAX}"
        )));
    }
    let query = q.query.trim();
    if query.chars().count() > 200 {
        return Err(Problem::validation("query is longer than 200 characters"));
    }
    owner.of_active(q.business_id)?;
    let offset = (page - 1).saturating_mul(page_size);
    let (rows, total) = list_products(&*b.db, query, page_size, offset)?;
    Ok(Json(ProductPage {
        items: rows
            .into_iter()
            .map(|r| SavedProduct {
                product_id: r.product_id,
                version: u64::try_from(r.version).unwrap_or(0),
                product: r.snapshot,
            })
            .collect(),
        page,
        page_size,
        total,
    }))
}

async fn save_product(
    State(b): State<Business>,
    owner: Owner,
    ApiJson(req): ApiJson<SaveProduct>,
) -> Result<Json<SavedProduct>, Problem> {
    let payload = pos_sync::parse_payload("product.upserted", 1, &req.product)
        .map_err(|e| Problem::validation(e.to_string()))?;
    let Payload::ProductUpsertedV1(product) = &payload else {
        return Err(Problem::validation("not a product"));
    };
    owner.of_active(req.business_id)?;
    let conflict = |code, title| problem(StatusCode::CONFLICT, code, title);
    let version = transaction(&*b.db, || {
        match upsert(
            &*b.db,
            req.business_id,
            Origin::Cloud,
            "product",
            &product.id.to_string(),
            req.expected_version,
            &payload,
            &req.product,
        ) {
            Ok(ApplyOutcome::Applied { new_version, .. }) => Ok(new_version.unwrap_or(product.version)),
            Ok(ApplyOutcome::Conflict { reason, .. }) => Err(match reason {
                codes::BARCODE_TAKEN => {
                    conflict(ErrorCode::CatalogDuplicateBarcode, "Barcode already in use")
                }
                codes::SKU_TAKEN => conflict(ErrorCode::CatalogDuplicateSku, "SKU already in use"),
                _ => conflict(ErrorCode::ConflictVersion, "Changed since it was loaded"),
            }),
            Err(ApplyError::Rejected { detail, .. }) => Err(Problem::validation(detail)),
            Err(ApplyError::Transient { detail, .. }) => Err(Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::Internal,
                "Try again",
                Some(detail),
            )),
        }
    })?;
    Ok(Json(SavedProduct {
        product_id: product.id,
        version,
        product: req.product.clone(),
    }))
}
