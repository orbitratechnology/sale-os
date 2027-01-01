//! The owner's own drive on the web as a place for backups: Google Drive and OneDrive.
//!
//! The owner signs in on their phone, with a short code that the till shows ("device flow", RFC
//! 8628), so no password is typed here. Sale OS sees only what it put there itself: the files it
//! made in Google Drive (`drive.file`), its own folder in OneDrive (`Files.ReadWrite.AppFolder`).
//! Only the refresh token is kept, in the keychain; nothing here logs it, a code or an address
//! that an upload goes to.
//!
//! A file goes up in pieces. When the line is cut, the upload goes on where the drive says it
//! stopped, also after the app was closed ([`Unfinished`]).

mod google;
mod microsoft;

use crate::client::check_base_url;
use pos_application::link::CredentialStore;
use pos_domain::Secret;
use reqwest::{RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Who runs the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Company {
    Google,
    Microsoft,
}

impl Company {
    pub const ALL: [Self; 2] = [Self::Google, Self::Microsoft];

    /// What its drive is called, in every language.
    pub fn drive(self) -> &'static str {
        match self {
            Self::Google => "Google Drive",
            Self::Microsoft => "OneDrive",
        }
    }
}

/// Where a company answers. Another place only in tests.
#[derive(Clone, Debug)]
pub struct Addresses {
    pub sign_in: String,
    pub api: String,
}

/// Sale OS as the company knows it (docs/drives.md).
#[derive(Clone)]
pub struct App {
    pub company: Company,
    client_id: String,
    /// Google gives an app on a device one, and says that it is no secret.
    client_secret: Option<String>,
    at: Addresses,
}

impl App {
    /// # Errors
    /// An address that is not HTTPS, unless it is this computer's own.
    pub fn new(
        company: Company,
        client_id: &str,
        client_secret: Option<&str>,
        at: Option<Addresses>,
    ) -> Result<Self, String> {
        let at = at.unwrap_or_else(|| match company {
            Company::Google => google::addresses(),
            Company::Microsoft => microsoft::addresses(),
        });
        for base in [&at.sign_in, &at.api] {
            check_base_url(base)?;
        }
        Ok(Self {
            company,
            client_id: client_id.trim().to_owned(),
            client_secret: client_secret.map(|s| s.trim().to_owned()),
            at,
        })
    }
}

/// Why something did not work.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DriveError {
    /// No connection, or no answer: later again.
    #[error("there is no connection to it")]
    Offline,
    /// The owner took the permission back, or it ran out.
    #[error("the owner has to sign in again")]
    SignIn,
    #[error("it is full")]
    Full,
    /// Too much was asked of it, or it has trouble of its own: later again.
    #[error("it is busy")]
    Busy,
    #[error("{0}")]
    Refused(String),
}

/// What the owner does on their phone.
#[derive(Clone, Debug)]
pub struct Code {
    /// Typed in on the page.
    pub user_code: String,
    pub page: String,
    pub lasts: Duration,
    /// How long to wait before asking whether it was done.
    pub every: Duration,
    device_code: Secret<String>,
}

/// What became of a code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Waiting,
    /// Asked too often: five seconds more from now on.
    Slower,
    Declined,
    /// Not used in time.
    Expired,
    SignedIn(Secret<String>),
}

/// A file there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// Remembers uploads that were cut off. The address of one lets nobody read anything: it takes
/// the rest of that one file.
pub trait Unfinished: Send + Sync {
    /// Where the upload of `file` goes on.
    fn of(&self, file: &str) -> Option<String>;
    /// `None`: it is done, or begins anew.
    fn keep(&self, file: &str, address: Option<&str>);
    /// So many bytes of so many are there.
    fn progress(&self, sent: u64, all: u64) {
        let _ = (sent, all);
    }
}

/// Tells a file from one of the same name that was written anew: its name, size and moment.
///
/// # Errors
/// It is not there.
pub fn which(name: &str, file: &Path) -> std::io::Result<String> {
    let about = std::fs::metadata(file)?;
    let written = about
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    Ok(format!("{name}#{}#{written}", about.len()))
}

