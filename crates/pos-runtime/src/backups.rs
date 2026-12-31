//! Automatic local backups (E19-T03, ADR-007): a daily copy, an hourly one when anything
//! changed since the last backup, and one when the app closes; each also copied to the
//! owner's second folder (a USB stick or external drive) when one is set.
//!
//! The second folder is remembered in `backup-config.json` next to the database, outside it,
//! so it is known even when the database is the thing that is damaged. On a phone the folder is
//! one the system opens for the app ([`crate::phone_folder`]).
//!
//! A linked till also sends one a day to the cloud ([`crate::cloud_backups`]).

use crate::ApiError;
use crate::cloud_backups::{self, CloudCopies, Sent};
use crate::phone_folder::{self, Fetched, PhoneFolder};
use pos_domain::ErrorCode;
use pos_local_db::LocalDb;
use pos_local_db::backup::{self, BackupInfo, BackupKind};
use pos_local_db::crypto::{self, FileKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// How often the worker looks.
const TICK: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    secondary_folder: Option<PathBuf>,
    /// The second folder on a phone, in place of `secondary_folder`.
    #[serde(default)]
    secondary_place: Option<phone_folder::Place>,
    /// When the owner confirmed writing the recovery key down (ADR-023), epoch ms.
    #[serde(default)]
    recovery_key_confirmed_at: Option<i64>,
    #[serde(default)]
    cloud: Sent,
    /// The file could not be read once, and where the second copies went is not known any more.
    #[serde(default)]
    forgotten: bool,
}

/// What is remembered in the file, which may be missing, or damaged.
fn remembered(path: &Path) -> Config {
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Config::default(),
        text => text,
    };
    let read = text
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
    read.unwrap_or_else(|e| {
        tracing::error!(error = %e, "the settings of the backups could not be read");
        Config {
            forgotten: true,
            ..Config::default()
        }
    })
}

/// For copies that are looked into, and what is fetched from elsewhere. Emptied at every start.
pub(crate) fn work_in(data_dir: &Path) -> PathBuf {
    data_dir.join("backup-work")
}

const REMEMBERED: &str = "backup-config.json";

/// Where a backup that was found is read from.
#[derive(Clone)]
pub(crate) enum Place {
    /// A file with a path.
    Here,
    Phone(Arc<dyn PhoneFolder>, phone_folder::Place),
}

/// The backups in a phone's folder.
pub(crate) async fn listed(place: &Place, work: &Path) -> Result<Vec<BackupInfo>, String> {
    let Place::Phone(phone, folder) = place.clone() else {
        return Ok(Vec::new());
    };
    let work = work.to_owned();
    blocking(move || {
        phone_folder::list(phone.as_ref(), &folder, &work, &mut phone_folder::Known::new())
            .map_err(|e| e.to_string())
    })
    .await
}

/// The backups in the second folder of the till in `data_dir`, whose database may not open.
pub(crate) async fn elsewhere(
    data_dir: &Path,
    phone: Option<&Arc<dyn PhoneFolder>>,
) -> Vec<(BackupInfo, Place)> {
    let config = remembered(&data_dir.join(REMEMBERED));
    let (found, place) = match (config.secondary_place, phone, config.secondary_folder) {
        (Some(folder), Some(phone), _) => {
            let place = Place::Phone(phone.clone(), folder);
            (listed(&place, &work_in(data_dir)).await, place)
        }
        (_, _, Some(folder)) => (blocking(move || Ok(backup::list(&folder))).await, Place::Here),
        _ => return Vec::new(),
    };
    let found = found.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "the second backup folder could not be read");
        Vec::new()
    });
    found.into_iter().map(|b| (b, place.clone())).collect()
}

