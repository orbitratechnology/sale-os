//! Automatic local backups (E19-T03, ADR-007): a daily copy, an hourly one when anything
//! changed since the last backup, and one when the app closes; each also copied to the
//! owner's second folder (a USB stick or external drive) when one is set.
//!
//! The second folder is remembered in `backup-config.json` next to the database, outside it,
//! so it is known even when the database is the thing that is damaged. On a phone the folder is
//! one the system opens for the app ([`crate::phone_folder`]).

use crate::phone_folder::{self, Fetched, PhoneFolder, Place};
use pos_local_db::LocalDb;
use pos_local_db::backup::{self, BackupInfo, BackupKind};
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
    secondary_place: Option<Place>,
    /// When the owner confirmed writing the recovery key down (ADR-023), epoch ms.
    #[serde(default)]
    recovery_key_confirmed_at: Option<i64>,
}

/// Where the second copies go.
#[derive(Clone)]
enum Second {
    Folder(PathBuf),
    Phone(Arc<dyn PhoneFolder>, Place),
}

/// Where a backup is.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum At {
    Here,
    Second,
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
    /// For copies that are looked into, and what is fetched from a phone's second folder.
    work: PathBuf,
    phone: OnceLock<Arc<dyn PhoneFolder>>,
    known: Arc<Mutex<phone_folder::Known>>,
    secondary: Mutex<SecondaryState>,
    /// The last attempt made no backup.
    failed: AtomicBool,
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
    pub(crate) fn new(db: LocalDb, data_dir: &Path) -> Arc<Self> {
        let work = data_dir.join("backup-work");
        // What a crash left: copies of the shop's data.
        let _ = std::fs::remove_dir_all(&work);
        Arc::new(Self {
            db,
            config_path: data_dir.join("backup-config.json"),
            work,
            phone: OnceLock::new(),
            known: Arc::default(),
            secondary: Mutex::new(SecondaryState::default()),
            failed: AtomicBool::new(false),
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
    async fn renew(&self, phone: Arc<dyn PhoneFolder>, was: Place) {
        let old = was.key.clone();
        let Ok(Some(new)) = blocking(move || Ok(phone.renewed(&was))).await else {
            return;
        };
        let mut config = self.config();
        if config.secondary_place.as_ref().is_some_and(|p| p.key == old) {
            config.secondary_place = Some(new);
            if let Err(e) = self.save(&config) {
                tracing::warn!(error = %e, "the second backup folder's new key was not kept");
            }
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
        std::fs::read_to_string(&self.config_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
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
        self.failed.load(Ordering::Relaxed) || self.secondary_state().problem.is_some()
    }

    /// Sets the second folder on a computer.
    pub(crate) fn set_folder(&self, folder: PathBuf) -> std::io::Result<()> {
        self.set_second(Some(folder), None)
    }

    /// Sets the second folder on a phone.
    pub(crate) fn set_place(&self, place: Place) -> std::io::Result<()> {
        self.set_second(None, Some(place))
    }

    pub(crate) fn clear_second(&self) -> std::io::Result<()> {
        self.set_second(None, None)
    }

    fn set_second(&self, folder: Option<PathBuf>, place: Option<Place>) -> std::io::Result<()> {
        let mut config = self.config();
        let before = std::mem::replace(&mut config.secondary_place, place);
        config.secondary_folder = folder;
        self.save(&config)?;
        if let (Some(phone), Some(before)) = (self.phone(), before)
            && config
                .secondary_place
                .as_ref()
                .is_none_or(|now| now.key != before.key)
        {
            phone.forget(&before);
        }
        self.known.lock().unwrap_or_else(PoisonError::into_inner).clear();
        *self.secondary.lock().unwrap_or_else(PoisonError::into_inner) = SecondaryState::default();
        Ok(())
    }

    fn save(&self, config: &Config) -> std::io::Result<()> {
        std::fs::write(
            &self.config_path,
            serde_json::to_string_pretty(config).map_err(std::io::Error::other)?,
        )
    }

    pub(crate) fn recovery_key_confirmed(&self) -> bool {
        self.config().recovery_key_confirmed_at.is_some()
    }

    pub(crate) fn confirm_recovery_key(&self) -> std::io::Result<()> {
        let mut config = self.config();
        config.recovery_key_confirmed_at = Some(now_ms());
        self.save(&config)
    }

    /// The backups on this device and in the second folder, newest first.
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
        let here: Vec<String> = out.iter().map(|(b, _)| b.id.clone()).collect();
        out.extend(
            there
                .into_iter()
                .filter(|b| !here.contains(&b.id))
                .map(|b| (b, At::Second)),
        );
        out.sort_by_key(|b| std::cmp::Reverse(b.0.meta.created_at));
        out
    }

    /// Finds a backup by the id the settings page showed.
    pub(crate) async fn find(&self, id: &str) -> Option<(BackupInfo, At)> {
        self.all().await.into_iter().find(|(b, _)| b.id == id)
    }

    /// Makes a backup a file to open: from a phone's second folder it is fetched first.
    pub(crate) async fn open(&self, (backup, at): &(BackupInfo, At)) -> Result<Opened, String> {
        if let (At::Second, Some(Second::Phone(phone, place))) = (at, self.second()) {
            let (backup, work) = (backup.clone(), self.work.clone());
            let (path, fetched) = blocking(move || {
                phone_folder::fetch(phone.as_ref(), &place, &backup, &work).map_err(|e| e.to_string())
            })
            .await?;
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
                sales: 0,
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
