//! `GET /v1/reports/sales` (E14-T05, REP-008 minimal): the consolidated sales report across
//! every register, for the owner's account or for a linked register, with how complete it
//! is per register (PRD §15).

use crate::Problem;
use crate::auth::UserPrincipal;
use crate::business::{Business, DevicePrincipal, Owner, not_found};
use crate::extract::ApiQuery;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, SecondsFormat};
use pos_cloud_db::now_ms;
use pos_cloud_db::reports::{self as db, Figures, RegisterState};
use pos_domain::ErrorCode;
use pos_sync::reports::{
    CURRENT_WITHIN_SECS, Completeness, GroupBy, MAX_RANGE_DAYS, RegisterCompleteness, SalesReport,
    SalesReportRow,
};
use serde::Deserialize;
use uuid::Uuid;

pub(crate) fn routes() -> Router<Business> {
    Router::new().route("/reports/sales", get(sales))
}

/// Whoever may read a business's reports: one of its linked registers (the business comes
/// from the token) or its owner (the business is named by `businessId`).
enum Caller {
    Device(DevicePrincipal),
    Owner(Owner),
}

impl FromRequestParts<Business> for Caller {
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, b: &Business) -> Result<Self, Self::Rejection> {
        match DevicePrincipal::from_request_parts(parts, b).await {
            Ok(d) => Ok(Self::Device(d)),
            // A revoked device stays refused; anything else may be an account token.
            Err(e) if e.code == ErrorCode::SyncDeviceRevoked => Err(e),
            Err(e) => match UserPrincipal::from_request_parts(parts, b).await {
                Ok(_) => Owner::from_request_parts(parts, b).await.map(Self::Owner),
                Err(_) => Err(e),
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SalesQuery {
    from: String,
    to: String,
    group_by: GroupBy,
    business_id: Option<Uuid>,
}

fn seconds(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn row(f: Figures) -> SalesReportRow {
    SalesReportRow {
        net_minor: f.gross - f.refunds,
        key: f.key,
        label: f.label,
        sales_count: f.sales_count,
        gross_minor: f.gross,
        tax_minor: f.tax,
        discount_minor: f.discount,
        returns_count: f.returns_count,
        refunds_minor: f.refunds,
    }
}

/// A register is current when it confirmed its state within five minutes of `now`, and
/// then held nothing the cloud had not accepted. A register that never reported what it
/// holds (an app from before E14-T05) is never current.
fn register_completeness(now: i64, r: RegisterState) -> RegisterCompleteness {
    let pending_known = r.unsent.is_some_and(|n| n > 0);
    let recent = r
        .last_ack_at
        .is_some_and(|t| (now - t) / 1000 <= CURRENT_WITHIN_SECS);
    RegisterCompleteness {
        register_id: r.register_id,
        code: r.code,
        name: r.name,
        last_ack_at: r.last_ack_at.map(seconds),
        pending_known,
        current: recent && r.unsent == Some(0),
    }
}

async fn sales(
    State(b): State<Business>,
    caller: Caller,
    ApiQuery(q): ApiQuery<SalesQuery>,
) -> Result<Json<SalesReport>, Problem> {
    let date = |s: &str, name: &str| {
        NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|_| Problem::validation(format!("{name} is not a YYYY-MM-DD date")))
    };
    let (from, to) = (date(&q.from, "from")?, date(&q.to, "to")?);
    if to < from {
        return Err(Problem::validation("to is before from"));
    }
    if (to - from).num_days() >= MAX_RANGE_DAYS {
        return Err(Problem::validation(format!(
            "at most {MAX_RANGE_DAYS} days at a time"
        )));
    }
    match &caller {
        Caller::Device(d) if q.business_id.is_some_and(|named| named != d.business_id) => {
            return Err(not_found());
        }
        Caller::Device(_) => {}
        Caller::Owner(o) => o.of_active(
            q.business_id
                .ok_or_else(|| Problem::validation("businessId is required"))?,
        )?,
    }
    let business = b.record()?.ok_or_else(not_found)?;
    let (first, last) = (from.to_string(), to.to_string());
    let figures = match q.group_by {
        GroupBy::Day => db::by_day(&*b.db, &first, &last),
        GroupBy::Register => db::by_register(&*b.db, &first, &last),
        GroupBy::Tender => db::by_tender(&*b.db, &first, &last),
    }?;
    let registers = db::completeness(&*b.db)?;
    let now = now_ms();
    Ok(Json(SalesReport {
        group_by: q.group_by,
        from: first,
        to: last,
        currency_code: business.currency_code,
        currency_exponent: u8::try_from(business.currency_exponent).unwrap_or(2),
        rows: figures.into_iter().map(row).collect(),
        as_of: seconds(now),
        completeness: Completeness {
            registers: registers
                .into_iter()
                .map(|r| register_completeness(now, r))
                .collect(),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(ago_secs: i64, unsent: Option<i64>, now: i64) -> RegisterState {
        RegisterState {
            register_id: Uuid::nil(),
            code: "R01".into(),
            name: "Till".into(),
            last_ack_at: Some(now - ago_secs * 1000),
            unsent,
        }
    }

    #[test]
    fn current_means_heard_from_within_five_minutes_holding_nothing() {
        let now = 1_794_909_600_000;
        let c = |ago, unsent| register_completeness(now, state(ago, unsent, now));
        assert!(c(299, Some(0)).current);
        assert!(c(300, Some(0)).current);
        assert!(!c(301, Some(0)).current, "too long ago");
        let pending = c(10, Some(3));
        assert!(!pending.current && pending.pending_known);
        let unknown = c(10, None);
        assert!(
            !unknown.current && !unknown.pending_known,
            "never said what it holds"
        );
        let never = register_completeness(
            now,
            RegisterState {
                last_ack_at: None,
                ..state(0, Some(0), now)
            },
        );
        assert!(!never.current && never.last_ack_at.is_none());
    }
}