/// A backup as a file in a folder of our own, wherever it is.
pub(crate) async fn brought(
    backup: &BackupInfo,
    place: &Place,
    work: &Path,
) -> Result<(PathBuf, Fetched), String> {
    let (backup, place, work) = (backup.clone(), place.clone(), work.to_owned());
    blocking(move || {
        match place {
            Place::Phone(phone, folder) => phone_folder::fetch(phone.as_ref(), &folder, &backup, &work),
            Place::Here => Fetched::new(&work).and_then(|own| {
                let at = own.dir().join("backup.db");
                std::fs::copy(&backup.path, &at)?;
                Ok((at, own))
            }),
        }
        .map_err(|e| e.to_string())
    })
    .await
}

/// Where the second copies go.
#[derive(Clone)]
enum Second {
    Folder(PathBuf),
    Phone(Arc<dyn PhoneFolder>, phone_folder::Place),
}

/// Where a backup is.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum At {
    Here,
    Second,
    Cloud,
}

/// A backup as a file that can be opened, for as long as this is kept.
pub(crate) struct Opened {
    pub path: PathBuf,
    _fetched: Option<Fetched>,
}

/// The last copy to the second folder, for the settings page.
#[derive(Clone, Debug, Default)]
pub(crate) struct SecondaryState {
    pub last_ok_at: Option<i64>,
    pub problem: Option<String>,
}

pub(crate) struct Backups {
    db: LocalDb,
    config_path: PathBuf,
    /// One change to that file at a time.
    changing: Mutex<()>,
    /// The way to the cloud, when this app has one.
    cloud: Option<CloudCopies>,
    /// For copies that are looked into, and what is fetched from a phone's second folder.
    work: PathBuf,
    phone: OnceLock<Arc<dyn PhoneFolder>>,
    known: Arc<Mutex<phone_folder::Known>>,
    secondary: Mutex<SecondaryState>,
    /// The last attempt made no backup.
    failed: AtomicBool,
    /// The database turned out to be damaged.
    damaged: Arc<AtomicBool>,
    /// One backup at a time (the worker, "Back up now" and shutdown never overlap).
    running: tokio::sync::Mutex<()>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// What the worker should do now, given the backups there are, the time and the last outbox
/// sequence: a daily copy once a day; otherwise an hourly one if an hour has passed since the
/// newest backup and something was written since.
pub(crate) fn due(backups: &[BackupInfo], now: i64, outbox_sequence: i64) -> Option<BackupKind> {
    let newest = |kinds: &[BackupKind]| {
        backups
            .iter()
            .filter(|b| kinds.contains(&b.meta.kind))
            .max_by_key(|b| b.meta.created_at)
    };
    if newest(&[BackupKind::Daily]).is_none_or(|b| now - b.meta.created_at >= DAY_MS) {
        return Some(BackupKind::Daily);
    }
    let last = newest(&[
        BackupKind::Daily,
        BackupKind::Hourly,
        BackupKind::Shutdown,
        BackupKind::Manual,
    ])?;
    (now - last.meta.created_at >= HOUR_MS && outbox_sequence != last.meta.outbox_sequence)
        .then_some(BackupKind::Hourly)
}

impl Backups {
    pub(crate) fn new(
        db: LocalDb,
        data_dir: &Path,
        cloud: Option<CloudCopies>,
        damaged: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let work = work_in(data_dir);
        // What a crash left: copies of the shop's data.
        let _ = std::fs::remove_dir_all(&work);
        Arc::new(Self {
            db,
            config_path: data_dir.join(REMEMBERED),
            changing: Mutex::default(),
            cloud,
            work,
            phone: OnceLock::new(),
            known: Arc::default(),
            secondary: Mutex::new(SecondaryState::default()),
            failed: AtomicBool::new(false),
            damaged,
            running: tokio::sync::Mutex::new(()),
        })
    }

