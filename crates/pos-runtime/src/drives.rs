//! The owner's drive on the web as one more place for backups ([`crate::places`]): Google Drive or
//! OneDrive, signed in to with a code on the owner's phone (docs/drives.md). Only encrypted backups go
//! there. The permission is kept in the keychain, one for each place.
//!
//! An upload that was cut off goes on where it stopped, also after a restart: `drive-uploads.json`
//! remembers which file it was and where the drive takes the rest.

use crate::far_folder::{FarFolder, FolderFile};
use pos_application::link::{CredentialStore, LinkError};
use pos_domain::Secret;
use pos_sync_http::drives::{self, Asked, Code, DriveAccount, DriveError, Unfinished};
use pos_sync_http::{KeychainCredentials, MemoryCredentials};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use pos_sync_http::drives::{Addresses, App as DriveApp, Company};

/// The drive a till is brought back from, before there is a till: its permission is in memory only.
pub(crate) const GUEST: &str = "guest";

/// Where the permissions are kept, one for each place.
pub trait DriveKeys: Send + Sync {
    fn of(&self, place: &str) -> Arc<dyn CredentialStore>;
}

/// The system's keychain, for the till in one data folder.
struct Keychain(String);

impl DriveKeys for Keychain {
    fn of(&self, place: &str) -> Arc<dyn CredentialStore> {
        Arc::new(KeychainCredentials {
            service: "sale-os.drive".into(),
            account: format!("{}#{place}", self.0),
        })
    }
}

/// In memory only (tests).
#[derive(Default)]
pub struct MemoryDriveKeys(Mutex<HashMap<String, Arc<MemoryCredentials>>>);

