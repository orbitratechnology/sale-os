//! The shop's main till (ADR-041): the other tills in the shop join it with a code, and all of them have
//! the same goods, prices, staff and stock, without a cloud and without the internet.
//!
//! It is the cloud's own API ([`cloud_api::local`]) on encrypted files of this computer, behind a door of
//! its own ([`door`]): TLS with the main till's certificate, which a till learns when it joins and accepts
//! no other after, and only what a till that joined may ask. The accounts, the back office and everything
//! else of the API are not reachable from the network.

mod door;
pub mod identity;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use cloud_api::Config;
use cloud_api::auth::jwt::{Claims, TokenSigner};
use cloud_api::business::Business;
use cloud_api::local::Cloud;
use cloud_api::sync::Appliers;
use identity::{Identity, Pass};
use pos_cloud_db::business as db;
use pos_cloud_db::local::LocalSql;
use pos_cloud_db::{DbError, Sql, directory, now_ms, transaction};
use pos_sync::shop::{CODE_MINUTES, JoinCode, JoinRequest, Joined, PORT, PORTS};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tower::ServiceExt;
use uuid::Uuid;

/// A till's token lasts a quarter of an hour, as in the cloud.
const TOKEN_SECS: i64 = 15 * 60;
const ISSUER: &str = "sale-os-main-till";
/// Wrong proofs before a code is taken back.
const WRONG: u32 = 5;
/// The file with the main till's certificate and keys.
const OWN: &str = "main-till.sqlite";
const DIRECTORY: &str = "directory.sqlite";

#[derive(Debug, thiserror::Error)]
pub enum ShopError {
    #[error("the shop's shared data could not be used: {0}")]
    Data(#[from] DbError),
    #[error("nothing can listen on this computer's network: {0}")]
    Network(std::io::Error),
    #[error("{0}")]
    Failed(String),
}

/// How the main till is started.
pub struct Options {
    /// The folder of its files.
    pub dir: PathBuf,
    /// The key of the till's own data, as SQLCipher takes it; none on a till that is not encrypted.
    pub key: Option<String>,
    pub app_version: String,
    /// The files come from a backup: the tills are to hear of it.
    pub anew: bool,
    /// Tests: any free port of this computer alone.
    pub alone: bool,
    /// Where the tills found it before.
    pub port: Option<u16>,
}

struct Inviting {
    code: JoinCode,
    until: i64,
    live: bool,
    wrong: u32,
}

/// A till of the shop, for the main till's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Till {
    pub device_id: Uuid,
    pub register_id: Uuid,
    pub name: String,
    pub code: String,
    pub os: Option<String>,
    pub app_version: String,
    /// Epoch ms.
    pub joined_at: i64,
    pub last_seen_at: Option<i64>,
}

struct Inner {
    cloud: Cloud,
    identity: Identity,
    signer: TokenSigner,
    own: LocalSql,
    inviting: Mutex<Option<Inviting>>,
    /// The last to go: when this does, the files above are closed.
    _closed: tokio::sync::oneshot::Sender<()>,
}

/// The main till at work, until it is dropped.
pub struct ShopServer {
    inner: Arc<Inner>,
    port: u16,
    listening: tokio::task::AbortHandle,
    closed: Option<tokio::sync::oneshot::Receiver<()>>,
}