    /// Starts the worker on the current runtime. It ends with the services it belongs to.
    pub(crate) fn start(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            // The first look a minute after start-up, not during it.
            tokio::time::sleep(Duration::from_secs(60)).await;
            while let Some(me) = me.upgrade() {
                if let Err(e) = me.tick().await {
                    tracing::warn!(error = %e, "automatic backup failed");
                }
                drop(me);
                tokio::time::sleep(TICK).await;
            }
        });
        // On its own: a slow line must not hold up the backups made here.
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(120)).await;
            while let Some(me) = me.upgrade() {
                me.send_when_due().await;
                drop(me);
                tokio::time::sleep(TICK).await;
            }
        });
    }

    /// The device this till is linked as, when it is.
    async fn linked_as(&self) -> Option<String> {
        match backup::link(&self.db).await {
            Ok((state, device)) if state == "linked" => device,
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(error = %e, "the till's link could not be read");
                None
            }
        }
    }

    /// The day's backup for the cloud, or the one that was cut off.
    pub(crate) async fn send_when_due(&self) {
        let (Some(cloud), Some(device)) = (&self.cloud, self.linked_as().await) else {
            return;
        };
        let now = now_ms();
        if self.db.key().is_some() && cloud.may_try(now) && self.config().cloud.due(&device, now) {
            let _ = self.send(None).await;
        }
    }

    /// Sends a backup to the cloud: `this` one, or the newest that will do. How it went shows
    /// on the settings page.
    pub(crate) async fn send(&self, this: Option<BackupInfo>) -> Result<(), ErrorCode> {
        let Some(cloud) = &self.cloud else {
            return Err(ErrorCode::SyncOffline);
        };
        let _one = cloud.sending.lock().await;
        let sent = self.send_one(cloud, this).await;
        match sent {
            Ok(()) => cloud.went_well(),
            Err(code) => {
                tracing::warn!(code = code.as_str(), "no backup was sent to the cloud");
                cloud.failed(code, now_ms());
            }
        }
        sent
    }

    async fn send_one(&self, cloud: &CloudCopies, this: Option<BackupInfo>) -> Result<(), ErrorCode> {
        let device = self.linked_as().await.ok_or(ErrorCode::SyncDeviceRevoked)?;
        let before = Some(self.config().cloud)
            .filter(|s| s.device_id == device)
            .unwrap_or_default();
        let backup = match this {
            Some(b) => b,
            None => self.to_send(&device, &before).await?,
        };
        if crypto::file_kind(&backup.path) != FileKind::Encrypted {
            tracing::error!(file = %backup.id, "not encrypted, so not sent");
            return Err(ErrorCode::StoreIo);
        }
        let keep = |sent: Sent| {
            self.change(|c| c.cloud = sent).map_err(|e| {
                tracing::warn!(error = %e, "what was sent to the cloud could not be noted");
                ErrorCode::StoreIo
            })
        };
        keep(Sent {
            device_id: device.clone(),
            sending: Some(backup.id.clone()),
            ..before
        })?;
        cloud.send(&backup).await?;
        keep(Sent {
            device_id: device,
            sending: None,
            made_at: backup.meta.created_at,
            sent_at: now_ms(),
        })
    }

    /// The backup whose upload was cut off, or the newest one, made anew when that is not of
    /// this link: such a one could not be restored.
    async fn to_send(&self, device: &str, before: &Sent) -> Result<BackupInfo, ErrorCode> {
        let mut here = self.db.backups();
        here.retain(|b| !matches!(b.meta.kind, BackupKind::PreMigration | BackupKind::PreRestore));
        if let Some(begun) = here.iter().find(|b| before.sending.as_ref() == Some(&b.id)) {
            return Ok(begun.clone());
        }
        if let Some(newest) = here.first()
            && newest.meta.created_at > before.made_at
            && crypto::file_kind(&newest.path) == FileKind::Encrypted
            && let Ok((state, of)) = backup::link_of(&newest.path, self.db.key(), &self.work).await
            && state == "linked"
            && of.as_deref() == Some(device)
        {
            return Ok(newest.clone());
        }
        self.make(BackupKind::Hourly)
            .await
            .map_err(|_| ErrorCode::StoreIo)
    }

    /// The till's backups in the cloud, when it has a cloud and is linked to it.
    pub(crate) fn cloud(&self) -> Option<&CloudCopies> {
        self.cloud.as_ref()
    }

    /// When the last backup that arrived in the cloud was made (epoch ms).
    pub(crate) async fn sent_made_at(&self) -> Option<i64> {
        let device = self.linked_as().await?;
        let sent = self.config().cloud;
        let known = self.cloud.as_ref()?.known().unwrap_or_default();
        known
            .iter()
            .map(|b| cloud_backups::info(b).meta.created_at)
            .chain((sent.device_id == device && sent.made_at > 0).then_some(sent.made_at))
            .max()
    }

    /// Holds off any backup while the database is replaced.
    pub(crate) async fn hold(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.running.lock().await
    }

    async fn tick(&self) -> Result<(), pos_local_db::StoreError> {
        let (outbox_sequence, _) = self.db.change_marker().await?;
        if let Some(kind) = due(&self.db.backups(), now_ms(), outbox_sequence) {
            self.make(kind).await?;
        }
        Ok(())
    }

    /// Makes a backup now, and copies it to the second folder if there is one. A failed copy
    /// is reported on the settings page; the backup itself still stands.
    pub(crate) async fn make(&self, kind: BackupKind) -> Result<BackupInfo, pos_local_db::StoreError> {
        let _one = self.running.lock().await;
        let made = self.db.backup(kind).await;
        self.failed.store(made.is_err(), Ordering::Relaxed);
        if matches!(made, Err(pos_local_db::StoreError::Corrupt(_))) {
            self.damaged.store(true, Ordering::Relaxed);
        }
        let made = made?;
        if self.second().is_some() {
            let _ = self.copy(&made).await;
        }
        Ok(made)
    }

    /// Copies a backup to the second folder, and remembers how that went.
    async fn copy(&self, made: &BackupInfo) -> Result<(), String> {
        let result = match self.second() {
            None => return Ok(()),
            Some(Second::Folder(folder)) => {
                let made = made.clone();
                blocking(move || {
                    backup::copy_to(&made, &folder)
                        .map(drop)
                        .map_err(|e| e.to_string())
                })
                .await
            }
            Some(Second::Phone(phone, place)) => {
                let (made, work, known) = (made.clone(), self.work.clone(), self.known.clone());
                let (used, was) = (phone.clone(), place.clone());
                let done = blocking(move || {
                    // Not held while copying: a slow stick would stop the settings page.
                    let mut mine = known.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    let done = phone_folder::copy(phone.as_ref(), &place, &made, &work, &mut mine, now_ms());
                    *known.lock().unwrap_or_else(PoisonError::into_inner) = mine;
                    done.map_err(|e| e.to_string())
                })
                .await;
                if done.is_ok() {
                    self.renew(used, was).await;
                }
                done
            }
        };
        let mut s = self.secondary.lock().unwrap_or_else(PoisonError::into_inner);
        match &result {
            Ok(()) => {
                s.last_ok_at = Some(made.meta.created_at);
                s.problem = None;
            }
            Err(e) => {
                tracing::warn!(error = %e, "copy to the second backup folder failed");
                s.problem = Some(e.clone());
            }
        }
        result
    }

    /// Keeps the folder's new key, when the system replaced the old one.
    async fn renew(&self, phone: Arc<dyn PhoneFolder>, was: phone_folder::Place) {
        let old = was.key.clone();
        let Ok(Some(new)) = blocking(move || Ok(phone.renewed(&was))).await else {
            return;
        };
        let kept = self.change(|config| {
            if config.secondary_place.as_ref().is_some_and(|p| p.key == old) {
                config.secondary_place = Some(new);
            }
        });
        if let Err(e) = kept {
            tracing::warn!(error = %e, "the second backup folder's new key was not kept");
        }
    }

    /// A first copy straight away, so a wrong folder shows at once.
    pub(crate) async fn copy_newest(&self) -> Result<(), String> {
        let _one = self.running.lock().await;
        match self.db.backups().into_iter().next() {
            Some(newest) => self.copy(&newest).await,
            None => Ok(()),
        }
    }

    /// How this phone opens a second folder. The first stays.
    pub(crate) fn set_phone(&self, phone: Arc<dyn PhoneFolder>) {
        let _ = self.phone.set(phone);
    }

    pub(crate) fn phone(&self) -> Option<Arc<dyn PhoneFolder>> {
        self.phone.get().cloned()
    }

    fn second(&self) -> Option<Second> {
        let config = self.config();
        match (config.secondary_place, self.phone()) {
            (Some(place), Some(phone)) => Some(Second::Phone(phone, place)),
            _ => config.secondary_folder.map(Second::Folder),
        }
    }

    /// A folder of our own for copies that are looked into. Emptied at every start.
    pub(crate) fn work(&self) -> &Path {
        &self.work
    }

    pub(crate) fn db(&self) -> &LocalDb {
        &self.db
    }

    fn config(&self) -> Config {
        remembered(&self.config_path)
    }

    /// The second folder, as the system names it.
    pub(crate) fn second_name(&self) -> Option<String> {
        self.second().map(|s| match s {
            Second::Folder(path) => path.display().to_string(),
            Second::Phone(_, place) => place.name,
        })
    }

    pub(crate) fn secondary_state(&self) -> SecondaryState {
        self.secondary
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether the last attempt failed, here or in the second folder.
    pub(crate) fn trouble(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
            || self.forgotten()
            || self.secondary_state().problem.is_some()
            // The one trouble in the cloud that will not pass by itself.
            || self.cloud.as_ref().and_then(CloudCopies::problem) == Some(ErrorCode::SyncBackupsFull)
    }

    /// Where the second copies went is not known any more: the owner chooses again.
    pub(crate) fn forgotten(&self) -> bool {
        self.config().forgotten
    }

    /// Sets the second folder on a computer.
    pub(crate) fn set_folder(&self, folder: PathBuf) -> std::io::Result<()> {
        self.set_second(Some(folder), None)
    }

    /// Sets the second folder on a phone.
    pub(crate) fn set_place(&self, place: phone_folder::Place) -> std::io::Result<()> {
        self.set_second(None, Some(place))
    }

    pub(crate) fn clear_second(&self) -> std::io::Result<()> {
        self.set_second(None, None)
    }

    fn set_second(&self, folder: Option<PathBuf>, place: Option<phone_folder::Place>) -> std::io::Result<()> {
        let now = place.as_ref().map(|p| p.key.clone());
        let before = self.change(|config| {
            config.forgotten = false;
            config.secondary_folder = folder;
            std::mem::replace(&mut config.secondary_place, place)
        })?;
        if let (Some(phone), Some(before)) = (self.phone(), before)
            && now.as_ref() != Some(&before.key)
        {
            phone.forget(&before);
        }
        self.known.lock().unwrap_or_else(PoisonError::into_inner).clear();
        *self.secondary.lock().unwrap_or_else(PoisonError::into_inner) = SecondaryState::default();
        Ok(())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Config) -> T) -> std::io::Result<T> {
        let _one = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut config = self.config();
        let out = change(&mut config);
        let text = serde_json::to_vec_pretty(&config).map_err(std::io::Error::other)?;
        pos_local_db::write_whole(&self.config_path, &text)?;
        Ok(out)
    }

    pub(crate) fn recovery_key_confirmed(&self) -> bool {
        self.config().recovery_key_confirmed_at.is_some()
    }

    pub(crate) fn confirm_recovery_key(&self) -> std::io::Result<()> {
        self.change(|c| c.recovery_key_confirmed_at = Some(now_ms()))
    }

    /// The backups on this device, in the second folder and, as last heard, in the cloud, newest
    /// first. One that is in several places is listed for the nearest.
    pub(crate) async fn all(&self) -> Vec<(BackupInfo, At)> {
        let there = match self.second() {
            None => Vec::new(),
            Some(Second::Folder(folder)) => blocking(move || Ok(backup::list(&folder)))
                .await
                .unwrap_or_default(),
            Some(Second::Phone(phone, place)) => {
                let (work, known) = (self.work.clone(), self.known.clone());
                let listed = blocking(move || {
                    let mut mine = known.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    let found = phone_folder::list(phone.as_ref(), &place, &work, &mut mine);
                    known.lock().unwrap_or_else(PoisonError::into_inner).extend(mine);
                    found.map_err(|e| e.to_string())
                });
                listed.await.unwrap_or_else(|e| {
                    // An unplugged stick, mostly. The next copy says so on the settings page.
                    tracing::warn!(error = %e, "the second backup folder could not be read");
                    Vec::new()
                })
            }
        };
        let mut out: Vec<(BackupInfo, At)> = self.db.backups().into_iter().map(|b| (b, At::Here)).collect();
        let mut listed: Vec<String> = out.iter().map(|(b, _)| b.id.clone()).collect();
        out.extend(
            there
                .into_iter()
                .filter(|b| !listed.contains(&b.id))
                .map(|b| (b, At::Second)),
        );
        if let Some(cloud) = &self.cloud
            && self.linked_as().await.is_some()
        {
            listed.extend(out.iter().skip(listed.len()).map(|(b, _)| b.id.clone()));
            out.extend(
                cloud
                    .known()
                    .unwrap_or_default()
                    .iter()
                    .filter(|b| !listed.contains(&b.about.file_name))
                    .map(|b| (cloud_backups::info(b), At::Cloud)),
            );
        }
        out.sort_by_key(|b| std::cmp::Reverse(b.0.meta.created_at));
        out
    }

    /// Finds a backup by the id the settings page showed.
    pub(crate) async fn find(&self, id: &str) -> Option<(BackupInfo, At)> {
        self.all().await.into_iter().find(|(b, _)| b.id == id)
    }

    /// Makes a backup a file to open: from a phone's second folder and from the cloud it is
    /// fetched first.
    pub(crate) async fn open(&self, (backup, at): &(BackupInfo, At)) -> Result<Opened, ApiError> {
        if let (At::Cloud, Some(cloud)) = (at, &self.cloud) {
            let (path, fetched) = cloud.fetch(backup, &self.work).await?;
            return Ok(Opened {
                path,
                _fetched: Some(fetched),
            });
        }
        if let (At::Second, Some(Second::Phone(phone, place))) = (at, self.second()) {
            let (backup, work) = (backup.clone(), self.work.clone());
            let (path, fetched) = blocking(move || {
                phone_folder::fetch(phone.as_ref(), &place, &backup, &work).map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| {
                ApiError::coded(
                    ErrorCode::StoreIo,
                    format!("The backup could not be read from the second folder: {e}"),
                )
            })?;
            return Ok(Opened {
                path,
                _fetched: Some(fetched),
            });
        }
        Ok(Opened {
            path: backup.path.clone(),
            _fetched: None,
        })
    }
}

