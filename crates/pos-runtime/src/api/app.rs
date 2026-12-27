//! Bootstrap, first-run setup, sign-in and staff commands (E04-T01, E05-T01/T02).
//! Thin adapters: parse, call the service, map. Authorization happens in the services.

use crate::dto::{
    BootstrapState, CreateWorkspaceInput, CreatedWorkspaceDto, NewStaffInput, SessionDto, SignInUser,
    StaffDto, StaffUpdateInput, WorkspaceDto, rate_in,
};
use crate::services::Session;
use crate::{ApiError, AppServices, card_guard};
use pos_application::context::{Actor, AppError};
use pos_application::queries::SetupQueries;
use pos_application::records::SessionEnd;
use pos_application::setup::{CreateWorkspace, NewTaxRate};
use pos_application::staff::NewStaff;
use pos_domain::UserId;
use pos_domain::staff::Pin;
use serde_json::json;

pub(crate) fn err(e: AppError) -> ApiError {
    ApiError::from_app(&e)
}

fn pin(s: &str) -> Result<Pin, ApiError> {
    Pin::parse(s).map_err(|e| err(e.into()))
}

fn session_dto(s: &Session) -> SessionDto {
    SessionDto {
        user_id: s.actor.user_id,
        display_name: s.display_name.clone(),
        role: s.actor.role,
        must_change_pin: s.must_change_pin,
    }
}

/// What the shell needs before anything else: set up yet? who is signed in? No session
/// required.
pub async fn app_bootstrap_state(services: &AppServices) -> Result<BootstrapState, ApiError> {
    let app = services.app()?;
    let summary = app.queries.workspace_summary().await.map_err(|e| err(e.into()))?;
    let session = services.session().await;
    Ok(BootstrapState {
        setup_complete: summary.is_some(),
        workspace: summary.map(|w| WorkspaceDto {
            business_name: w.business_name,
            register_name: w.register_name,
            register_code: w.register_code,
            currency_code: w.currency_code,
            currency_exponent: w.currency_exponent,
            timezone: w.timezone,
            mode: w.mode.as_str().into(),
        }),
        session: session.as_ref().map(session_dto),
    })
}

