//! Categories (CatalogEdit) and tax configuration (owner) (E06-T05); the business profile
//! (owner, E04-T03).

use crate::api::app::err;
use crate::dto::{
    CategoryDto, DealDto, TaxCategoryConfigDto, TaxConfigDto, TaxRateConfigDto, opt_date, rate_in,
};
use crate::{ApiError, AppServices, card_guard};
use pos_domain::{CategoryId, TaxCategoryId, TaxRateId};
use serde_json::json;

/// Every deal, those switched on first.
pub async fn deals_list(services: &AppServices) -> Result<Vec<DealDto>, ApiError> {
    let ctx = services.context().await?;
    let config = &services.app()?.config;
    let deals = config.deals(&ctx).await.map_err(err)?;
    let products = config.deal_products(&ctx, &deals).await.map_err(err)?;
    deals.iter().map(|d| DealDto::from_deal(d, &products)).collect()
}

/// Creates (`dealId: null`) or changes a deal. It holds from the next price on, on every till once
/// they have it.
pub async fn deal_save(
    services: &AppServices,
    deal_id: Option<pos_domain::DealId>,
    deal: crate::dto::DealInputDto,
    base_version: Option<u32>,
) -> Result<DealDto, ApiError> {
    card_guard::check("deal_save", &json!({"deal": {"name": &deal.name}}))?;
    let ctx = services.context().await?;
    let config = &services.app()?.config;
    let deal = config
        .save_deal(&ctx, deal_id, deal.into_domain(), base_version.map(u64::from))
        .await
        .map_err(err)?;
    let products = config
        .deal_products(&ctx, std::slice::from_ref(&deal))
        .await
        .map_err(err)?;
    DealDto::from_deal(&deal, &products)
}

/// Every category, archived ones included (flagged).
pub async fn categories_list(services: &AppServices) -> Result<Vec<CategoryDto>, ApiError> {
    let ctx = services.context().await?;
    let all = services.app()?.config.categories(&ctx).await.map_err(err)?;
    all.iter().map(CategoryDto::from_record).collect()
}

/// Creates (`categoryId: null`) or renames / moves a category; at most 3 levels, no cycles.
pub async fn category_save(
    services: &AppServices,
    category_id: Option<CategoryId>,
    name: String,
    parent_id: Option<CategoryId>,
    icon: Option<pos_domain::catalog::Glyph>,
    colour: Option<pos_domain::catalog::Tint>,
    base_version: Option<u32>,
) -> Result<CategoryDto, ApiError> {
    card_guard::check("category_save", &json!({"name": &name}))?;
    let ctx = services.context().await?;
    let r = services
        .app()?
        .config
        .save_category(
            &ctx,
            category_id,
            &name,
            parent_id,
            pos_domain::catalog::Chosen { icon, colour },
            base_version.map(u64::from),
        )
        .await
        .map_err(err)?;
    CategoryDto::from_record(&r)
}

/// Archives a category without active subcategories.
pub async fn category_archive(
    services: &AppServices,
    category_id: CategoryId,
    base_version: u32,
) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .config
        .archive_category(&ctx, category_id, u64::from(base_version))
        .await
        .map_err(err)
}

/// (owner) Every tax rate with its dates, and every tax category with its rates.
pub async fn tax_config_get(services: &AppServices) -> Result<TaxConfigDto, ApiError> {
    let ctx = services.context().await?;
    let (rates, categories) = services.app()?.config.tax_config(&ctx).await.map_err(err)?;
    Ok(TaxConfigDto {
        rates: rates
            .iter()
            .map(TaxRateConfigDto::from_record)
            .collect::<Result<_, _>>()?,
        categories: categories
            .iter()
            .map(TaxCategoryConfigDto::from_record)
            .collect::<Result<_, _>>()?,
    })
}