impl DriveKeys for MemoryDriveKeys {
    fn of(&self, place: &str) -> Arc<dyn CredentialStore> {
        held(&self.0).entry(place.to_owned()).or_default().clone()
    }
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a stand-in answers, to look at the screens without being registered (docs/drives.md). Not in
/// what people install.
fn stand_in(name: &str) -> Option<Addresses> {
    let base = std::env::var(name).ok().filter(|_| cfg!(debug_assertions))?;
    Some(Addresses {
        sign_in: format!("{base}/sign-in"),
        api: format!("{base}/api"),
    })
}

/// The companies this app was registered with, from the build; while working on it, from the
/// environment.
fn registered() -> Vec<DriveApp> {
    let given = |name: &str, built: Option<&str>| {
        std::env::var(name)
            .ok()
            .or_else(|| built.map(str::to_owned))
            .filter(|v| !v.trim().is_empty())
    };
    let google = given("POS_GOOGLE_CLIENT_ID", option_env!("POS_GOOGLE_CLIENT_ID"));
    let secret = given(
        "POS_GOOGLE_CLIENT_SECRET",
        option_env!("POS_GOOGLE_CLIENT_SECRET"),
    );
    let microsoft = given("POS_ONEDRIVE_CLIENT_ID", option_env!("POS_ONEDRIVE_CLIENT_ID"));
    [
        google.map(|id| DriveApp::new(Company::Google, &id, secret.as_deref(), stand_in("POS_GOOGLE_AT"))),
        microsoft.map(|id| DriveApp::new(Company::Microsoft, &id, None, stand_in("POS_ONEDRIVE_AT"))),
    ]
    .into_iter()
    .flatten()
    .filter_map(|app| {
        app.inspect_err(|e| tracing::error!(error = %e, "a drive cannot be used"))
            .ok()
    })
    .collect()
}

/// A sign-in that waits for the owner.
struct SigningIn {
    app: DriveApp,
    code: Code,
    every: Duration,
    until: Instant,
    /// Again for this place, or for a new one.
    place: Option<String>,
}

/// What became of a sign-in by now.
pub(crate) enum Step {
    Waiting,
    Declined,
    Expired,
    Done(SignedIn),
}

/// The owner agreed.
pub(crate) struct SignedIn {
    pub company: Company,
    /// Whose drive it is, shortened: it is written beside the place.
    pub owner: Option<String>,
    pub place: Option<String>,
    token: Secret<String>,
}

/// Enough of an address to know it again, and no more: the list of places is not encrypted.
fn shortened(owner: &str) -> String {
    match owner.split_once('@') {
        Some((name, at)) if name.chars().count() > 3 => {
            let start: String = name.chars().take(2).collect();
            format!("{start}…@{at}")
        }
        _ => owner.to_owned(),
    }
}

struct Registered {
    apps: Vec<DriveApp>,
    keys: Arc<dyn DriveKeys>,
}

pub(crate) struct Drives {
    with: Mutex<Registered>,
    accounts: Mutex<HashMap<String, Arc<DriveAccount>>>,
    signing_in: tokio::sync::Mutex<Option<SigningIn>>,
    guest: Arc<MemoryCredentials>,
    pub uploads: Arc<Uploads>,
}

impl Drives {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            with: Mutex::new(Registered {
                apps: registered(),
                keys: Arc::new(Keychain(data_dir.display().to_string())),
            }),
            accounts: Mutex::default(),
            signing_in: tokio::sync::Mutex::default(),
            guest: Arc::default(),
            uploads: Arc::new(Uploads {
                path: data_dir.join("drive-uploads.json"),
                changing: Mutex::default(),
                sent: Mutex::default(),
            }),
        })
    }

    /// Other companies and another keychain (tests).
    pub fn use_these(&self, apps: Vec<DriveApp>, keys: Arc<dyn DriveKeys>) {
        *held(&self.with) = Registered { apps, keys };
        held(&self.accounts).clear();
    }

    /// The drives this app can sign in to.
    pub fn offered(&self) -> Vec<Company> {
        held(&self.with).apps.iter().map(|a| a.company).collect()
    }

    fn app(&self, company: Company) -> Option<DriveApp> {
        let with = held(&self.with);
        with.apps.iter().find(|a| a.company == company).cloned()
    }

    fn key(&self, place: &str) -> Arc<dyn CredentialStore> {
        if place == GUEST {
            return self.guest.clone();
        }
        held(&self.with).keys.of(place)
    }

    /// The till came back from the guest's drive, and goes on copying there: the permission is this
    /// place's now.
    pub async fn stay(&self, place: &str) -> Result<(), String> {
        let gone = || "the permission is not there".to_owned();
        let token = self
            .guest
            .get_refresh_token()
            .await
            .ok()
            .flatten()
            .ok_or_else(gone)?;
        let key = self.key(place);
        key.set_refresh_token(token).await.map_err(|e| e.to_string())
    }

    /// Asks the company for a code. One that waits already is given up.
    pub async fn sign_in(&self, company: Company, place: Option<String>) -> Result<Code, DriveError> {
        let app = self
            .app(company)
            .ok_or_else(|| DriveError::Refused("this app is not registered there".into()))?;
        let mut now = self.signing_in.lock().await;
        *now = None;
        let code = drives::sign_in(&app).await?;
        *now = Some(SigningIn {
            app,
            every: code.every,
            until: Instant::now() + code.lasts,
            place,
            code: code.clone(),
        });
        Ok(code)
    }

    /// Waits as long as the company wants it, then asks whether the owner agreed.
    pub async fn signed_in(&self) -> Result<Step, DriveError> {
        let mut now = self.signing_in.lock().await;
        let Some(this) = now.as_mut() else {
            return Ok(Step::Expired);
        };
        if Instant::now() > this.until {
            *now = None;
            return Ok(Step::Expired);
        }
        tokio::time::sleep(this.every).await;
        let step = match drives::signed_in(&this.app, &this.code).await {
            Ok(Asked::Waiting) => return Ok(Step::Waiting),
            Ok(Asked::Slower) => {
                this.every += Duration::from_secs(5);
                return Ok(Step::Waiting);
            }
            // The till's line, not the owner: the code is still good.
            Err(DriveError::Offline | DriveError::Busy) => return Ok(Step::Waiting),
            Ok(Asked::Declined) => Step::Declined,
            Ok(Asked::Expired) => Step::Expired,
            Ok(Asked::SignedIn(token)) => {
                let (app, place) = (this.app.clone(), this.place.clone());
                *now = None;
                return self.whose(app, place, token).await.map(Step::Done);
            }
            Err(e) => {
                *now = None;
                return Err(e);
            }
        };
        *now = None;
        Ok(step)
    }

    /// Whose drive it is. That the drive answers shows that the permission works.
    async fn whose(
        &self,
        app: DriveApp,
        place: Option<String>,
        token: Secret<String>,
    ) -> Result<SignedIn, DriveError> {
        let company = app.company;
        let kept = Arc::new(MemoryCredentials::default());
        let failed = |e: LinkError| DriveError::Refused(e.to_string());
        kept.set_refresh_token(token.clone()).await.map_err(failed)?;
        let account = DriveAccount::new(app, kept.clone()).map_err(DriveError::Refused)?;
        let owner = account.owner().await?.as_deref().map(shortened);
        // The company may have given another one for the first.
        let token = kept.get_refresh_token().await.map_err(failed)?.unwrap_or(token);
        Ok(SignedIn {
            company,
            owner,
            place,
            token,
        })
    }

    /// Keeps the permission for `place`, and reads it back: without a keychain there is no place.
    pub async fn keep(&self, place: &str, signed_in: &SignedIn) -> Result<(), String> {
        let key = self.key(place);
        held(&self.accounts).remove(place);
        key.set_refresh_token(signed_in.token.clone())
            .await
            .map_err(|e| e.to_string())?;
        match key.get_refresh_token().await {
            Ok(Some(kept)) if kept == signed_in.token => Ok(()),
            Ok(_) => Err("the permission could not be read back from the keychain".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Lets go of the permission.
    pub async fn forget(&self, place: &str) {
        held(&self.accounts).remove(place);
        self.uploads.forget(place);
        if let Err(e) = self.key(place).clear().await {
            tracing::warn!(error = %e, "a drive's permission stays in the keychain");
        }
    }

    /// The drive of a place, as a folder to work with from a thread for blocking work.
    pub fn folder(&self, company: Company, place: &str) -> io::Result<OnDrive> {
        let mut accounts = held(&self.accounts);
        let account = match accounts.get(place) {
            Some(account) => account.clone(),
            None => {
                let app = self
                    .app(company)
                    .ok_or_else(|| io::Error::other("this app is not registered there"))?;
                let account = DriveAccount::new(app, self.key(place)).map_err(io::Error::other)?;
                let account = Arc::new(account);
                accounts.insert(place.to_owned(), account.clone());
                account
            }
        };
        Ok(OnDrive {
            account,
            upload: OneUpload {
                all: self.uploads.clone(),
                place: place.to_owned(),
            },
            runtime: tokio::runtime::Handle::try_current().map_err(io::Error::other)?,
        })
    }
}

/// The last upload to a place.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Begun {
    /// Its name, size and day, so that a file written anew under the same name is another.
    file: String,
    /// Where the rest goes; none once all of it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    address: Option<String>,
}

/// How far the uploads are.
pub(crate) struct Uploads {
    path: PathBuf,
    changing: Mutex<()>,
    /// Bytes that are there, of so many.
    sent: Mutex<HashMap<String, (u64, u64)>>,
}

impl Uploads {
    fn read(&self) -> BTreeMap<String, Begun> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Begun>)) {
        let _one = held(&self.changing);
        let mut all = self.read();
        change(&mut all);
        let kept = serde_json::to_vec(&all)
            .map_err(io::Error::other)
            .and_then(|text| pos_local_db::write_whole(&self.path, &text));
        if let Err(e) = kept {
            tracing::warn!(error = %e, "how far an upload is was not noted; it may begin anew");
        }
    }

    fn forget(&self, place: &str) {
        held(&self.sent).remove(place);
        if self.read().contains_key(place) {
            self.change(|all| {
                all.remove(place);
            });
        }
    }

    /// The backup that is not all there yet: it goes on before another begins.
    pub fn backup_for(&self, place: &str) -> Option<String> {
        let begun = self.read().remove(place)?;
        let name = begun.file.split('#').next()?;
        match name.strip_suffix(".json") {
            // Its description is the last of it.
            Some(backup) => begun.address.map(|_| backup.to_owned()),
            None => Some(name.to_owned()),
        }
    }

    /// Hundredths of the file that goes there now.
    pub fn hundredths(&self, place: &str) -> Option<u8> {
        let (sent, all) = held(&self.sent).get(place).copied()?;
        u8::try_from(sent.saturating_mul(100).checked_div(all)?).ok()
    }

    /// No upload to it is under way.
    pub fn rests(&self, place: &str) {
        held(&self.sent).remove(place);
    }
}

