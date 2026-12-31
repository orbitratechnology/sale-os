//! The cloud API over HTTPS.

use pos_application::link::{
    CloudAccount, CloudBusiness, DeviceRegistration, LinkError, NewCloudBusiness, OwnerSession, Registered,
};
use pos_application::sync::TransportError;
use pos_domain::Secret;
use pos_sync::backups::{BackupProgress, CloudBackup, NewBackup};
use pos_sync::pull::{BootstrapPage, ChangesResponse, ReplayPage};
use pos_sync::reports::{GroupBy, SalesReport};
use pos_sync::{PushRequest, PushResponse};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use uuid::Uuid;

/// How long 4 MiB may take: a shop's line can be slow, and a piece is sent whole or not at all.
const PIECE_TIMEOUT: Duration = Duration::from_secs(300);

/// One cloud, at `base_url` (e.g. `https://api.example.com`).
#[derive(Clone)]
pub struct CloudClient {
    http: reqwest::Client,
    /// Changes when the shop's main till has another address.
    base: Arc<RwLock<String>>,
    app_version: String,
}

/// A refresh's result. Never logged.
pub struct DeviceTokens {
    pub access_token: Secret<String>,
    pub refresh_token: Secret<String>,
    pub expires_in: i64,
    /// The main till's: another one once it came back from a backup.
    pub epoch: Option<String>,
}

/// A failed call: the status and the problem's `code`, or no answer at all.
#[derive(Debug)]
enum Failure {
    Network {
        timeout: bool,
    },
    Status {
        status: StatusCode,
        code: Option<String>,
        min_version: Option<String>,
    },
    Decode(String),
}

impl CloudClient {
    pub fn new(base_url: &str, app_version: &str) -> Result<Self, String> {
        check_base_url(base_url)?;
        // TLS with the `ring` provider and the operating system's certificate store.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            // The API never redirects; following one could send a token somewhere else.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self::with(http, base_url, app_version))
    }

    /// The shop's main till (ADR-041): it speaks the same API, and is known by its certificate alone.
    pub fn of_main_till(main: &crate::shop::MainTill, app_version: &str) -> Result<Self, String> {
        Ok(Self::with(
            crate::shop::pinned(main.certificate)?,
            &main.url(),
            app_version,
        ))
    }

    fn with(http: reqwest::Client, base_url: &str, app_version: &str) -> Self {
        Self {
            http,
            base: Arc::new(RwLock::new(base_url.trim_end_matches('/').to_owned())),
            app_version: app_version.to_owned(),
        }
    }

    /// The main till was found at another address: every copy of this client goes there now.
    pub fn move_to(&self, main: &crate::shop::MainTill) {
        *self.base.write().unwrap_or_else(PoisonError::into_inner) = main.url();
    }

    fn request(&self, method: Method, path: &str, token: Option<&Secret<String>>) -> RequestBuilder {
        let mut r = self
            .http
            .request(
                method,
                format!(
                    "{}{path}",
                    self.base.read().unwrap_or_else(PoisonError::into_inner)
                ),
            )
            .header("x-app-version", &self.app_version);
        if let Some(t) = token {
            r = r.bearer_auth(t.expose());
        }
        r
    }

    async fn send<T: DeserializeOwned>(&self, r: RequestBuilder) -> Result<(StatusCode, T), Failure> {
        let (status, bytes) = self.answer(r).await?;
        let body = if bytes.is_empty() {
            b"null".as_slice()
        } else {
            &bytes
        };
        serde_json::from_slice(body)
            .map(|v| (status, v))
            .map_err(|e| Failure::Decode(e.to_string()))
    }

    /// The body of a call that worked.
    async fn answer(&self, r: RequestBuilder) -> Result<(StatusCode, Vec<u8>), Failure> {
        let res: Response = r.send().await.map_err(|e| Failure::Network {
            timeout: e.is_timeout(),
        })?;
        let status = res.status();
        let bytes = res.bytes().await.map_err(|e| Failure::Network {
            timeout: e.is_timeout(),
        })?;
        if status.is_success() {
            return Ok((status, bytes.to_vec()));
        }
        let problem: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Err(Failure::Status {
            status,
            code: problem["code"].as_str().map(str::to_owned),
            min_version: problem["details"]["minVersion"].as_str().map(str::to_owned),
        })
    }

    // ---------- the device ----------