/// How far an upload is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    /// All before this byte is there.
    To(u64),
    Done,
    /// The drive does not know the upload any more.
    Forgotten,
}

pub(crate) fn http() -> Result<reqwest::Client, String> {
    // TLS with the `ring` provider and the operating system's certificate store.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        // Followed by hand, so that a token goes nowhere else.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())
}

/// How long one piece may take on a slow line.
const PIECE_TIMEOUT: Duration = Duration::from_secs(300);
/// Tries of one piece before the upload waits for its next turn.
const TRIES: u32 = 4;

/// An answer that is no success, or none at all.
#[derive(Debug)]
struct Failure {
    status: Option<StatusCode>,
    /// The company's own word for it.
    code: String,
    says: String,
}

impl Failure {
    fn error(&self) -> DriveError {
        let Some(status) = self.status else {
            return DriveError::Offline;
        };
        const FULL: [&str; 4] = [
            "storageQuotaExceeded",
            "quotaExceeded",
            "quotaLimitReached",
            "insufficientStorage",
        ];
        if status.as_u16() == 507 || FULL.contains(&self.code.as_str()) {
            return DriveError::Full;
        }
        const BUSY: [&str; 4] = [
            "rateLimitExceeded",
            "userRateLimitExceeded",
            "activityLimitReached",
            "sharingRateLimitExceeded",
        ];
        if status == StatusCode::TOO_MANY_REQUESTS
            || status.is_server_error()
            || BUSY.contains(&self.code.as_str())
        {
            return DriveError::Busy;
        }
        if status == StatusCode::UNAUTHORIZED {
            return DriveError::SignIn;
        }
        DriveError::Refused(if self.says.is_empty() {
            format!("it answered {status}")
        } else {
            self.says.clone()
        })
    }
}

impl From<reqwest::Error> for Failure {
    fn from(_: reqwest::Error) -> Self {
        // Not its words: they hold the address, and that of an upload is nobody's business.
        Self {
            status: None,
            code: String::new(),
            says: String::new(),
        }
    }
}