/// Work on files, which can take long on a stick or a network folder.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_local_db::backup::BackupMeta;

    fn b(kind: BackupKind, created_at: i64, outbox_sequence: i64) -> BackupInfo {
        BackupInfo {
            id: String::new(),
            path: PathBuf::new(),
            size_bytes: 0,
            meta: BackupMeta {
                kind,
                created_at,
                schema_version: 1,
                outbox_sequence,
                sales: Some(0),
                app_version: String::new(),
            },
        }
    }

    #[test]
    fn daily_first_then_hourly_only_when_something_changed() {
        let now = 100 * DAY_MS;
        assert_eq!(due(&[], now, 0), Some(BackupKind::Daily));
        let today = [b(BackupKind::Daily, now - 2 * HOUR_MS, 40)];
        assert_eq!(due(&today, now, 40), None, "nothing written since");
        assert_eq!(due(&today, now, 41), Some(BackupKind::Hourly));
        let recent = [
            b(BackupKind::Daily, now - 3 * HOUR_MS, 40),
            b(BackupKind::Hourly, now - 10 * 60_000, 40),
        ];
        assert_eq!(
            due(&recent, now, 45),
            None,
            "the last backup is under an hour old"
        );
        let yesterday = [b(BackupKind::Daily, now - DAY_MS, 40)];
        assert_eq!(due(&yesterday, now, 40), Some(BackupKind::Daily));
    }
}
