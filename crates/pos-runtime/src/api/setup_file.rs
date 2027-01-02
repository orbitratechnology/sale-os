//! The shop setup file (ADR-044): how this shop is set up, for the owner's next shop to start with.

use crate::api::app::err;
use crate::{ApiError, AppServices};
use pos_application::queries::SetupQueries;
use pos_application::setup::{CreateWorkspace, Workspace};
use pos_application::shop_setup::{SetupFile, SetupFileError};
use pos_domain::{ErrorCode, Permission, UuidV7Generator};
use serde::Serialize;
use std::sync::Arc;

/// The file someone chose for a new shop, until the shop is made.
pub(crate) type Chosen = tokio::sync::Mutex<Option<Arc<SetupFile>>>;

/// The file that was written.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupSavedDto {
    pub path: String,
    pub file_name: String,
    pub products: u32,
    pub photos: u32,
}

/// What came of looking into a chosen file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SetupAnswerDto {
    Ready,
    /// Another kind of file.
    NotOurs,
    /// A newer Sale OS wrote it.
    Newer,
    Damaged,
    TooLarge,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupOfferDto {
    pub answer: SetupAnswerDto,
    /// What a shop would start with, when it is ready.
    pub shop: Option<SetupShopDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupShopDto {
    pub shop_kind: Option<String>,
    pub colour: Option<String>,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub prices_include_tax: bool,
    pub tax_rates: Vec<crate::dto::TaxRateInput>,
    /// Whether what goods cost is in it.
    pub costs: bool,
    pub products: u32,
    pub photos: u32,
    pub categories: u32,
    pub deals: u32,
}

fn shop_of(file: &SetupFile) -> SetupShopDto {
    let (s, counts) = (&file.setup, file.counts());
    SetupShopDto {
        shop_kind: s.shop_kind().map(str::to_owned),
        colour: s.colour().map(str::to_owned),
        country_code: s.country_code.clone(),
        timezone: s.timezone.clone(),
        currency_code: s.currency_code.clone(),
        prices_include_tax: s.prices_include_tax,
        tax_rates: s
            .tax_rates
            .iter()
            .map(|r| crate::dto::TaxRateInput {
                name: r.name.clone(),
                rate_ppm: r.rate_ppm,
            })
            .collect(),
        costs: counts.costs,
        products: counts.products,
        photos: counts.photos,
        categories: counts.categories,
        deals: counts.deals,
    }
}

/// Writes this shop's setup where the owner chooses (null: cancelled; nothing written). `costs`: with
/// what the goods cost. Audited `data.setup_saved` with the file's name.
pub async fn shop_setup_save(services: &AppServices, costs: bool) -> Result<Option<SetupSavedDto>, ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(Permission::SettingsEdit).map_err(err)?;
    let app = services.app()?;
    let date: String = ctx.clock.now().to_rfc3339().chars().take(10).collect();
    let name = format!("sale-os-setup-{date}.zip");
    let Some(path) = services.save_where(&name, "ZIP", "zip").await else {
        return Ok(None);
    };
    let (setup, listed) = app
        .shop_setup
        .describe(&ctx, env!("CARGO_PKG_VERSION"), costs)
        .await
        .map_err(err)?;
    let failed = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    let mut out = pos_local_db::setup_file::Writer::create(&path, &setup).map_err(failed)?;
    for (at, id) in (0..).zip(listed) {
        if let Some(jpeg) = app.catalog.photo(&ctx, id).await.map_err(err)? {
            out.photo(at, &jpeg).map_err(failed)?;
        }
    }
    let photos = out.finish().map_err(failed)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let products = u32::try_from(setup.products.len()).unwrap_or(u32::MAX);
    app.backup_audit
        .setup_saved(&ctx, &file_name, products, costs)
        .await
        .map_err(err)?;
    services.file_dialog.saved(&path);
    Ok(Some(SetupSavedDto {
        path: path.display().to_string(),
        file_name,
        products,
        photos,
    }))
}

async fn only_before_setup(services: &AppServices) -> Result<(), ApiError> {
    let shop = services.app()?.queries.register_context().await;
    match shop.map_err(|e| ApiError::internal(e.to_string()))? {
        None => Ok(()),
        Some(_) => Err(ApiError::coded(
            ErrorCode::PermissionDenied,
            "a shop is already set up on this device",
        )),
    }
}

/// Asks for a setup file, reads and checks all of it, and says what a shop would start with (null:
/// cancelled). Only where no shop is set up. Nothing is written.
pub async fn shop_setup_open(services: &AppServices) -> Result<Option<SetupOfferDto>, ApiError> {
    only_before_setup(services).await?;
    let Ok(Some(path)) = services.file_dialog.open(("ZIP", &["zip"])).await else {
        return Ok(None);
    };
    *services.setup_file.lock().await = None;
    let now = services.clock.now();
    let read = tokio::task::spawn_blocking(move || {
        let file = pos_local_db::setup_file::read(&path)?;
        file.check(&UuidV7Generator, now)?;
        Ok(file)
    });
    let answer = match read.await.map_err(ApiError::internal)? {
        Ok(file) => {
            let shop = shop_of(&file);
            *services.setup_file.lock().await = Some(Arc::new(file));
            return Ok(Some(SetupOfferDto {
                answer: SetupAnswerDto::Ready,
                shop: Some(shop),
            }));
        }
        Err(e) => {
            tracing::warn!(error = %e, "a setup file is not used");
            match e {
                SetupFileError::NotOurs => SetupAnswerDto::NotOurs,
                SetupFileError::Newer => SetupAnswerDto::Newer,
                SetupFileError::Damaged(_) => SetupAnswerDto::Damaged,
                SetupFileError::TooLarge => SetupAnswerDto::TooLarge,
            }
        }
    };
    Ok(Some(SetupOfferDto { answer, shop: None }))
}

/// Lets go of the chosen file: the shop is set up without it.
pub async fn shop_setup_forget(services: &AppServices) -> Result<(), ApiError> {
    only_before_setup(services).await?;
    *services.setup_file.lock().await = None;
    Ok(())
}

/// Makes the shop, with the chosen file if `from_file`.
pub(crate) async fn create(
    services: &AppServices,
    input: CreateWorkspace,
    from_file: bool,
) -> Result<Workspace, ApiError> {
    let setup = &services.app()?.setup;
    if !from_file {
        return setup.create_workspace(input).await.map_err(err);
    }
    let file = services.setup_file.lock().await.clone();
    let file = file.ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "no setup file was chosen"))?;
    let made = setup.create_from_file(input, &file).await.map_err(err)?;
    *services.setup_file.lock().await = None;
    Ok(made)
}
