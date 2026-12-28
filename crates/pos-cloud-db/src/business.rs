//! A business, its registers and the devices linked to them (E16-T04), its refresh tokens
//! (ADR-013) and its deletion (E19-T10).

use crate::master::Kind;
use crate::sql::{DbError, Row, Sql};
use uuid::Uuid;

/// Devices and registers report often; what only tells an owner when they were last heard
/// from is written at most this often, as each write counts against the day's allowance.
const SEEN_EVERY_MS: i64 = 10 * 60_000;
const REPORT_EVERY_MS: i64 = 2 * 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Business {
    pub business_id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub currency_exponent: i64,
    pub prices_include_tax: bool,
    pub version: i64,
    pub active: bool,
    /// When its data goes, while its deletion can still be cancelled.
    pub deletion_due_at: Option<i64>,
}

pub fn business(db: &dyn Sql) -> Result<Option<Business>, DbError> {
    db.query(
        "SELECT b.business_id, b.owner_id, b.name, b.country_code, b.timezone, b.currency_code,
                b.currency_exponent, b.prices_include_tax, coalesce(m.version, 0), b.status = 'active',
                b.deletion_due_at
           FROM business b LEFT JOIN master m ON m.kind = 'business' AND m.id = b.business_id",
        vec![],
    )?
    .first()
    .map(|r| {
        Ok(Business {
            business_id: r.uuid(0)?,
            owner_id: r.uuid(1)?,
            name: r.text(2)?,
            country_code: r.text(3)?,
            timezone: r.text(4)?,
            currency_code: r.text(5)?,
            currency_exponent: r.int(6)?,
            prices_include_tax: r.flag(7)?,
            version: r.int(8)?,
            active: r.flag(9)?,
            deletion_due_at: r.opt_int(10)?,
        })
    })
    .transpose()
}

/// What a new business is made from; its version starts at 0.
pub struct NewBusiness<'a> {
    pub business_id: Uuid,
    pub owner_id: Uuid,
    pub name: &'a str,
    pub country_code: &'a str,
    pub timezone: &'a str,
    pub currency_code: &'a str,
    pub currency_exponent: i64,
    pub prices_include_tax: bool,
}

pub fn insert_business(db: &dyn Sql, b: &NewBusiness<'_>, now: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO business (one, business_id, owner_id, name, country_code, timezone, currency_code,
                               currency_exponent, prices_include_tax, created_at)
         VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        vec![
            b.business_id.into(),
            b.owner_id.into(),
            b.name.into(),
            b.country_code.into(),
            b.timezone.into(),
            b.currency_code.into(),
            b.currency_exponent.into(),
            b.prices_include_tax.into(),
            now.into(),
        ],
    )?;
    unnamed(db, Kind::Business, b.business_id)
}

/// An aggregate that exists but has not been described by a register yet.
fn unnamed(db: &dyn Sql, kind: Kind, id: Uuid) -> Result<(), DbError> {
    db.query(
        "INSERT INTO master (kind, id, version) VALUES (?, ?, 0) ON CONFLICT DO NOTHING",
        vec![kind.aggregate_type().into(), id.into()],
    )
    .map(|_| ())
}

// ---------- registers ----------

/// Where a register is after linking: its location and its receipt-number code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub location_id: Uuid,
    pub code: String,
}

/// Makes sure the register (and its location) exist, and returns where it is.
///
/// - A register linked before keeps its location and code.
/// - Without a location (a register joining a business it does not know yet), it goes to the
///   business's first location; with one, that location is created if missing.
/// - Without a code, or with one another register of the business already uses, it gets
///   the next free `R01`, `R02`, ... so receipt numbers stay unique per business.
///
/// `Ok(None)`: no location was given and the business has none.
pub fn ensure_register(
    db: &dyn Sql,
    location: Option<Uuid>,
    register_id: Uuid,
    name: &str,
    code: Option<&str>,
) -> Result<Option<Placed>, DbError> {
    let known = db.query(
        "SELECT location_id, code FROM registers WHERE register_id = ?",
        vec![register_id.into()],
    )?;
    if let Some(r) = known.first() {
        return Ok(Some(Placed {
            location_id: r.uuid(0)?,
            code: r.text(1)?,
        }));
    }
    let location_id = match location {
        Some(l) => l,
        None => {
            let first = db.query(
                "SELECT id FROM master WHERE kind = 'location' AND archived = 0 ORDER BY id LIMIT 1",
                vec![],
            )?;
            match first.first() {
                Some(r) => r.uuid(0)?,
                None => return Ok(None),
            }
        }
    };
    unnamed(db, Kind::Location, location_id)?;
    let taken = db
        .query("SELECT code FROM registers", vec![])?
        .iter()
        .map(|r| r.text(0))
        .collect::<Result<Vec<_>, _>>()?;
    let code = match code {
        Some(c) if !taken.iter().any(|t| t == c) => c.to_owned(),
        _ => (1..)
            .map(|n| format!("R{n:02}"))
            .find(|c| !taken.contains(c))
            .unwrap_or_else(|| "R99".into()),
    };
    db.query(
        "INSERT INTO registers (register_id, location_id, name, code) VALUES (?, ?, ?, ?)",
        vec![
            register_id.into(),
            location_id.into(),
            name.into(),
            code.as_str().into(),
        ],
    )?;
    unnamed(db, Kind::Register, register_id)?;
    Ok(Some(Placed { location_id, code }))
}