struct OneUpload {
    all: Arc<Uploads>,
    place: String,
}

impl OneUpload {
    /// Whether all of this file went there in the last upload.
    fn arrived(&self, file: &str) -> bool {
        let begun = self.all.read().remove(&self.place);
        begun.is_some_and(|b| b.file == file && b.address.is_none())
    }
}

impl Unfinished for OneUpload {
    fn of(&self, file: &str) -> Option<String> {
        let begun = self.all.read().remove(&self.place)?;
        begun.address.filter(|_| begun.file == file)
    }

    fn keep(&self, file: &str, address: Option<&str>) {
        self.all.change(|all| {
            all.insert(
                self.place.clone(),
                Begun {
                    file: file.to_owned(),
                    address: address.map(str::to_owned),
                },
            );
        });
    }

    fn progress(&self, sent: u64, all: u64) {
        held(&self.all.sent).insert(self.place.clone(), (sent, all));
    }
}

/// A drive as a folder. Every call blocks.
pub(crate) struct OnDrive {
    account: Arc<DriveAccount>,
    upload: OneUpload,
    runtime: tokio::runtime::Handle,
}

/// What a drive had to say, out of an error of a folder.
pub(crate) fn said(e: &io::Error) -> Option<&DriveError> {
    e.get_ref()?.downcast_ref()
}