impl Drop for ShopServer {
    fn drop(&mut self) {
        self.listening.abort();
    }
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn config(app_version: &str, seed: [u8; 32]) -> Config {
    Config {
        debug_routes: false,
        min_app_version: "0.1.0".into(),
        latest_app_version: app_version.to_owned(),
        update_url: None,
        deletion_grace_days: 30,
        backup_limit_bytes: 0,
        jwt_signing_key: seed,
        jwt_issuer: ISSUER.into(),
        // Nobody signs in here.
        argon2_memory_kib: 8,
        argon2_passes: 1,
        address_header: None,
    }
}

impl ShopServer {
    /// Opens the files and the door.
    pub async fn start(o: Options) -> Result<Self, ShopError> {
        std::fs::create_dir_all(&o.dir).map_err(|e| ShopError::Failed(e.to_string()))?;
        let own = LocalSql::keyed(&o.dir.join(OWN), o.key.as_deref())?;
        let identity = Identity::of(&own, o.anew)?;
        let config = config(&o.app_version, identity.token_seed);
        let cloud = Cloud::keyed(config, Appliers::standard(), o.dir.clone(), o.key.clone())?;
        directory::create_account(cloud.directory(), identity.account, "main-till", "-", now_ms()).await?;
        if o.anew
            && let Some(id) = shop(&own)?
        {
            // Numbers that tills have seen are not given out again for something else.
            pos_cloud_db::sync::skip_ahead(&*cloud.business(id)?.db)?;
        }
        let (closes, closed) = tokio::sync::oneshot::channel();
        let inner = Arc::new(Inner {
            signer: TokenSigner::from_seed(&identity.token_seed, ISSUER),
            cloud,
            identity,
            own,
            inviting: Mutex::default(),
            _closed: closes,
        });
        let (port, listening) = door::open(inner.clone(), o.alone, o.port).await?;
        tracing::info!(port, "this is the shop's main till");
        Ok(Self {
            inner,
            port,
            listening,
            closed: Some(closed),
        })
    }