    pub async fn push(
        &self,
        token: &Secret<String>,
        req: &PushRequest,
    ) -> Result<PushResponse, TransportError> {
        let r = self
            .request(Method::POST, "/v1/sync/events", Some(token))
            .json(req);
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    pub async fn changes(
        &self,
        token: &Secret<String>,
        cursor: Option<&str>,
        limit: u32,
        unsent: Option<u64>,
    ) -> Result<ChangesResponse, TransportError> {
        let mut r = self
            .request(Method::GET, "/v1/sync/changes", Some(token))
            .query(&[("limit", limit)]);
        if let Some(c) = cursor {
            r = r.query(&[("cursor", c)]);
        }
        if let Some(n) = unsent {
            r = r.query(&[("unsent", n)]);
        }
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    /// `GET /v1/reports/sales` with the device's token (its own business).
    pub async fn sales_report(
        &self,
        token: &Secret<String>,
        from: &str,
        to: &str,
        group_by: GroupBy,
    ) -> Result<SalesReport, TransportError> {
        let by = match group_by {
            GroupBy::Day => "day",
            GroupBy::Register => "register",
            GroupBy::Tender => "tender",
        };
        let r = self
            .request(Method::GET, "/v1/reports/sales", Some(token))
            .query(&[("from", from), ("to", to), ("groupBy", by)]);
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    pub async fn bootstrap(
        &self,
        token: &Secret<String>,
        page: Option<&str>,
    ) -> Result<BootstrapPage, TransportError> {
        let mut r = self.request(Method::GET, "/v1/sync/bootstrap", Some(token));
        if let Some(p) = page {
            r = r.query(&[("page", p)]);
        }
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    /// `GET /v1/sync/replay`: this register's own events after `after` (E19-T03).
    /// The last of this register's events that the server has.
    pub async fn ack(&self, access: &Secret<String>) -> Result<u64, TransportError> {
        let r = self.request(Method::GET, "/v1/sync/ack", Some(access));
        let (_, v): (_, Value) = self.send(r).await.map_err(transport)?;
        v["ackSequence"]
            .as_u64()
            .ok_or_else(|| TransportError::Decode("no ackSequence".into()))
    }

    pub async fn replay(
        &self,
        token: &Secret<String>,
        after: u64,
        limit: u32,
    ) -> Result<ReplayPage, TransportError> {
        let r = self
            .request(Method::GET, "/v1/sync/replay", Some(token))
            .query(&[("after", after), ("limit", u64::from(limit))]);
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    /// `POST /v1/backups`: this backup is coming, or goes on; the answer says which piece is next.
    pub async fn start_backup(
        &self,
        token: &Secret<String>,
        new: &NewBackup,
    ) -> Result<BackupProgress, TransportError> {
        let r = self.request(Method::POST, "/v1/backups", Some(token)).json(new);
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    /// `PUT /v1/backups/{id}/pieces/{n}`.
    pub async fn send_backup_piece(
        &self,
        token: &Secret<String>,
        backup_id: &str,
        n: u64,
        piece: Vec<u8>,
    ) -> Result<BackupProgress, TransportError> {
        let r = self
            .request(Method::PUT, &piece_path(backup_id, n), Some(token))
            .header("content-type", "application/octet-stream")
            .timeout(PIECE_TIMEOUT)
            .body(piece);
        self.send(r).await.map(|(_, v)| v).map_err(transport)
    }

    /// `GET /v1/backups`: this register's own.
    pub async fn backups(&self, token: &Secret<String>) -> Result<Vec<CloudBackup>, TransportError> {
        self.list_backups(token, None).await.map_err(transport)
    }

    /// `GET /v1/backups/{id}/pieces/{n}` of one of this register's own.
    pub async fn backup_piece(
        &self,
        token: &Secret<String>,
        backup_id: &str,
        n: u64,
    ) -> Result<Vec<u8>, TransportError> {
        self.get_piece(token, None, backup_id, n).await.map_err(transport)
    }

    /// Every till's backups in a business of the owner's.
    pub async fn owner_backups(
        &self,
        owner: &OwnerSession,
        business: Uuid,
    ) -> Result<Vec<CloudBackup>, LinkError> {
        self.list_backups(&owner.token, Some(business))
            .await
            .map_err(link)
    }

    /// A piece of one of them.
    pub async fn owner_backup_piece(
        &self,
        owner: &OwnerSession,
        business: Uuid,
        backup_id: &str,
        n: u64,
    ) -> Result<Vec<u8>, LinkError> {
        self.get_piece(&owner.token, Some(business), backup_id, n)
            .await
            .map_err(link)
    }

    async fn list_backups(
        &self,
        token: &Secret<String>,
        business: Option<Uuid>,
    ) -> Result<Vec<CloudBackup>, Failure> {
        let mut r = self.request(Method::GET, "/v1/backups", Some(token));
        if let Some(b) = business {
            r = r.query(&[("businessId", b)]);
        }
        self.send(r).await.map(|(_, v)| v)
    }

    async fn get_piece(
        &self,
        token: &Secret<String>,
        business: Option<Uuid>,
        backup_id: &str,
        n: u64,
    ) -> Result<Vec<u8>, Failure> {
        let mut r = self
            .request(Method::GET, &piece_path(backup_id, n), Some(token))
            .timeout(PIECE_TIMEOUT);
        if let Some(b) = business {
            r = r.query(&[("businessId", b)]);
        }
        self.answer(r).await.map(|(_, bytes)| bytes)
    }

    /// Rotates the refresh token (the old one is spent the moment the cloud answers).
    pub async fn refresh(&self, refresh_token: &Secret<String>) -> Result<DeviceTokens, TransportError> {
        let r = self
            .request(Method::POST, "/v1/auth/device/refresh", None)
            .json(&json!({"refreshToken": refresh_token.expose()}));
        let (_, v): (_, Value) = self.send(r).await.map_err(|f| match f {
            // An unknown or expired refresh token cannot recover either: link again.
            Failure::Status {
                status: StatusCode::UNAUTHORIZED,
                ..
            } => TransportError::DeviceRevoked,
            other => transport(other),
        })?;
        tokens(&v).ok_or_else(|| TransportError::Decode("refresh reply".into()))
    }

    /// Gives this till's place at its main till back.
    pub async fn leave_the_shop(&self, pass: &Secret<String>) -> Result<(), TransportError> {
        let r = self
            .request(Method::POST, "/shop/leave", None)
            .json(&json!({"refreshToken": pass.expose()}))
            .timeout(Duration::from_secs(5));
        self.answer(r).await.map(drop).map_err(transport)
    }
}

fn piece_path(backup_id: &str, n: u64) -> String {
    format!("/v1/backups/{backup_id}/pieces/{n}")
}

/// E19-T05: tokens and passwords only travel over TLS. Plain HTTP is allowed to this
/// computer alone (development and tests).
pub(crate) fn check_base_url(base_url: &str) -> Result<(), String> {
    let lower = base_url.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(());
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return Err(format!("the cloud address must start with https:// ({base_url})"));
    };
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    if matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        Ok(())
    } else {
        Err(format!(
            "the cloud address must use https:// (plain http is only for this computer): {base_url}"
        ))
    }
}

fn tokens(v: &Value) -> Option<DeviceTokens> {
    Some(DeviceTokens {
        access_token: Secret::new(v["accessToken"].as_str()?.to_owned()),
        refresh_token: Secret::new(v["refreshToken"].as_str()?.to_owned()),
        expires_in: v["expiresIn"].as_i64()?,
        epoch: v["epoch"].as_str().map(str::to_owned),
    })
}

/// How a failed device call reads to the sync worker.
fn transport(f: Failure) -> TransportError {
    match f {
        Failure::Network { timeout: true } => TransportError::Timeout,
        Failure::Network { timeout: false } => TransportError::Offline,
        Failure::Decode(d) => TransportError::Decode(d),
        Failure::Status {
            status,
            code,
            min_version,
        } => match (status.as_u16(), code.as_deref()) {
            (401, Some("SYNC_DEVICE_REVOKED")) => TransportError::DeviceRevoked,
            (401, _) => TransportError::Unauthorized,
            (426, _) => TransportError::UpgradeRequired {
                min_version: min_version.unwrap_or_default(),
            },
            (s, _) => TransportError::Server { status: s, code },
        },
    }
}

/// How a failed owner call reads to the link wizard.
fn link(f: Failure) -> LinkError {
    match f {
        Failure::Network { .. } => LinkError::Offline,
        Failure::Decode(d) => LinkError::Other(format!("unreadable reply from the cloud: {d}")),
        Failure::Status { status, code, .. } => match (status.as_u16(), code.as_deref()) {
            (401, Some("AUTH_CREDENTIALS_INVALID")) => LinkError::CredentialsInvalid,
            (401, _) => LinkError::SignInAgain,
            (429, _) => LinkError::RateLimited,
            (409, Some("SYNC_BUSINESS_ID_TAKEN")) => LinkError::BusinessTaken,
            (409, Some("SYNC_REGISTER_IN_USE")) => LinkError::RegisterInUse,
            (404, _) => LinkError::NotFound,
            (426, _) => LinkError::UpgradeRequired,
            (s, _) if s >= 500 => LinkError::Offline,
            (s, c) => LinkError::Other(format!("the cloud answered {s} {}", c.unwrap_or(""))),
        },
    }
}

#[async_trait::async_trait]
impl CloudAccount for CloudClient {
    async fn login(&self, email: &str, password: &Secret<String>) -> Result<OwnerSession, LinkError> {
        let r = self
            .request(Method::POST, "/v1/auth/login", None)
            .json(&json!({"email": email, "password": password.expose()}));
        let (_, v): (_, Value) = self.send(r).await.map_err(link)?;
        owner_session(&v).ok_or_else(|| LinkError::Other("no token in the sign-in reply".into()))
    }

    async fn businesses(&self, owner: &OwnerSession) -> Result<Vec<CloudBusiness>, LinkError> {
        let r = self.request(Method::GET, "/v1/businesses", Some(&owner.token));
        let (_, v): (_, Vec<Value>) = self.send(r).await.map_err(link)?;
        Ok(v.iter().filter_map(business).collect())
    }

    async fn create_business(&self, owner: &OwnerSession, b: &NewCloudBusiness) -> Result<(), LinkError> {
        let r = self.request(Method::POST, "/v1/businesses", Some(&owner.token)).json(&json!({
            "businessId": b.business_id, "name": b.name, "countryCode": b.country_code, "timezone": b.timezone,
            "currencyCode": b.currency_code, "currencyExponent": b.currency_exponent,
            "pricesIncludeTax": b.prices_include_tax,
        }));
        self.send::<Value>(r).await.map(|_| ()).map_err(link)
    }

    async fn register_device(
        &self,
        owner: &OwnerSession,
        d: &DeviceRegistration,
    ) -> Result<Registered, LinkError> {
        let mut body = json!({
            "businessId": d.business_id, "registerId": d.register_id, "registerName": d.register_name,
            "installationId": d.installation_id, "appVersion": d.app_version, "osInfo": std::env::consts::OS,
            "replaceExisting": d.replace_existing,
        });
        if let Some(c) = &d.register_code {
            body["registerCode"] = json!(c);
        }
        if let Some((id, name)) = &d.location {
            body["locationId"] = json!(id);
            body["locationName"] = json!(name);
        }
        let r = self
            .request(Method::POST, "/v1/devices/register", Some(&owner.token))
            .json(&body);
        let (_, v): (_, Value) = self.send(r).await.map_err(link)?;
        registered(&v)
            .ok_or_else(|| LinkError::Other("no device id or credentials in the registration reply".into()))
    }
}

/// `POST /v1/auth/login` → the owner's session.
fn owner_session(v: &Value) -> Option<OwnerSession> {
    Some(OwnerSession {
        token: Secret::new(v["userAccessToken"].as_str()?.to_owned()),
    })
}

/// One `Business` of `GET /v1/businesses`; `None` when it lacks an id or a name.
fn business(b: &Value) -> Option<CloudBusiness> {
    Some(CloudBusiness {
        business_id: b["businessId"].as_str()?.parse().ok()?,
        name: b["name"].as_str()?.to_owned(),
        currency_code: b["currencyCode"].as_str().unwrap_or_default().to_owned(),
    })
}

/// `POST /v1/devices/register` → the new device and its credentials.
fn registered(v: &Value) -> Option<Registered> {
    let t = tokens(v)?;
    let uuid = |k: &str| v[k].as_str().and_then(|s| s.parse::<Uuid>().ok());
    Some(Registered {
        device_id: uuid("deviceId")?,
        access_token: t.access_token,
        expires_in: t.expires_in,
        refresh_token: t.refresh_token,
        register_code: v["registerCode"].as_str().unwrap_or_default().to_owned(),
        location_id: uuid("locationId").unwrap_or_default(),
    })
}

#[cfg(test)]
mod base_url {
    use super::check_base_url;

    #[test]
    fn https_only_except_this_computer() {
        assert!(check_base_url("https://api.example.com").is_ok());
        assert!(check_base_url("HTTPS://api.example.com/").is_ok());
        assert!(check_base_url("http://127.0.0.1:8080").is_ok());
        assert!(check_base_url("http://localhost:3000/").is_ok());
        assert!(check_base_url("http://[::1]:9000").is_ok());
        assert!(check_base_url("http://api.example.com").is_err());
        assert!(check_base_url("http://127.0.0.1.evil.example:80").is_err());
        assert!(check_base_url("http://localhost.evil.example").is_err());
        assert!(check_base_url("ftp://api.example.com").is_err());
        assert!(check_base_url("api.example.com").is_err());
    }
}

#[cfg(test)]
mod spec_examples {
    //! E16-T06: what this client reads from each reply, against the examples in the contract
    //! (`contracts/openapi/pos-cloud.v1.yaml`, themselves checked against their schemas by the
    //! cloud API's contract test).
    use super::*;
    use pos_sync::pull::{BootstrapPage, ChangesResponse, ReplayPage};
    use pos_sync::reports::SalesReport;
    use pos_sync::{AckResponse, PushResponse, ResultStatus};

    fn example(path: &str, method: &str, status: &str) -> Value {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/openapi/pos-cloud.v1.yaml"
        );
        let spec: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        spec["paths"][path][method]["responses"][status]["content"]["application/json"]["example"].clone()
    }

    fn typed<T: DeserializeOwned>(path: &str, method: &str, status: &str) -> T {
        serde_json::from_value(example(path, method, status))
            .unwrap_or_else(|e| panic!("{method} {path} {status}: {e}"))
    }

    #[test]
    fn the_owner_calls() {
        let login = owner_session(&example("/v1/auth/login", "post", "200")).expect("login");
        assert!(login.token.expose().starts_with("eyJ"));
        let list = example("/v1/businesses", "get", "200");
        let businesses: Vec<CloudBusiness> = list.as_array().unwrap().iter().filter_map(business).collect();
        assert_eq!(
            businesses.len(),
            list.as_array().unwrap().len(),
            "every business reads"
        );
        assert_eq!(
            (businesses[0].name.as_str(), businesses[0].currency_code.as_str()),
            ("Harbour Café", "GBP")
        );
        let r = registered(&example("/v1/devices/register", "post", "201")).expect("registration");
        assert_eq!((r.register_code.as_str(), r.expires_in), ("R02", 900));
        assert!(!r.location_id.is_nil() && !r.device_id.is_nil());
    }

    #[test]
    fn the_device_calls() {
        let t = tokens(&example("/v1/auth/device/refresh", "post", "200")).expect("refresh");
        assert_eq!(t.expires_in, 900);
        let push: PushResponse = typed("/v1/sync/events", "post", "200");
        assert_eq!(push.ack_sequence, 41);
        assert_eq!(push.results[1].status, ResultStatus::Conflict);
        let changes: ChangesResponse = typed("/v1/sync/changes", "get", "200");
        assert_eq!(changes.next_cursor, "v1:1208");
        // The snapshots inside are payloads the register applies.
        let c = &changes.changes[0];
        pos_sync::parse_payload(&c.event_type, c.schema_version, &c.snapshot).expect("a product.upserted v1");
        let page: BootstrapPage = typed("/v1/sync/bootstrap", "get", "200");
        assert!(page.next_page.is_some());
        let e = &page.entities[0];
        pos_sync::parse_payload(&e.event_type, e.schema_version, &e.snapshot).expect("a product.upserted v1");
        let replay: ReplayPage = typed("/v1/sync/replay", "get", "200");
        assert!(!replay.events.is_empty());
        let ack: AckResponse = typed("/v1/sync/ack", "get", "200");
        assert_eq!(ack.ack_sequence, 41);
        let report: SalesReport = typed("/v1/reports/sales", "get", "200");
        let started: BackupProgress = typed("/v1/backups", "post", "200");
        assert_eq!((started.have, started.complete), (0, false));
        let sent: BackupProgress = typed("/v1/backups/{backupId}/pieces/{n}", "put", "200");
        assert!(sent.complete);
        let kept: Vec<CloudBackup> = typed("/v1/backups", "get", "200");
        assert!(!kept.is_empty());
        assert!(report.completeness.fully_synchronized());
    }
}
