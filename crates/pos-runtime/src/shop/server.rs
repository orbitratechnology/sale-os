//! The main till at work on this computer.

use pos_application::link::{NewCloudBusiness, Registered};
use pos_domain::Secret;
use pos_shop_server::{NewShop, Newcomer, Options, ShopServer};
use pos_sync::shop::JoinCode;
use pos_sync_http::shop::MainTill;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Whether this device can be the main till: a computer can, that stays on while the shop is open.
pub const POSSIBLE: bool = true;

/// Its files in a backup are known by this one.
pub const OWN: &str = "main-till.sqlite";

pub struct Main(ShopServer);

/// This till itself, for its own place in the shop.
pub struct Itself {
    pub business: Uuid,
    pub register_id: Uuid,
    pub name: String,
    pub code: String,
    pub location: Uuid,
    pub installation: Uuid,
}

impl Main {
    pub async fn start(
        dir: &Path,
        key: Option<String>,
        anew: bool,
        alone: bool,
        port: Option<u16>,
    ) -> Result<Self, String> {
        ShopServer::start(Options {
            dir: dir.to_owned(),
            key,
            app_version: env!("CARGO_PKG_VERSION").into(),
            anew,
            alone,
            port,
        })
        .await
        .map(Self)
        .map_err(|e| e.to_string())
    }

    /// Ends it, and waits until its files are closed.
    pub async fn stop(self) {
        self.0.stop().await;
    }

    /// Where this till itself reaches it.
    pub fn here(&self) -> MainTill {
        MainTill {
            address: "127.0.0.1".into(),
            port: self.0.port(),
            certificate: self.0.fingerprint(),
        }
    }

    pub fn epoch(&self) -> String {
        self.0.epoch().to_string()
    }

    pub async fn make(&self, b: &NewCloudBusiness) -> Result<(), String> {
        let shop = NewShop {
            business_id: b.business_id,
            name: b.name.clone(),
            country_code: b.country_code.clone(),
            timezone: b.timezone.clone(),
            currency_code: b.currency_code.clone(),
            currency_exponent: b.currency_exponent,
            prices_include_tax: b.prices_include_tax,
        };
        self.0.make(&shop).await.map_err(|e| e.to_string())
    }

    pub fn admit_itself(&self, me: Itself) -> Result<Registered, String> {
        let till = Newcomer {
            register_id: me.register_id,
            name: me.name,
            code: Some(me.code),
            location: Some(me.location),
            installation: me.installation,
            app_version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
        };
        let a = self
            .0
            .admit_itself(me.business, till)
            .map_err(|e| e.to_string())?;
        Ok(Registered {
            device_id: a.device_id,
            access_token: Secret::new(a.access_token),
            expires_in: a.expires_in,
            refresh_token: Secret::new(a.refresh_token),
            register_code: a.register_code,
            location_id: a.location_id,
        })
    }

    pub fn invite(&self, live: bool) -> Result<(JoinCode, i64), String> {
        self.0.invite(live).map_err(|e| e.to_string())
    }

    /// The code that is good now.
    pub fn invited(&self) -> Option<(JoinCode, i64)> {
        self.0.invited()
    }

    pub fn take_back(&self) {
        self.0.take_back();
    }

    pub fn tills(&self) -> Result<Vec<super::Till>, String> {
        let all = self.0.tills().map_err(|e| e.to_string())?;
        Ok(all
            .into_iter()
            .map(|t| super::Till {
                device_id: t.device_id,
                register_id: t.register_id,
                name: t.name,
                code: t.code,
                os: t.os.unwrap_or_default(),
                joined_at: t.joined_at,
                last_seen_at: t.last_seen_at,
            })
            .collect())
    }

    /// How many of a till's events are there, and which one is number `n`.
    pub fn has(&self, register: Uuid, n: u64) -> Result<(u64, Option<Uuid>), String> {
        self.0.has(register, n).map_err(|e| e.to_string())
    }

    pub fn send_away(&self, device: Uuid) -> Result<bool, String> {
        self.0.send_away(device).map_err(|e| e.to_string())
    }

    pub fn copy_to(&self, dir: &Path) -> Result<Vec<PathBuf>, String> {
        self.0.copy_to(dir).map_err(|e| e.to_string())
    }
}
