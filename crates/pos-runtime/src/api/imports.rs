//! Products CSV import (E06-T07, CatalogImport). Rust opens the file the user picks and
//! saves the error report where they choose; the WebView never names a path.

use crate::api::app::err;
use crate::dto::{
    ImportCommitDto, ImportPreviewDto, ImportProgressDto, ImportSummaryDto, MappingEntryDto, OnDuplicateDto,
    SavedFileDto,
};
use crate::{ApiError, AppServices, card_guard};
use pos_domain::{ImportJobId, Permission};
use serde_json::json;

/// Asks for a CSV file, reads it and stages it as an import job. `null` when the user
/// cancels the dialog. The catalogue does not change.
pub async fn import_products_open(services: &AppServices) -> Result<Option<ImportPreviewDto>, ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(Permission::CatalogImport).map_err(err)?;
    let chosen = services
        .file_dialog
        .open(("CSV", &["csv", "txt"]))
        .await
        .ok()
        .flatten();
    let Some(path) = chosen else {
        return Ok(None);
    };
    let size = std::fs::metadata(&path).map_err(ApiError::internal)?.len();
    if size > pos_domain::catalog::import::MAX_FILE_BYTES as u64 {
        return Err(err(pos_application::context::AppError::Validation(
            pos_domain::catalog::import::FileError::TooLarge.to_string(),
            pos_domain::ErrorCode::ValidationFailed,
        )));
    }
    let bytes = std::fs::read(&path).map_err(ApiError::internal)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "import.csv".into());
    let preview = services
        .app()?
        .imports
        .start(&ctx, &name, &bytes)
        .await
        .map_err(err)?;
    Ok(Some(ImportPreviewDto::from_preview(preview)))
}

/// Checks every row with the chosen columns and duplicate policy. Repeatable until committed.
pub async fn import_products_validate(
    services: &AppServices,
    job_id: ImportJobId,
    mapping: Vec<MappingEntryDto>,
    on_duplicate: OnDuplicateDto,
) -> Result<ImportSummaryDto, ApiError> {
    card_guard::check("import_products_validate", &json!({"mapping": &mapping}))?;
    let ctx = services.context().await?;
    let s = services
        .app()?
        .imports
        .validate(
            &ctx,
            job_id,
            crate::dto::mapping_in(mapping),
            on_duplicate.into_domain(),
        )
        .await
        .map_err(err)?;
    Ok(ImportSummaryDto::from_summary(s))
}

/// Creates and updates the products, 500 per transaction. After an interruption, run it
/// again: rows already committed are not imported twice.
pub async fn import_products_commit(
    services: &AppServices,
    job_id: ImportJobId,
) -> Result<ImportCommitDto, ApiError> {
    let ctx = services.context().await?;
    let s = services.app()?.imports.commit(&ctx, job_id).await.map_err(err)?;
    Ok(ImportCommitDto {
        products_created: s.products_created,
        products_updated: s.products_updated,
        rows_committed: s.rows_committed,
    })
}

/// How far a running commit has got, for its progress bar. The screen asks every few hundred
/// milliseconds while `import_products_commit` runs.
pub async fn import_products_progress(
    services: &AppServices,
    job_id: ImportJobId,
) -> Result<ImportProgressDto, ApiError> {
    let ctx = services.context().await?;
    let p = services
        .app()?
        .imports
        .progress(&ctx, job_id)
        .await
        .map_err(err)?;
    Ok(ImportProgressDto {
        rows_done: p.rows_done,
        rows_total: p.rows_total,
    })
}

/// Saves the rows that were not imported (with an `error` column) where the user chooses.
pub async fn import_products_error_report(
    services: &AppServices,
    job_id: ImportJobId,
) -> Result<Option<SavedFileDto>, ApiError> {
    let ctx = services.context().await?;
    let (name, bytes) = services
        .app()?
        .imports
        .error_report(&ctx, job_id)
        .await
        .map_err(err)?;
    let chosen = services
        .file_dialog
        .ask(&name, ("CSV", &["csv"]))
        .await
        .ok()
        .flatten();
    let Some(path) = chosen else {
        return Ok(None);
    };
    let path = if path.extension().is_some() {
        path
    } else {
        path.with_extension("csv")
    };
    crate::api::sale::write_replacing(&path, &bytes).map_err(ApiError::internal)?;
    Ok(Some(SavedFileDto {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.display().to_string(),
    }))
}

/// Abandons an import that has not started committing.
pub async fn import_products_cancel(services: &AppServices, job_id: ImportJobId) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services.app()?.imports.cancel(&ctx, job_id).await.map_err(err)
}