/// First run (E04-T01). Refused once setup has completed. Does not sign anyone in: the UI
/// signs the owner in with `auth_login`, so every session is a real, audited sign-in.
pub async fn setup_create_workspace(
    services: &AppServices,
    input: CreateWorkspaceInput,
) -> Result<CreatedWorkspaceDto, ApiError> {
    card_guard::check("setup_create_workspace", &json!({"input": &input}))?;
    let app = services.app()?;
    let tax_rates = input
        .tax_rates
        .into_iter()
        .map(|r| {
            Ok(NewTaxRate {
                name: r.name,
                rate: rate_in("ratePpm", r.rate_ppm)?,
            })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let ws = app
        .setup
        .create_workspace(CreateWorkspace {
            business_name: input.business_name,
            legal_name: input.legal_name,
            address: serde_json::json!({ "lines": input.address_lines }),
            phone: input.phone,
            email: input.email,
            country_code: input.country_code,
            timezone: input.timezone,
            currency_code: input.currency_code,
            prices_include_tax: input.prices_include_tax,
            location_name: input.location_name,
            register_name: input.register_name,
            owner_name: input.owner_name,
            owner_pin: pin(&input.owner_pin)?,
            tax_rates,
        })
        .await
        .map_err(err)?;
    pos_observability::set_context("register_id", ws.register.register_id.to_string());
    Ok(CreatedWorkspaceDto {
        owner_user_id: ws.owner_user_id,
        register_code: ws.register_code,
    })
}

/// Active staff for the PIN pad. No session required.
pub async fn auth_list_users(services: &AppServices) -> Result<Vec<SignInUser>, ApiError> {
    services.context().await?; // only after setup
    let users = services.app()?.auth.sign_in_list().await.map_err(err)?;
    Ok(users
        .into_iter()
        .map(|u| SignInUser {
            user_id: u.user_id,
            display_name: u.display_name,
            role: u.role,
        })
        .collect())
}

/// PIN sign-in with lockout (E05-T02). On success it replaces any current session; a failed
/// attempt leaves the current session untouched.
pub async fn auth_login(
    services: &AppServices,
    user_id: UserId,
    pin: String,
) -> Result<SessionDto, ApiError> {
    let current = services.context().await?;
    let pin = self::pin(&pin)?;
    let app = services.app()?;
    let mut anonymous = current.clone();
    anonymous.actor = None;
    let grant = app.auth.login(&anonymous, user_id, pin).await.map_err(err)?;
    // Verified: now end the previous session (audited as a user switch).
    if current.actor.is_some() {
        app.auth
            .end_session(&current, SessionEnd::SwitchUser)
            .await
            .map_err(err)?;
    }
    let session = Session {
        actor: Actor {
            user_id: grant.user_id,
            role: grant.role,
            session_id: grant.session_id,
        },
        display_name: grant.display_name,
        must_change_pin: grant.must_change_pin,
    };
    services.set_session(Some(session.clone())).await;
    Ok(session_dto(&session))
}

pub async fn auth_logout(services: &AppServices) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .auth
        .end_session(&ctx, SessionEnd::Logout)
        .await
        .map_err(err)?;
    services.set_session(None).await;
    Ok(())
}

/// Changes the signed-in user's own PIN (required after an owner reset).
pub async fn auth_change_pin(
    services: &AppServices,
    current_pin: String,
    new_pin: String,
) -> Result<SessionDto, ApiError> {
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .change_own_pin(&ctx, pin(&current_pin)?, pin(&new_pin)?)
        .await
        .map_err(err)?;
    let mut session = services
        .session()
        .await
        .ok_or_else(|| err(AppError::SessionLocked))?;
    session.must_change_pin = record.must_change_pin;
    services.set_session(Some(session.clone())).await;
    Ok(session_dto(&session))
}

pub async fn staff_list(services: &AppServices) -> Result<Vec<StaffDto>, ApiError> {
    let ctx = services.context().await?;
    let staff = services.app()?.staff.list(&ctx).await.map_err(err)?;
    staff.iter().map(StaffDto::from_record).collect()
}

pub async fn staff_create(services: &AppServices, input: NewStaffInput) -> Result<StaffDto, ApiError> {
    card_guard::check("staff_create", &json!({"input": &input}))?;
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .create(
            &ctx,
            NewStaff {
                display_name: input.display_name,
                role: input.role,
                pin: pin(&input.pin)?,
            },
        )
        .await
        .map_err(err)?;
    StaffDto::from_record(&record)
}

pub async fn staff_update(services: &AppServices, input: StaffUpdateInput) -> Result<StaffDto, ApiError> {
    card_guard::check("staff_update", &json!({"input": &input}))?;
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .update(
            &ctx,
            input.user_id,
            u64::from(input.base_version),
            input.display_name,
            input.role,
        )
        .await
        .map_err(err)?;
    StaffDto::from_record(&record)
}

pub async fn staff_deactivate(
    services: &AppServices,
    user_id: UserId,
    base_version: u32,
) -> Result<StaffDto, ApiError> {
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .deactivate(&ctx, user_id, u64::from(base_version))
        .await
        .map_err(err)?;
    StaffDto::from_record(&record)
}

/// Lets a deactivated staff member sign in again (owner, like deactivating).
pub async fn staff_reactivate(
    services: &AppServices,
    user_id: UserId,
    base_version: u32,
) -> Result<StaffDto, ApiError> {
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .reactivate(&ctx, user_id, u64::from(base_version))
        .await
        .map_err(err)?;
    StaffDto::from_record(&record)
}

/// Sets a temporary PIN; the user must change it at next sign-in.
pub async fn staff_reset_pin(
    services: &AppServices,
    user_id: UserId,
    base_version: u32,
    pin: String,
) -> Result<StaffDto, ApiError> {
    let ctx = services.context().await?;
    let record = services
        .app()?
        .staff
        .reset_pin(&ctx, user_id, u64::from(base_version), self::pin(&pin)?)
        .await
        .map_err(err)?;
    StaffDto::from_record(&record)
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ApprovalTokenDto {
    /// Pass with the command that needed approval. Single use.
    pub approval_token_id: pos_domain::ApprovalId,
    /// Epoch ms as a decimal string.
    pub expires_at_ms: String,
}

/// A manager approves `scope` with their PIN (E05-T04). Needs a signed-in requester; the
/// approver must hold the permission and must be someone else.
pub async fn auth_request_approval(
    services: &AppServices,
    approver_user_id: UserId,
    pin: String,
    scope: pos_domain::ApprovalScope,
) -> Result<ApprovalTokenDto, ApiError> {
    card_guard::check("auth_request_approval", &json!({"scope": &scope}))?;
    let ctx = services.context().await?;
    let token = services
        .app()?
        .auth
        .request_approval(&ctx, approver_user_id, self::pin(&pin)?, scope)
        .await
        .map_err(err)?;
    Ok(ApprovalTokenDto {
        approval_token_id: token.id,
        expires_at_ms: token.expires_at.as_millis().to_string(),
    })
}

/// The owner switches this till from sandbox (practice) to live, confirming with their PIN
/// (PRD §7.1 step 9). One way; refused while a cart has items or a drawer session is open.
pub async fn register_go_live(services: &AppServices, pin_code: String) -> Result<(), ApiError> {
    card_guard::check("register_go_live", &json!({"pinCode": &pin_code}))?;
    let ctx = services.context().await?;
    services
        .app()?
        .mode
        .go_live(&ctx, pin(&pin_code)?)
        .await
        .map_err(err)
}

/// E04-T03 (owner): every setting with its type, current value and version.
pub async fn settings_get(services: &AppServices) -> Result<Vec<crate::dto::SettingDto>, ApiError> {
    let ctx = services.context().await?;
    let all = services.app()?.settings.list(&ctx).await.map_err(err)?;
    all.iter().map(crate::dto::SettingDto::from_value).collect()
}

/// E04-T03 (owner): changes one setting. `valueJson` must match the setting's type;
/// `baseVersion` is the version shown (a newer change gives `CONFLICT_VERSION`).
pub async fn settings_update(
    services: &AppServices,
    key: String,
    value_json: String,
    base_version: u32,
) -> Result<crate::dto::SettingDto, ApiError> {
    card_guard::check("settings_update", &json!({"key": &key, "valueJson": &value_json}))?;
    let ctx = services.context().await?;
    let value: serde_json::Value = serde_json::from_str(&value_json).map_err(|_| {
        ApiError::coded(
            pos_domain::ErrorCode::ValidationFailed,
            "that value is not valid JSON",
        )
    })?;
    let v = services
        .app()?
        .settings
        .update(&ctx, &key, value, u64::from(base_version))
        .await
        .map_err(err)?;
    crate::dto::SettingDto::from_value(&v)
}

/// The till's own preferences (scanner, idle lock), for anyone signed in.
pub async fn app_preferences(services: &AppServices) -> Result<crate::dto::PreferencesDto, ApiError> {
    let ctx = services.context().await?;
    let p = services.app()?.settings.preferences(&ctx).await.map_err(err)?;
    Ok(crate::dto::PreferencesDto {
        scanner_suffix: p.scanner_suffix,
        scanner_max_key_gap_ms: p.scanner_max_key_gap_ms,
        lock_timeout_secs: p.lock_timeout_secs,
        error_sound: p.error_sound,
    })
}

/// Locks the till after inactivity (`security.lock_timeout_secs`): ends the session like a
/// sign-out, audited as `auth.session_locked`. The cart is kept.
pub async fn auth_lock(services: &AppServices) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .auth
        .end_session(&ctx, SessionEnd::InactivityLock)
        .await
        .map_err(err)?;
    services.set_session(None).await;
    Ok(())
}