async fn failure(res: Response) -> Failure {
    let status = Some(res.status());
    let body: Value = res
        .bytes()
        .await
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let error = &body["error"];
    // Google: `error.errors[0].reason`; Microsoft: `error.code`; both when signing in: `error`.
    let code = [
        &error["errors"][0]["reason"],
        &error["code"],
        error,
        &body["error_code"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .unwrap_or_default();
    let says = [&error["message"], &body["error_description"]]
        .into_iter()
        .find_map(Value::as_str)
        .unwrap_or_default();
    Failure {
        status,
        code: code.to_owned(),
        // The first line: Microsoft adds numbers for its own support.
        says: says.lines().next().unwrap_or_default().to_owned(),
    }
}

async fn success(r: RequestBuilder) -> Result<Response, Failure> {
    let res = r.send().await?;
    if res.status().is_success() {
        Ok(res)
    } else {
        Err(failure(res).await)
    }
}

async fn json(r: RequestBuilder) -> Result<Value, Failure> {
    let bytes = success(r).await?.bytes().await?;
    Ok(serde_json::from_slice(&bytes).unwrap_or_default())
}

/// Asks the company for a code to sign in with.
///
/// # Errors
/// [`DriveError`]: mostly no connection.
pub async fn sign_in(app: &App) -> Result<Code, DriveError> {
    let http = http().map_err(DriveError::Refused)?;
    let (address, scope) = match app.company {
        Company::Google => google::sign_in(&app.at),
        Company::Microsoft => microsoft::sign_in(&app.at),
    };
    let form = [("client_id", app.client_id.as_str()), ("scope", scope)];
    let v = json(http.post(address).form(&form))
        .await
        .map_err(|e| e.error())?;
    let text = |keys: &[&str]| keys.iter().find_map(|k| v[*k].as_str()).map(str::to_owned);
    let (Some(user_code), Some(page), Some(device_code)) = (
        text(&["user_code"]),
        text(&["verification_url", "verification_uri"]),
        text(&["device_code"]),
    ) else {
        return Err(DriveError::Refused("it gave no code".into()));
    };
    Ok(Code {
        user_code,
        page,
        lasts: Duration::from_secs(v["expires_in"].as_u64().unwrap_or(900)),
        every: Duration::from_secs(v["interval"].as_u64().unwrap_or(5)),
        device_code: Secret::new(device_code),
    })
}

fn token_form<'a>(app: &'a App, grant: &'a str, what: (&'a str, &'a str)) -> Vec<(&'a str, &'a str)> {
    let mut form = vec![("client_id", app.client_id.as_str()), ("grant_type", grant), what];
    form.extend(app.client_secret.as_deref().map(|s| ("client_secret", s)));
    form
}

fn token_address(app: &App) -> String {
    match app.company {
        Company::Google => google::token(&app.at),
        Company::Microsoft => microsoft::token(&app.at),
    }
}

/// Whether the owner has used the code by now.
///
/// # Errors
/// [`DriveError`]; without a connection it can be asked again.
pub async fn signed_in(app: &App, code: &Code) -> Result<Asked, DriveError> {
    const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
    let http = http().map_err(DriveError::Refused)?;
    let form = token_form(app, GRANT, ("device_code", code.device_code.expose()));
    match json(http.post(token_address(app)).form(&form)).await {
        Ok(v) => match v["refresh_token"].as_str() {
            Some(token) => Ok(Asked::SignedIn(Secret::new(token.to_owned()))),
            None => Err(DriveError::Refused("it gave no lasting permission".into())),
        },
        Err(e) => match e.code.as_str() {
            "authorization_pending" => Ok(Asked::Waiting),
            "slow_down" => Ok(Asked::Slower),
            "access_denied" | "authorization_declined" => Ok(Asked::Declined),
            "expired_token" | "bad_verification_code" => Ok(Asked::Expired),
            _ => Err(e.error()),
        },
    }
}

/// One person's drive, and what is in it of Sale OS.
pub struct DriveAccount {
    app: App,
    http: reqwest::Client,
    /// Keeps the refresh token.
    kept: Arc<dyn CredentialStore>,
    access: Mutex<Option<(Secret<String>, Instant)>>,
    /// Google's folder for the files.
    folder: Mutex<Option<String>>,
}

impl DriveAccount {
    /// # Errors
    /// No web client could be made.
    pub fn new(app: App, kept: Arc<dyn CredentialStore>) -> Result<Self, String> {
        Ok(Self {
            app,
            http: http()?,
            kept,
            access: Mutex::default(),
            folder: Mutex::default(),
        })
    }

    pub fn company(&self) -> Company {
        self.app.company
    }

    /// A token for the next calls, one refresh at a time. `not`: the drive did not take this one.
    async fn token(&self, not: Option<&Secret<String>>) -> Result<Secret<String>, DriveError> {
        let mut access = self.access.lock().await;
        if let Some((token, until)) = &*access
            && Some(token) != not
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        *access = None;
        // A keychain that is closed now opens later: no reason to sign in again.
        let kept = self
            .kept
            .get_refresh_token()
            .await
            .map_err(|e| DriveError::Refused(e.to_string()))?;
        let refresh = kept.ok_or(DriveError::SignIn)?;
        let form = token_form(&self.app, "refresh_token", ("refresh_token", refresh.expose()));
        let v = json(self.http.post(token_address(&self.app)).form(&form))
            .await
            .map_err(|e| match e.code.as_str() {
                "invalid_grant" | "interaction_required" => DriveError::SignIn,
                _ => e.error(),
            })?;
        // Microsoft gives a new one each time.
        if let Some(new) = v["refresh_token"].as_str().filter(|n| n != refresh.expose())
            && let Err(e) = self.kept.set_refresh_token(Secret::new(new.to_owned())).await
        {
            tracing::warn!(error = %e, "the drive's new token was not kept");
        }
        let token = v["access_token"]
            .as_str()
            .ok_or_else(|| DriveError::Refused("it gave no token".into()))?;
        let token = Secret::new(token.to_owned());
        let lasts = Duration::from_secs(v["expires_in"].as_u64().unwrap_or(3600));
        let until = Instant::now() + lasts.saturating_sub(Duration::from_secs(120));
        *access = Some((token.clone(), until));
        Ok(token)
    }

    /// Sends a request with the token; once more with a new one when it is not taken.
    async fn asked(&self, make: impl Fn(&reqwest::Client) -> RequestBuilder) -> Result<Response, Failure> {
        let mut not = None;
        loop {
            let token = self.token(not.as_ref()).await.map_err(|e| Failure {
                status: match e {
                    DriveError::Offline => None,
                    DriveError::SignIn => Some(StatusCode::UNAUTHORIZED),
                    DriveError::Busy => Some(StatusCode::SERVICE_UNAVAILABLE),
                    DriveError::Full | DriveError::Refused(_) => Some(StatusCode::BAD_REQUEST),
                },
                code: String::new(),
                says: e.to_string(),
            })?;
            let res = make(&self.http).bearer_auth(token.expose()).send().await?;
            if res.status() == StatusCode::UNAUTHORIZED && not.is_none() {
                not = Some(token);
                continue;
            }
            return Ok(res);
        }
    }

    async fn asked_json(&self, make: impl Fn(&reqwest::Client) -> RequestBuilder) -> Result<Value, Failure> {
        let res = self.asked(make).await?;
        if !res.status().is_success() {
            return Err(failure(res).await);
        }
        let bytes = res.bytes().await?;
        Ok(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// Whose drive it is, as the owner calls themselves there.
    ///
    /// # Errors
    /// [`DriveError`].
    pub async fn owner(&self) -> Result<Option<String>, DriveError> {
        let of = match self.app.company {
            Company::Google => self.google_owner().await,
            Company::Microsoft => self.microsoft_owner().await,
        };
        of.map_err(|e| e.error())
    }

    /// The files Sale OS put there.
    ///
    /// # Errors
    /// [`DriveError`].
    pub async fn files(&self) -> Result<Vec<DriveFile>, DriveError> {
        let all = match self.app.company {
            Company::Google => self.google_files().await,
            Company::Microsoft => self.microsoft_files().await,
        };
        all.map_err(|e| e.error())
    }

    /// Removes the files of this name; none is fine.
    ///
    /// # Errors
    /// [`DriveError`].
    pub async fn remove(&self, name: &str) -> Result<(), DriveError> {
        match self.app.company {
            Company::Google => self.google_remove(name, None).await,
            Company::Microsoft => self.microsoft_remove(name).await,
        }
        .map_err(|e| e.error())
    }

    /// Copies its file `name` to `to`.
    ///
    /// # Errors
    /// [`DriveError`].
    pub async fn get(&self, name: &str, to: &Path) -> Result<(), DriveError> {
        let res = match self.app.company {
            Company::Google => self.google_get(name).await,
            Company::Microsoft => self.microsoft_get(name).await,
        };
        let mut res = res.map_err(|e| e.error())?;
        let refused = |e: std::io::Error| DriveError::Refused(e.to_string());
        let mut file = std::fs::File::create(to).map_err(refused)?;
        while let Some(piece) = res.chunk().await.map_err(|_| DriveError::Offline)? {
            file.write_all(&piece).map_err(refused)?;
        }
        file.sync_all().map_err(refused)
    }

    /// Copies `from` there as `name`, in place of one of that name. An upload that was cut off goes
    /// on where it stopped.
    ///
    /// # Errors
    /// [`DriveError`]. What has arrived is not lost.
    pub async fn put(&self, name: &str, from: &Path, unfinished: &dyn Unfinished) -> Result<(), DriveError> {
        let refused = |e: std::io::Error| DriveError::Refused(e.to_string());
        let mut file = std::fs::File::open(from).map_err(refused)?;
        let all = file.metadata().map_err(refused)?.len();
        let which = which(name, from).map_err(refused)?;

        let mut going_on = None;
        if let Some(address) = unfinished.of(&which) {
            match self.how_far(&address, all).await.map_err(|e| e.error())? {
                Sent::Done => return self.arrived(name, &which, unfinished).await,
                Sent::To(at) => going_on = Some((address, at)),
                Sent::Forgotten => {}
            }
        }
        let mut anew = false;
        let (mut address, mut at) = match going_on {
            Some(there) => there,
            None => (self.begin(name, all, &which, unfinished).await?, 0),
        };
        let mut tries = 0;
        loop {
            unfinished.progress(at, all);
            let mut piece = vec![0; usize::try_from((all - at).min(self.piece())).unwrap_or(0)];
            file.seek(SeekFrom::Start(at)).map_err(refused)?;
            file.read_exact(&mut piece).map_err(refused)?;
            let sent = match self.send_piece(&address, at, piece, all).await {
                Ok(sent) => Ok(sent),
                Err(e) if matches!(e.error(), DriveError::Offline | DriveError::Busy) && tries < TRIES => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(500) * 2_u32.pow(tries)).await;
                    // Some of the piece may have arrived.
                    match self.how_far(&address, all).await {
                        Err(e) if matches!(e.error(), DriveError::Offline | DriveError::Busy) => continue,
                        sent => sent,
                    }
                }
                e => e,
            };
            match sent.map_err(|e| e.error())? {
                Sent::Done => return self.arrived(name, &which, unfinished).await,
                Sent::To(next) => {
                    if next > at {
                        tries = 0;
                    } else {
                        tries += 1;
                        if tries > TRIES {
                            return Err(DriveError::Busy);
                        }
                    }
                    at = next.min(all);
                }
                Sent::Forgotten if anew => return Err(DriveError::Busy),
                Sent::Forgotten => {
                    anew = true;
                    address = self.begin(name, all, &which, unfinished).await?;
                    at = 0;
                }
            }
        }
    }

    /// How much is sent at once: what the company wants it to be a multiple of, some times.
    fn piece(&self) -> u64 {
        match self.app.company {
            Company::Google => 16 * google::STEP,
            Company::Microsoft => 10 * microsoft::STEP,
        }
    }

    async fn begin(
        &self,
        name: &str,
        all: u64,
        which: &str,
        unfinished: &dyn Unfinished,
    ) -> Result<String, DriveError> {
        let address = match self.app.company {
            Company::Google => self.google_begin(name, all).await,
            Company::Microsoft => self.microsoft_begin(name).await,
        }
        .map_err(|e| e.error())?;
        // Where a till's backups go is not for others to read on the way.
        check_base_url(&address).map_err(|_| DriveError::Refused("its address is not safe".into()))?;
        unfinished.keep(which, Some(&address));
        Ok(address)
    }

    async fn how_far(&self, address: &str, all: u64) -> Result<Sent, Failure> {
        match self.app.company {
            Company::Google => self.google_piece(address, None, all).await,
            Company::Microsoft => self.microsoft_how_far(address, all).await,
        }
    }

    async fn send_piece(&self, address: &str, at: u64, piece: Vec<u8>, all: u64) -> Result<Sent, Failure> {
        match self.app.company {
            Company::Google => self.google_piece(address, Some((at, piece)), all).await,
            Company::Microsoft => self.microsoft_piece(address, at, piece, all).await,
        }
    }

    async fn arrived(&self, name: &str, which: &str, unfinished: &dyn Unfinished) -> Result<(), DriveError> {
        // Google keeps several files of one name.
        if self.app.company == Company::Google {
            self.google_only_newest(name).await.map_err(|e| e.error())?;
        }
        // Forgotten last: when the line goes down just before, the next try finds that all is there and
        // does not send it again.
        unfinished.keep(which, None);
        Ok(())
    }
}