    /// Ends it, and waits until its files are closed: Windows moves no folder in which one is open. A
    /// question that is being answered may keep them for a moment.
    pub async fn stop(mut self) {
        const MOST: std::time::Duration = std::time::Duration::from_secs(10);
        let closed = self.closed.take();
        drop(self);
        if let Some(closed) = closed
            && tokio::time::timeout(MOST, closed).await.is_err()
        {
            tracing::warn!("the main till's files are still open");
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The SHA-256 of the certificate that the tills know it by.
    pub fn fingerprint(&self) -> [u8; 32] {
        self.inner.identity.fingerprint()
    }

    pub fn epoch(&self) -> Uuid {
        self.inner.identity.epoch
    }

    /// The whole API, for this program alone.
    pub fn api(&self) -> Router {
        self.inner.cloud.router()
    }

    /// Lets this program act for the shop's owner in [`ShopServer::api`].
    pub fn owner_token(&self) -> String {
        let now = now_ms() / 1000;
        self.inner.signer.sign(&Claims {
            sub: self.inner.identity.account.to_string(),
            kind: "user".into(),
            iss: ISSUER.into(),
            iat: now,
            exp: now + TOKEN_SECS,
            business_id: None,
            register_id: None,
            device_id: None,
        })
    }

    /// Makes the shop out of the main till's own. It can be asked again.
    pub async fn make(&self, shop: &NewShop) -> Result<(), ShopError> {
        let failed = |e: String| ShopError::Failed(e);
        let body = serde_json::to_vec(shop).map_err(|e| failed(e.to_string()))?;
        let ask = Request::post("/v1/businesses")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {}", self.owner_token()))
            .body(Body::from(body))
            .map_err(|e| failed(e.to_string()))?;
        let answer = match self.inner.cloud.router().oneshot(ask).await {
            Ok(answer) => answer,
            Err(never) => match never {},
        };
        if answer.status().is_success() {
            Ok(())
        } else {
            Err(failed(format!("the shop could not be made: {}", answer.status())))
        }
    }

    /// The main till itself takes its place in its shop, whose business was made there.
    pub fn admit_itself(&self, business: Uuid, till: Newcomer) -> Result<Admitted, ShopError> {
        self.inner.remember(business, till.register_id)?;
        self.inner.admit(&till)
    }

    /// A code to join with, good once and for ten minutes. The one before is taken back. `live`: the shop
    /// sells for real, so the till that comes in does too.
    pub fn invite(&self, live: bool) -> Result<(JoinCode, i64), ShopError> {
        let mut random = [0; 12];
        getrandom::fill(&mut random).map_err(|e| ShopError::Failed(e.to_string()))?;
        let code = JoinCode::new(random);
        let until = now_ms() + i64::from(CODE_MINUTES) * 60_000;
        *held(&self.inner.inviting) = Some(Inviting {
            code: code.clone(),
            until,
            live,
            wrong: 0,
        });
        Ok((code, until))
    }

    /// The code that is good now, and until when (epoch ms).
    pub fn invited(&self) -> Option<(JoinCode, i64)> {
        let mut inviting = held(&self.inner.inviting);
        inviting.take_if(|i| i.until <= now_ms());
        inviting.as_ref().map(|i| (i.code.clone(), i.until))
    }

    /// No code is good any more. `false`: it was used.
    pub fn take_back(&self) -> bool {
        held(&self.inner.inviting).take().is_some()
    }

    /// The tills that are of the shop now, the main till among them.
    pub fn tills(&self) -> Result<Vec<Till>, ShopError> {
        let Some((_, shop)) = self.inner.shop()? else {
            return Ok(Vec::new());
        };
        Ok(db::devices(&*shop.db)?
            .into_iter()
            .filter(|d| d.active)
            .map(|d| Till {
                device_id: d.device_id,
                register_id: d.register_id,
                name: d.register_name,
                code: d.register_code,
                os: d.os_info,
                app_version: d.app_version,
                joined_at: d.registered_at,
                last_seen_at: d.last_seen_at,
            })
            .collect())
    }

    /// How many of a till's events are here, and which one is number `n`.
    pub fn has(&self, register: Uuid, n: u64) -> Result<(u64, Option<Uuid>), ShopError> {
        let Some((_, shop)) = self.inner.shop()? else {
            return Ok((0, None));
        };
        let ack = pos_cloud_db::sync::ack(&*shop.db, register)?;
        let before = i64::try_from(n).unwrap_or(i64::MAX) - 1;
        let there = if before < 0 {
            None
        } else {
            let events = pos_cloud_db::sync::own_events(&*shop.db, register, before, 1)?;
            events.first().map(|e| e.event_id)
        };
        Ok((u64::try_from(ack).unwrap_or(0), there))
    }

    /// A till is no longer of the shop: it hears so at its next question, and goes on alone.
    pub fn send_away(&self, device: Uuid) -> Result<bool, ShopError> {
        let Some((_, shop)) = self.inner.shop()? else {
            return Ok(false);
        };
        let gone = transaction(&*shop.db, || db::revoke_device(&*shop.db, device, now_ms()))?;
        Ok(gone == Some(true))
    }

    /// The files as they are at one moment each, in `to`. Between two of them something may arrive;
    /// the tills send that again.
    pub fn copy_to(&self, to: &Path) -> Result<Vec<PathBuf>, ShopError> {
        self.inner.copy_to(to)
    }
}

/// The main till's shop, as its server is told of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewShop {
    pub business_id: Uuid,
    pub name: String,
    pub country_code: String,
    pub timezone: String,
    pub currency_code: String,
    pub currency_exponent: u8,
    pub prices_include_tax: bool,
}

/// A till to be let in.
pub struct Newcomer {
    pub register_id: Uuid,
    pub name: String,
    pub code: Option<String>,
    pub location: Option<Uuid>,
    pub installation: Uuid,
    pub app_version: String,
    pub os: String,
}

/// What it was given.
pub struct Admitted {
    pub device_id: Uuid,
    pub register_code: String,
    pub location_id: Uuid,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
}

/// The business of this shop, once the main till has made it.
fn shop(own: &LocalSql) -> Result<Option<Uuid>, DbError> {
    let rows = Sql::query(own, "SELECT value FROM identity WHERE name = 'business'", vec![])?;
    let Some(r) = rows.first() else { return Ok(None) };
    Ok(Uuid::from_slice(&r.blob(0)?).ok())
}

fn is_itself(own: &LocalSql, register: Uuid) -> Result<bool, DbError> {
    let rows = Sql::query(own, "SELECT value FROM identity WHERE name = 'register'", vec![])?;
    let its = rows.first().map(|r| r.blob(0)).transpose()?;
    Ok(its.as_deref() == Some(register.as_bytes()))
}

/// Why nobody was let in.
enum Refused {
    /// No such code, or no longer.
    Code,
    /// The till is a copy of the main till.
    Itself,
    Failed(ShopError),
}

impl<E: Into<ShopError>> From<E> for Refused {
    fn from(e: E) -> Self {
        Self::Failed(e.into())
    }
}

/// What became of a pass that a till showed.
enum Shown {
    Token(String, String),
    /// The owner sent it away.
    Away,
    /// Not from here.
    Unknown,
}

impl Inner {
    fn remember(&self, business: Uuid, register: Uuid) -> Result<(), DbError> {
        for (name, id) in [("business", business), ("register", register)] {
            Sql::query(
                &self.own,
                "INSERT INTO identity (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = ?2",
                vec![name.into(), pos_cloud_db::Value::Blob(id.as_bytes().to_vec())],
            )?;
        }
        Ok(())
    }

