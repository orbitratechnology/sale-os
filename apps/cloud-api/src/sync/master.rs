//! Master-data appliers (E17-T06, SYN-010, ADR-011): business, location, register, settings,
//! staff, tax rates and categories, categories and products. An edit carries the version it
//! was based on; it applies only when the cloud is still at that version, which then moves
//! to the next one. Otherwise it is a `conflict` carrying the cloud's version and snapshot,
//! and nothing changes (the register settles it, E18). A barcode or SKU that another active
//! product already holds is a conflict too (`BARCODE_TAKEN`, `SKU_TAKEN`), with that product.
//! The same rules serve edits made in the cloud (`POST /v1/catalog/products`).

use super::{Appliers, ApplyError, ApplyOutcome, EventApplier};
use crate::business::DevicePrincipal;
use pos_cloud_db::Sql;
use pos_cloud_db::master::{self as stored, Kind};
use pos_cloud_db::sync::{NewChange, Source, append_change};
use pos_sync::{EventEnvelope, Payload, codes};
use serde_json::Value;
use std::ops::RangeInclusive;
use std::sync::Arc;
use uuid::Uuid;

/// Adds every master-data applier to `appliers`.
pub fn register(appliers: Appliers) -> Appliers {
    pos_sync::CATALOGUE
        .iter()
        .filter(|(t, _)| pos_sync::events::is_master(t))
        .fold(appliers, |a, (t, _)| a.with(Arc::new(Master(t))))
}

fn invalid(detail: impl Into<String>) -> ApplyError {
    ApplyError::Rejected {
        code: codes::EVENT_INVALID,
        detail: detail.into(),
    }
}

/// Who made an edit.
#[derive(Copy, Clone, Debug)]
pub enum Origin {
    /// A register, in this event of its own.
    Register {
        register_id: Uuid,
        local_sequence: i64,
    },
    Cloud,
}

/// What a payload is: its aggregate, id, the version it moves to, whether it archives, and
/// the business it names (if it names one).
fn describe(p: &Payload) -> Option<(Kind, String, u64, bool, Option<Uuid>)> {
    Some(match p {
        Payload::BusinessUpdatedV1(x) => (
            Kind::Business,
            x.business_id.to_string(),
            x.version,
            false,
            Some(x.business_id),
        ),
        Payload::LocationUpsertedV1(x) => (
            Kind::Location,
            x.location_id.to_string(),
            x.version,
            x.archived,
            Some(x.business_id),
        ),
        Payload::RegisterUpsertedV1(x) => (
            Kind::Register,
            x.register_id.to_string(),
            x.version,
            x.retired,
            Some(x.business_id),
        ),
        Payload::SettingUpdatedV1(x) => (
            Kind::Setting,
            x.key.clone(),
            x.version,
            false,
            Some(x.business_id),
        ),
        Payload::StaffUpsertedV1(x) => (
            Kind::Staff,
            x.user_id.to_string(),
            x.version,
            !x.active,
            Some(x.business_id),
        ),
        Payload::TaxRateUpsertedV1(x) => (
            Kind::TaxRate,
            x.tax_rate_id.to_string(),
            x.version,
            x.archived,
            Some(x.business_id),
        ),
        Payload::TaxCategoryUpsertedV1(x) => (
            Kind::TaxCategory,
            x.tax_category_id.to_string(),
            x.version,
            x.archived,
            Some(x.business_id),
        ),
        Payload::CategoryUpsertedV1(x) => (
            Kind::Category,
            x.category_id.to_string(),
            x.version,
            x.archived,
            Some(x.business_id),
        ),
        Payload::ProductUpsertedV1(x) => (Kind::Product, x.id.to_string(), x.version, x.archived, None),
        Payload::DealUpsertedV1(x) => (Kind::Deal, x.id.to_string(), x.version, !x.active, None),
        _ => return None,
    })
}

fn current(db: &dyn Sql, kind: Kind, id: &str) -> Result<Option<(u64, Value)>, ApplyError> {
    Ok(stored::current(db, kind, id)?.map(|(v, s)| (u64::try_from(v).unwrap_or(0), s)))
}