/// (owner) Creates or changes a tax rate. `from` inclusive, `to` exclusive (business dates);
/// two active rates with the same name may not cover the same day.
pub async fn tax_rate_save(
    services: &AppServices,
    tax_rate_id: Option<TaxRateId>,
    name: String,
    rate_ppm: u32,
    from: Option<String>,
    to: Option<String>,
    base_version: Option<u32>,
) -> Result<TaxRateConfigDto, ApiError> {
    card_guard::check("tax_rate_save", &json!({"name": &name, "from": &from, "to": &to}))?;
    let ctx = services.context().await?;
    let input = pos_application::config::RateInput {
        name,
        rate: rate_in("ratePpm", rate_ppm)?,
        from: opt_date("from", from)?,
        to: opt_date("to", to)?,
    };
    let r = services
        .app()?
        .config
        .save_rate(&ctx, tax_rate_id, input, base_version.map(u64::from))
        .await
        .map_err(err)?;
    TaxRateConfigDto::from_record(&r)
}

/// (owner) Archives a rate no active tax category uses; otherwise `VALIDATION_FAILED` with
/// the categories in `details.value`.
pub async fn tax_rate_archive(
    services: &AppServices,
    tax_rate_id: TaxRateId,
    base_version: u32,
) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .config
        .archive_rate(&ctx, tax_rate_id, u64::from(base_version))
        .await
        .map_err(err)
}

/// (owner) Creates or changes a tax category; making it the default moves the flag.
pub async fn tax_category_save(
    services: &AppServices,
    tax_category_id: Option<TaxCategoryId>,
    name: String,
    rate_ids: Vec<TaxRateId>,
    is_default: bool,
    base_version: Option<u32>,
) -> Result<TaxCategoryConfigDto, ApiError> {
    card_guard::check("tax_category_save", &json!({"name": &name}))?;
    let ctx = services.context().await?;
    let r = services
        .app()?
        .config
        .save_tax_category(
            &ctx,
            tax_category_id,
            pos_application::config::TaxCategoryInput {
                name,
                rates: rate_ids,
                is_default,
            },
            base_version.map(u64::from),
        )
        .await
        .map_err(err)?;
    TaxCategoryConfigDto::from_record(&r)
}

/// The business profile and this till's name (owner).
pub async fn business_profile_get(
    services: &AppServices,
) -> Result<crate::dto::BusinessProfileDto, ApiError> {
    let ctx = services.context().await?;
    let v = services.app()?.config.business_profile(&ctx).await.map_err(err)?;
    crate::dto::BusinessProfileDto::from_view(&v)
}

/// Saves the profile with the versions it showed (`CONFLICT_VERSION` if either changed).
/// Only what changed is written; `business.updated` / `register.updated` are audited.
pub async fn business_profile_update(
    services: &AppServices,
    input: crate::dto::BusinessProfileInputDto,
    business_version: u32,
    register_version: u32,
) -> Result<crate::dto::BusinessProfileDto, ApiError> {
    card_guard::check("business_profile_update", &json!({"input": &input}))?;
    let ctx = services.context().await?;
    let v = services
        .app()?
        .config
        .save_business_profile(
            &ctx,
            &input.into_domain(),
            u64::from(business_version),
            u64::from(register_version),
        )
        .await
        .map_err(err)?;
    // The customer display's welcome line names the shop.
    let display = &services.app()?.devices.display;
    display.set_shop(&v.business.name);
    crate::dto::BusinessProfileDto::from_view(&v)
}

// ---------- the business logo (SET-001) ----------

/// What the business's record calls the logo. Older tills kept it in a file of this name in app data,
/// and only this name is ever read: `logo_path` can arrive from elsewhere, and a path from there must
/// not choose which file the till opens.
const LOGO_FILE: &str = "logo.png";

