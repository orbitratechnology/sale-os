//! IPC command adapters (docs/backlog/07-contracts.md §1.3).

use crate::{ApiError, AppServices};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub debug_build: bool,
    pub database: DatabaseStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DatabaseStatus {
    Ready { path: String, schema_version: u32 },
    Failed { error: ApiError },
}

/// Version, build flavour and local database status. No session required.
pub async fn app_info(services: &AppServices) -> Result<AppInfo, ApiError> {
    let database = match &services.db {
        Ok(db) => {
            let v = db.schema_version().await.map_err(|e| ApiError::from_error(&e))?;
            DatabaseStatus::Ready {
                path: db.path().display().to_string(),
                schema_version: u32::try_from(v).map_err(ApiError::internal)?,
            }
        }
        Err(e) => DatabaseStatus::Failed { error: e.clone() },
    };
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        debug_build: cfg!(debug_assertions),
        database,
    })
}