/// The location of a register, if there is such a register.
pub fn register_location(db: &dyn Sql, register_id: Uuid) -> Result<Option<Uuid>, DbError> {
    db.query(
        "SELECT location_id FROM registers WHERE register_id = ?",
        vec![register_id.into()],
    )?
    .first()
    .map(|r| r.uuid(0))
    .transpose()
}

/// Records what a register says it still holds (sent with each pull, E14-T05).
pub fn record_unsent(db: &dyn Sql, register_id: Uuid, unsent: i64, now: i64) -> Result<(), DbError> {
    db.query(
        "UPDATE registers SET unsent = ?2, unsent_at = ?3
          WHERE register_id = ?1 AND (unsent IS NOT ?2 OR unsent_at < ?3 - ?4)",
        vec![
            register_id.into(),
            unsent.into(),
            now.into(),
            REPORT_EVERY_MS.into(),
        ],
    )
    .map(|_| ())
}

// ---------- devices ----------

/// A device and the register it is linked to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub device_id: Uuid,
    pub register_id: Uuid,
    pub register_code: String,
    pub register_name: String,
    pub app_version: String,
    pub os_info: Option<String>,
    pub active: bool,
    pub registered_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

pub fn devices(db: &dyn Sql) -> Result<Vec<Device>, DbError> {
    db.query(
        "SELECT d.device_id, d.register_id, r.code, r.name, d.app_version, d.os_info, d.status = 'active',
                d.registered_at, d.last_seen_at, d.revoked_at
           FROM devices d JOIN registers r USING (register_id)
          ORDER BY d.registered_at, d.device_id",
        vec![],
    )?
    .iter()
    .map(|r| {
        Ok(Device {
            device_id: r.uuid(0)?,
            register_id: r.uuid(1)?,
            register_code: r.text(2)?,
            register_name: r.text(3)?,
            app_version: r.text(4)?,
            os_info: r.opt_text(5)?,
            active: r.flag(6)?,
            registered_at: r.int(7)?,
            last_seen_at: r.opt_int(8)?,
            revoked_at: r.opt_int(9)?,
        })
    })
    .collect()
}

pub fn active_device(db: &dyn Sql, register_id: Uuid) -> Result<Option<Uuid>, DbError> {
    db.query(
        "SELECT device_id FROM devices WHERE register_id = ? AND status = 'active'",
        vec![register_id.into()],
    )?
    .first()
    .map(|r| r.uuid(0))
    .transpose()
}

pub struct NewDevice<'a> {
    pub device_id: Uuid,
    pub register_id: Uuid,
    pub installation_id: Uuid,
    pub app_version: &'a str,
    pub os_info: Option<&'a str>,
    pub registered_by: Uuid,
}

pub fn insert_device(db: &dyn Sql, d: &NewDevice<'_>, now: i64) -> Result<(), DbError> {
    db.query(
        "INSERT INTO devices (device_id, register_id, installation_id, app_version, os_info, registered_by,
                              registered_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        vec![
            d.device_id.into(),
            d.register_id.into(),
            d.installation_id.into(),
            d.app_version.into(),
            d.os_info.into(),
            d.registered_by.into(),
            now.into(),
        ],
    )
    .map(|_| ())
}

/// Cuts a device off. Its tokens stop working with it: every request looks at its status.
/// `None`: no such device; `false`: it was cut off before.
pub fn revoke_device(db: &dyn Sql, device_id: Uuid, now: i64) -> Result<Option<bool>, DbError> {
    let Some(active) = device_active(db, device_id)? else {
        return Ok(None);
    };
    if active {
        db.query(
            "UPDATE devices SET status = 'revoked', revoked_at = ?2 WHERE device_id = ?1",
            vec![device_id.into(), now.into()],
        )?;
    }
    Ok(Some(active))
}