impl FarFolder for OnDrive {
    fn files(&self) -> io::Result<Vec<FolderFile>> {
        let all = self
            .runtime
            .block_on(self.account.files())
            .map_err(io::Error::other)?;
        Ok(all
            .into_iter()
            .map(|f| FolderFile {
                name: f.name,
                size: f.size,
            })
            .collect())
    }

    fn put(&self, name: &str, from: &Path) -> io::Result<()> {
        let which = drives::which(name, from)?;
        // Only its description was cut off.
        if self.upload.arrived(&which) {
            let size = std::fs::metadata(from)?.len();
            if self.files()?.iter().any(|f| f.name == name && f.size == size) {
                return Ok(());
            }
        }
        self.runtime
            .block_on(self.account.put(name, from, &self.upload))
            .map_err(io::Error::other)
    }

    fn get(&self, name: &str, to: &Path) -> io::Result<()> {
        self.runtime
            .block_on(self.account.get(name, to))
            .map_err(io::Error::other)
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        self.runtime
            .block_on(self.account.remove(name))
            .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_shortened() {
        assert_eq!(shortened("nuwan@example.com"), "nu…@example.com");
        assert_eq!(shortened("Nuwan Perera"), "Nuwan Perera");
        assert_eq!(shortened("a@b.lk"), "a@b.lk");
    }

    #[test]
    fn a_backup_goes_on_until_its_description_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let all = Arc::new(Uploads {
            path: dir.path().join("uploads.json"),
            changing: Mutex::default(),
            sent: Mutex::default(),
        });
        let upload = OneUpload {
            all: all.clone(),
            place: "a".into(),
        };
        assert_eq!(all.backup_for("a"), None);
        let (backup, description) = ("pos.daily.1.db#9#1", "pos.daily.1.db.json#2#1");
        upload.keep(backup, Some("https://there/1"));
        assert_eq!(all.backup_for("a").as_deref(), Some("pos.daily.1.db"));
        assert_eq!(upload.of(backup).as_deref(), Some("https://there/1"));
        assert_eq!(upload.of("pos.daily.1.db#9#2"), None, "written anew since");
        upload.keep(backup, None);
        assert!(upload.arrived(backup) && upload.of(backup).is_none());
        assert_eq!(all.backup_for("a").as_deref(), Some("pos.daily.1.db"));
        upload.keep(description, Some("https://there/2"));
        assert_eq!(all.backup_for("a").as_deref(), Some("pos.daily.1.db"));
        upload.keep(description, None);
        assert_eq!(all.backup_for("a"), None);
        assert_eq!(all.backup_for("b"), None);
        upload.progress(50, 200);
        assert_eq!(all.hundredths("a"), Some(25));
        all.forget("a");
        assert_eq!((all.hundredths("a"), upload.arrived(description)), (None, false));
    }
}
