//! Read-port implementations over the read-only connection pool.

use crate::SqliteStore;
use pos_application::context::RegisterContext;
use pos_application::queries::{Brand, QueryError, SetupQueries, StaffQueries, WorkspaceSummary};
use pos_application::records::{DeviceIdentity, RegisterMode, StaffRecord, ThrottleRecord};
use pos_application::settings::{BRAND_COLOUR, DISPLAY_GREETING, DISPLAY_IDLE, SHOP_KIND};
use pos_domain::{Timestamp, UserId};

type StaffRow = (
    String,
    String,
    String,
    String,
    String,
    i64,
    bool,
    String,
    i64,
    i64,
    i64,
    Option<String>,
);

const STAFF_COLUMNS: &str =
    "user_id, business_id, display_name, role, pin_hash, pin_updated_at, must_change_pin,
    status, version, created_at, updated_at, card_hash";

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

fn staff_from(r: StaffRow) -> Result<StaffRecord, QueryError> {
    Ok(StaffRecord {
        user_id: r.0.parse().map_err(q)?,
        business_id: r.1.parse().map_err(q)?,
        display_name: r.2,
        role: r.3.parse().map_err(q)?,
        pin_hash: r.4,
        pin_updated_at: Timestamp::from_millis(r.5),
        must_change_pin: r.6,
        active: r.7 == "active",
        version: u64::try_from(r.8).map_err(q)?,
        created_at: Timestamp::from_millis(r.9),
        updated_at: Timestamp::from_millis(r.10),
        card_hash: r.11,
    })
}