fn device_active(db: &dyn Sql, device_id: Uuid) -> Result<Option<bool>, DbError> {
    db.query(
        "SELECT status = 'active' FROM devices WHERE device_id = ?",
        vec![device_id.into()],
    )?
    .first()
    .map(|r| r.flag(0))
    .transpose()
}

/// Whether the device may still call, marking it seen. `None`: no such device here.
pub fn device_seen(db: &dyn Sql, device_id: Uuid, now: i64) -> Result<Option<bool>, DbError> {
    let active = device_active(db, device_id)?;
    if active == Some(true) {
        db.query(
            "UPDATE devices SET last_seen_at = ?2
              WHERE device_id = ?1 AND (last_seen_at IS NULL OR last_seen_at < ?2 - ?3)",
            vec![device_id.into(), now.into(), SEEN_EVERY_MS.into()],
        )?;
    }
    Ok(active)
}

// ---------- refresh tokens ----------

/// Stores a device's token number `n` (its hash, never the token).
pub fn insert_refresh_token(
    db: &dyn Sql,
    device_id: Uuid,
    n: i64,
    hash: &[u8],
    expires_at: i64,
) -> Result<(), DbError> {
    db.query(
        "INSERT INTO refresh_tokens (device_id, n, token_hash, expires_at) VALUES (?, ?, ?, ?)",
        vec![device_id.into(), n.into(), hash.into(), expires_at.into()],
    )
    .map(|_| ())
}

/// What became of a refresh request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rotation {
    /// The token is spent; the next one can be stored.
    Spent {
        register_id: Uuid,
    },
    /// It was already used: someone has a copy, so the device is now cut off (ADR-013).
    Reused,
    /// The device was cut off earlier.
    Revoked,
    Expired,
    Unknown,
}

/// Spends the device's token number `n`. Part of the caller's transaction, with the insert of
/// the next one.
pub fn spend_refresh_token(
    db: &dyn Sql,
    device_id: Uuid,
    n: i64,
    hash: &[u8],
    now: i64,
) -> Result<Rotation, DbError> {
    let rows = db.query(
        "SELECT t.token_hash, t.expires_at <= ?3, t.used_at IS NOT NULL, d.status = 'active', d.register_id
           FROM refresh_tokens t JOIN devices d USING (device_id) WHERE t.device_id = ?1 AND t.n = ?2",
        vec![device_id.into(), n.into(), now.into()],
    )?;
    let Some(r) = rows.first() else {
        return Ok(Rotation::Unknown);
    };
    if r.blob(0)? != hash {
        return Ok(Rotation::Unknown);
    }
    if !r.flag(3)? {
        return Ok(Rotation::Revoked);
    }
    if r.flag(2)? {
        revoke_device(db, device_id, now)?;
        return Ok(Rotation::Reused);
    }
    if r.flag(1)? {
        return Ok(Rotation::Expired);
    }
    db.query(
        "UPDATE refresh_tokens SET used_at = ?3 WHERE device_id = ?1 AND n = ?2",
        vec![device_id.into(), n.into(), now.into()],
    )?;
    // Only the oldest few are looked at, so this stays cheap however many there are.
    db.query(
        "DELETE FROM refresh_tokens WHERE device_id = ?1 AND expires_at <= ?2
            AND n IN (SELECT n FROM refresh_tokens WHERE device_id = ?1 ORDER BY n LIMIT 4)",
        vec![device_id.into(), now.into()],
    )?;
    device_seen(db, device_id, now)?;
    Ok(Rotation::Spent {
        register_id: r.uuid(4)?,
    })
}

// ---------- deletion ----------

/// Marks the business for deletion on `due` and cuts off every till. False if it was already.
pub fn request_deletion(db: &dyn Sql, due: i64, now: i64) -> Result<bool, DbError> {
    let marked = db.query(
        "UPDATE business SET status = 'deleted', deletion_requested_at = ?, deletion_due_at = ?
          WHERE status = 'active' RETURNING 1",
        vec![now.into(), due.into()],
    )?;
    if marked.is_empty() {
        return Ok(false);
    }
    db.query(
        "UPDATE devices SET status = 'revoked', revoked_at = ? WHERE status = 'active'",
        vec![now.into()],
    )?;
    Ok(true)
}

/// Cancels a pending deletion. The tills stay cut off: they link again.
pub fn cancel_deletion(db: &dyn Sql, now: i64) -> Result<bool, DbError> {
    db.query(
        "UPDATE business SET status = 'active', deletion_requested_at = NULL, deletion_due_at = NULL
          WHERE status = 'deleted' AND deletion_due_at > ? RETURNING 1",
        vec![now.into()],
    )
    .map(|rows: Vec<Row>| !rows.is_empty())
}