/// Applies one master-data edit based on `base`: the version check, the write and the
/// change-feed row. The caller's transaction holds them together.
#[allow(clippy::too_many_arguments)]
pub fn upsert(
    db: &dyn Sql,
    business_id: Uuid,
    origin: Origin,
    aggregate_type: &str,
    aggregate_id: &str,
    base: u64,
    payload: &Payload,
    snapshot: &Value,
) -> Result<ApplyOutcome, ApplyError> {
    let Some((kind, id, new_version, archived, names_business)) = describe(payload) else {
        return Err(invalid("not a master-data event"));
    };
    if id != aggregate_id {
        return Err(invalid("the envelope's aggregateId is not the aggregate's id"));
    }
    if names_business.is_some_and(|b| b != business_id) {
        return Err(invalid("the change is for another business"));
    }
    if new_version != base + 1 {
        return Err(invalid(format!(
            "version {new_version} does not follow base version {base}"
        )));
    }
    let held = current(db, kind, &id)?;
    let known = held.is_some();
    let (server_version, server_snapshot) = held.unwrap_or((0, Value::Null));
    if server_version != base {
        return Ok(ApplyOutcome::Conflict {
            server_version,
            server_snapshot,
            reason: codes::VERSION,
        });
    }
    let version = i64::try_from(new_version).unwrap_or(i64::MAX);
    match payload {
        Payload::BusinessUpdatedV1(p) => stored::describe_business(db, p)?,
        Payload::RegisterUpsertedV1(p) => {
            if matches!(origin, Origin::Register { register_id, .. } if register_id != p.register_id) {
                return Err(invalid("a register may only describe itself"));
            }
            if !known {
                return Err(invalid("registers are created by linking a device"));
            }
            stored::describe_register(db, p)?;
        }
        Payload::ProductUpsertedV1(p) => {
            if let Some((owner, barcode)) = stored::holder(db, p)? {
                // The clash is with that product, so it is that product's state to settle by.
                let (server_version, server_snapshot) =
                    current(db, Kind::Product, &owner.to_string())?.unwrap_or((0, Value::Null));
                return Ok(ApplyOutcome::Conflict {
                    server_version,
                    server_snapshot,
                    reason: if barcode {
                        codes::BARCODE_TAKEN
                    } else {
                        codes::SKU_TAKEN
                    },
                });
            }
            stored::save_product(db, p, version, &server_snapshot, snapshot)?;
        }
        Payload::TaxRateUpsertedV1(p) if p.rate > 1_000_000 => {
            return Err(invalid("a tax rate is 0 to 100 percent"));
        }
        _ => {}
    }
    if kind != Kind::Product {
        stored::save(db, kind, &id, version, archived, snapshot)?;
    }
    let server_seq = append_change(
        db,
        &NewChange {
            event_type: kind.event_type(),
            schema_version: 1,
            aggregate_type,
            aggregate_id,
            version: Some(version),
            kind: if archived { "archive" } else { "upsert" },
            source: match origin {
                Origin::Register {
                    register_id,
                    local_sequence,
                } => Source::Event {
                    register_id,
                    local_sequence,
                },
                Origin::Cloud => Source::Cloud(snapshot),
            },
        },
    )?;
    Ok(ApplyOutcome::Applied {
        server_seq: Some(server_seq),
        new_version: Some(new_version),
    })
}

struct Master(&'static str);

impl EventApplier for Master {
    fn event_type(&self) -> &'static str {
        self.0
    }

    fn supported_versions(&self) -> RangeInclusive<u32> {
        1..=1
    }

    fn apply(
        &self,
        db: &dyn Sql,
        me: &DevicePrincipal,
        env: &EventEnvelope,
        payload: &Payload,
    ) -> Result<ApplyOutcome, ApplyError> {
        let base = env
            .base_version
            .ok_or_else(|| invalid("a master-data event needs baseVersion"))?;
        upsert(
            db,
            me.business_id,
            Origin::Register {
                register_id: me.register_id,
                local_sequence: i64::try_from(env.local_sequence).unwrap_or(i64::MAX),
            },
            &env.aggregate_type,
            &env.aggregate_id,
            base,
            payload,
            &env.payload,
        )
    }
}