    fn shop(&self) -> Result<Option<(Uuid, Business)>, DbError> {
        let Some(id) = shop(&self.own)? else {
            return Ok(None);
        };
        let business = self.cloud.business(id)?;
        Ok(business.record()?.map(|_| (id, business)))
    }

    fn token(&self, pass: &Pass) -> String {
        let now = now_ms() / 1000;
        self.signer.sign(&Claims {
            sub: pass.device.to_string(),
            kind: "device".into(),
            iss: ISSUER.into(),
            iat: now,
            exp: now + TOKEN_SECS,
            business_id: Some(pass.business.to_string()),
            register_id: Some(pass.register.to_string()),
            device_id: Some(pass.device.to_string()),
        })
    }

    /// Gives a till its place. The device that had it before is sent away.
    fn admit(&self, till: &Newcomer) -> Result<Admitted, ShopError> {
        let none = || ShopError::Failed("the shop has not been made yet".into());
        let (business, shop) = self.shop()?.ok_or_else(none)?;
        let device = Uuid::now_v7();
        let now = now_ms();
        let placed = transaction(&*shop.db, || {
            let placed = db::ensure_register(
                &*shop.db,
                till.location,
                till.register_id,
                &till.name,
                till.code.as_deref(),
            )?
            .ok_or_else(|| DbError::Failed("the shop has no location yet".into()))?;
            if let Some(before) = db::active_device(&*shop.db, till.register_id)? {
                db::revoke_device(&*shop.db, before, now)?;
            }
            db::insert_device(
                &*shop.db,
                &db::NewDevice {
                    device_id: device,
                    register_id: till.register_id,
                    installation_id: till.installation,
                    app_version: &till.app_version,
                    os_info: Some(&till.os),
                    registered_by: self.identity.account,
                },
                now,
            )?;
            Ok::<_, DbError>(placed)
        })?;
        let pass = Pass {
            business,
            device,
            register: till.register_id,
            location: placed.location_id,
            name: till.name.clone(),
            code: placed.code.clone(),
            installation: till.installation,
        };
        Ok(Admitted {
            device_id: device,
            register_code: placed.code,
            location_id: placed.location_id,
            access_token: self.token(&pass),
            refresh_token: self.identity.sealed(&pass),
            expires_in: TOKEN_SECS,
        })
    }

    /// A till that proves it knows the code is let in, once.
    fn join(&self, asked: &JoinRequest) -> Result<Joined, Refused> {
        let certificate = self.identity.fingerprint();
        let (code, live) = {
            let mut inviting = held(&self.inviting);
            inviting.take_if(|i| i.until <= now_ms());
            let now = inviting.as_mut().ok_or(Refused::Code)?;
            if !now.code.joins_is(&certificate, asked) {
                now.wrong += 1;
                if now.wrong >= WRONG {
                    tracing::warn!("too many wrong codes: the code was taken back");
                    *inviting = None;
                }
                return Err(Refused::Code);
            }
            let code = (now.code.clone(), now.live);
            // Used, whatever becomes of it.
            *inviting = None;
            code
        };
        let till = &asked.till;
        let (business, shop) = self.shop()?.ok_or_else(|| ShopError::Failed("no shop".into()))?;
        let again = till.business_id == business;
        if again && is_itself(&self.own, till.register_id)? {
            return Err(Refused::Itself);
        }
        let register_id = if again { till.register_id } else { Uuid::now_v7() };
        let register_name = if till.register_name.trim().is_empty() {
            format!("Till {}", db::devices(&*shop.db)?.len() + 1)
        } else {
            till.register_name.trim().to_owned()
        };
        let admitted = self.admit(&Newcomer {
            register_id,
            name: register_name.clone(),
            code: again.then(|| till.register_code.clone()),
            location: None,
            installation: till.installation_id,
            app_version: till.app_version.clone(),
            os: till.os.clone(),
        })?;
        let name = shop.record()?.map(|b| b.name).unwrap_or_default();
        tracing::info!(register = %admitted.register_code, again, "a till joined the shop");
        Ok(Joined {
            proof: code.answers(&certificate, &asked.nonce),
            business_id: business,
            business_name: name,
            again,
            device_id: admitted.device_id,
            register_id,
            register_name,
            register_code: admitted.register_code,
            location_id: admitted.location_id,
            access_token: admitted.access_token,
            refresh_token: admitted.refresh_token,
            expires_in: admitted.expires_in,
            epoch: self.identity.epoch.to_string(),
            live,
        })
    }