/// The stored logo when the business has one and it is readable.
pub(crate) async fn stored_logo(services: &AppServices) -> Option<pos_receipts::logo::Logo> {
    let app = services.app().ok()?;
    let business = app.config.config.business().await.ok()??;
    if business.logo_path.as_deref() != Some(LOGO_FILE) {
        return None;
    }
    let kept = app.config.config.logo().await.ok()?;
    let bytes = match kept {
        Some(png) => png,
        None => std::fs::read(services.data_dir.join(LOGO_FILE)).ok()?,
    };
    pos_receipts::logo::Logo::from_png(bytes).ok()
}

/// A logo the till cannot use: `details.field` is `logo` and `details.value` says why
/// (`tooLarge`, `notAnImage`, `unreadable`).
fn logo_error(why: &str, message: String) -> ApiError {
    let mut e = ApiError::coded(pos_domain::ErrorCode::ValidationFailed, message);
    e.details = Some(Box::new(crate::error::ErrorDetails {
        field: Some("logo".into()),
        value: Some(why.into()),
        ..crate::error::ErrorDetails::default()
    }));
    e
}

/// Asks for a PNG or JPEG (the dialog opens from Rust), shrinks it to at most 512 px and
/// keeps it with the shop's data. `null` when the owner cancels. Receipts saved as PDF show it at the
/// top, and so does the customer's screen.
pub async fn business_logo_choose(
    services: &AppServices,
    business_version: u32,
) -> Result<Option<crate::dto::BusinessProfileDto>, ApiError> {
    use pos_receipts::logo::{LogoError, MAX_INPUT_BYTES, prepare};
    let ctx = services.context().await?;
    ctx.authorize(pos_domain::Permission::SettingsEdit).map_err(err)?;
    let chosen = services
        .file_dialog
        .open(("Images", &["png", "jpg", "jpeg"]))
        .await
        .ok()
        .flatten();
    let Some(path) = chosen else {
        return Ok(None);
    };
    let size = std::fs::metadata(&path).map_err(ApiError::internal)?.len();
    if size > MAX_INPUT_BYTES as u64 {
        return Err(logo_error("tooLarge", LogoError::TooLarge.to_string()));
    }
    let bytes = std::fs::read(&path).map_err(ApiError::internal)?;
    let logo = tokio::task::spawn_blocking(move || prepare(&bytes))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| match e {
            LogoError::TooLarge => logo_error("tooLarge", e.to_string()),
            LogoError::NotAnImage => logo_error("notAnImage", e.to_string()),
            LogoError::Unreadable(_) => logo_error("unreadable", e.to_string()),
        })?;
    let view = services
        .app()?
        .config
        .set_logo(
            &ctx,
            Some((LOGO_FILE.into(), logo.png)),
            u64::from(business_version),
        )
        .await
        .map_err(err)?;
    forget_logo_file(services);
    crate::dto::BusinessProfileDto::from_view(&view).map(Some)
}

/// What an older version kept beside the data.
fn forget_logo_file(services: &AppServices) {
    match std::fs::remove_file(services.data_dir.join(LOGO_FILE)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "the old logo file was not removed"),
    }
}

/// Removes the logo.
pub async fn business_logo_clear(
    services: &AppServices,
    business_version: u32,
) -> Result<crate::dto::BusinessProfileDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .config
        .set_logo(&ctx, None, u64::from(business_version))
        .await
        .map_err(err)?;
    forget_logo_file(services);
    crate::dto::BusinessProfileDto::from_view(&view)
}

/// The colour there is most of in the logo, as `#rrggbb`; `null` without a logo, or for one in
/// black and white.
pub async fn business_logo_colour(services: &AppServices) -> Result<Option<String>, ApiError> {
    Ok(stored_logo(services).await.and_then(|l| l.colour()))
}

/// The logo as a `data:image/png;base64,…` URL; `null` when none. For anyone: the sign-in and the
/// customer's screen show it.
pub async fn business_logo_get(services: &AppServices) -> Result<Option<String>, ApiError> {
    use base64::Engine as _;
    Ok(stored_logo(services).await.map(|l| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&l.png)
        )
    }))
}