#[async_trait::async_trait]
impl StaffQueries for SqliteStore {
    async fn staff(&self, user_id: UserId) -> Result<Option<StaffRecord>, QueryError> {
        let row: Option<StaffRow> = sqlx::query_as(&format!(
            "SELECT {STAFF_COLUMNS} FROM staff_users WHERE user_id = ?"
        ))
        .bind(user_id.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(staff_from).transpose()
    }

    async fn active_staff(&self) -> Result<Vec<StaffRecord>, QueryError> {
        let rows: Vec<StaffRow> = sqlx::query_as(&format!(
            "SELECT {STAFF_COLUMNS} FROM staff_users WHERE status = 'active'
             ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'manager' THEN 1 ELSE 2 END, display_name COLLATE NOCASE"
        ))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(staff_from).collect()
    }

    async fn all_staff(&self) -> Result<Vec<StaffRecord>, QueryError> {
        let rows: Vec<StaffRow> = sqlx::query_as(&format!(
            "SELECT {STAFF_COLUMNS} FROM staff_users
             ORDER BY status = 'active' DESC,
               CASE role WHEN 'owner' THEN 0 WHEN 'manager' THEN 1 ELSE 2 END, display_name COLLATE NOCASE"
        ))
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(staff_from).collect()
    }

    async fn throttle(&self, user_id: UserId) -> Result<Option<ThrottleRecord>, QueryError> {
        let row: Option<(i64, Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT failed_attempts, locked_until, last_failed_at FROM staff_login_throttle WHERE user_id = ?",
        )
        .bind(user_id.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(|(failed, locked, last)| {
            Ok(ThrottleRecord {
                user_id,
                failed_attempts: u32::try_from(failed).map_err(q)?,
                locked_until: locked.map(Timestamp::from_millis),
                last_failed_at: last.map(Timestamp::from_millis),
            })
        })
        .transpose()
    }
}

#[async_trait::async_trait]
impl SetupQueries for SqliteStore {
    async fn cashier_external_tender(&self) -> Result<bool, QueryError> {
        let v: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM business_settings WHERE key = 'payments.cashier_external_tender' LIMIT 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        Ok(v.as_deref().map(str::trim) != Some("false"))
    }

    async fn cash_session_required(&self) -> Result<bool, QueryError> {
        let v: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM business_settings WHERE key = 'cash.require_session_for_sale' LIMIT 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        match v {
            None => Ok(true),
            Some(v) => serde_json::from_str::<bool>(&v)
                .map_err(|_| QueryError(format!("cash.require_session_for_sale is not true/false: {v}"))),
        }
    }

    async fn blind_count(&self) -> Result<bool, QueryError> {
        let v: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM business_settings WHERE key = 'cash.blind_count' LIMIT 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        Ok(v.as_deref().map(str::trim) != Some("false"))
    }

    async fn device_identity(&self) -> Result<Option<DeviceIdentity>, QueryError> {
        let row: Option<(String, Option<String>, Option<String>, String)> = sqlx::query_as(
            "SELECT installation_id, business_id, register_id, mode FROM device_identity WHERE id = 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        let Some((installation_id, Some(business), Some(register), mode)) = row else {
            return Ok(None);
        };
        Ok(Some(DeviceIdentity {
            installation_id,
            business_id: business.parse().map_err(q)?,
            register_id: register.parse().map_err(q)?,
            mode: if mode == "live" {
                RegisterMode::Live
            } else {
                RegisterMode::Sandbox
            },
        }))
    }

    async fn register_context(&self) -> Result<Option<RegisterContext>, QueryError> {
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT r.business_id, r.location_id, r.register_id
             FROM device_identity d JOIN registers r ON r.register_id = d.register_id
             WHERE d.id = 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(|(b, l, r)| {
            Ok(RegisterContext {
                business_id: b.parse().map_err(q)?,
                location_id: l.parse().map_err(q)?,
                register_id: r.parse().map_err(q)?,
            })
        })
        .transpose()
    }

    async fn workspace_summary(&self) -> Result<Option<WorkspaceSummary>, QueryError> {
        type Row = (
            String,
            String,
            String,
            String,
            i64,
            String,
            String,
            String,
            String,
            bool,
        );
        let row: Option<Row> = sqlx::query_as(
            "SELECT b.name, r.name, r.code, b.currency_code, b.currency_exponent, b.timezone, b.country_code,
                    d.mode,
                    (SELECT json_group_object(key, json(value_json)) FROM business_settings
                     WHERE key = 'business.kind' OR key LIKE 'brand.%' OR key LIKE 'display.%'),
                    b.logo_path IS NOT NULL
             FROM device_identity d
             JOIN registers r ON r.register_id = d.register_id
             JOIN businesses b ON b.business_id = d.business_id
             WHERE d.id = 1",
        )
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(|row| {
            let set: serde_json::Value = serde_json::from_str(&row.8).map_err(q)?;
            let word = |key: &str, or: &str| set[key].as_str().unwrap_or(or).to_owned();
            Ok(WorkspaceSummary {
                business_name: row.0,
                register_name: row.1,
                register_code: row.2,
                currency_code: row.3,
                currency_exponent: u8::try_from(row.4).map_err(q)?,
                timezone: row.5,
                country_code: row.6,
                mode: if row.7 == "live" {
                    RegisterMode::Live
                } else {
                    RegisterMode::Sandbox
                },
                shop_kind: word(SHOP_KIND, "other"),
                brand: Brand {
                    colour: word(BRAND_COLOUR, "blue"),
                    greeting: set[DISPLAY_GREETING]
                        .as_array()
                        .map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default(),
                    idle: word(DISPLAY_IDLE, "products"),
                    has_logo: row.9,
                },
            })
        })
        .transpose()
    }
}

#[async_trait::async_trait]
impl pos_application::settings::SettingsQueries for SqliteStore {
    async fn shop_zone(&self) -> Result<String, QueryError> {
        pos_application::queries::CartQueries::timezone(self).await
    }

    async fn stored_settings(&self) -> Result<Vec<(String, serde_json::Value, u64)>, QueryError> {
        let rows: Vec<(String, String, i64)> =
            sqlx::query_as("SELECT key, value_json, version FROM business_settings ORDER BY key")
                .fetch_all(self.db().readers())
                .await
                .map_err(q)?;
        rows.into_iter()
            .map(|(k, v, n)| {
                Ok((
                    k,
                    serde_json::from_str(&v).map_err(q)?,
                    u64::try_from(n).map_err(q)?,
                ))
            })
            .collect()
    }
}