    /// A new token for a till that shows its pass.
    fn show(&self, pass: &str) -> Result<Shown, ShopError> {
        let Some(till) = self.identity.opened(pass) else {
            return Ok(Shown::Unknown);
        };
        let Some((business, shop)) = self.shop()? else {
            return Ok(Shown::Unknown);
        };
        if till.business != business {
            return Ok(Shown::Unknown);
        }
        match db::device_seen(&*shop.db, till.device, now_ms())? {
            Some(true) => {}
            Some(false) => return Ok(Shown::Away),
            // It joined after the backup that this main till came back from.
            None => {
                let now = now_ms();
                transaction(&*shop.db, || {
                    db::ensure_register(
                        &*shop.db,
                        Some(till.location),
                        till.register,
                        &till.name,
                        Some(&till.code),
                    )?;
                    if let Some(before) = db::active_device(&*shop.db, till.register)? {
                        db::revoke_device(&*shop.db, before, now)?;
                    }
                    db::insert_device(
                        &*shop.db,
                        &db::NewDevice {
                            device_id: till.device,
                            register_id: till.register,
                            installation_id: till.installation,
                            app_version: "",
                            os_info: None,
                            registered_by: self.identity.account,
                        },
                        now,
                    )
                })?;
                tracing::info!(register = %till.code, "a till that the backup did not know is back");
            }
        }
        Ok(Shown::Token(self.token(&till), self.identity.epoch.to_string()))
    }

    /// A till leaves by itself. A pass that is not from here changes nothing.
    fn gives_back(&self, pass: &str) -> Result<(), ShopError> {
        let (Some(till), Some((business, shop))) = (self.identity.opened(pass), self.shop()?) else {
            return Ok(());
        };
        if till.business == business && !is_itself(&self.own, till.register)? {
            transaction(&*shop.db, || db::revoke_device(&*shop.db, till.device, now_ms()))?;
            tracing::info!(register = %till.code, "a till left the shop");
        }
        Ok(())
    }

    fn copy_to(&self, to: &Path) -> Result<Vec<PathBuf>, ShopError> {
        let mut out = Vec::new();
        let mut copy = |from: &dyn Sql, name: String| -> Result<(), ShopError> {
            let at = to.join(&name);
            let text = at.to_string_lossy().replace('\'', "''");
            from.script(&format!("VACUUM INTO '{text}'"))?;
            out.push(at);
            Ok(())
        };
        copy(&self.own, OWN.into())?;
        copy(self.cloud.directory(), DIRECTORY.into())?;
        if let Some((id, shop)) = self.shop()? {
            copy(&*shop.db, format!("{id}.sqlite"))?;
        }
        Ok(out)
    }
}

/// Whether a file in a backup is one of the main till's.
pub fn is_its_file(name: &str) -> bool {
    name == OWN
        || name == DIRECTORY
        || name
            .strip_suffix(".sqlite")
            .is_some_and(|id| id.parse::<Uuid>().is_ok())
}

/// The ports a main till may listen on.
pub fn ports() -> impl Iterator<Item = u16> {
    (0..PORTS).map(|n| PORT + n)
}
