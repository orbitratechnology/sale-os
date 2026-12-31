//! Automatic local backups (E19-T03, ADR-007): a daily copy, an hourly one when anything
//! changed since the last backup, and one when the app closes; each also copied to the places the
//! owner chose ([`crate::places`]). Copies are read back now and then, and the owner hears when
//! none has left the till for long.
//!
//! The places are remembered in `backup-config.json` next to the database, outside it, so they
//! are known even when the database is the thing that is damaged.
//!
//! A linked till also sends one a day to the cloud ([`crate::cloud_backups`]).

use crate::ApiError;
use crate::cloud_backups::{self, CloudCopies, Sent};
use crate::db_key::{DbKeyStore, Slot};
use crate::drives::{Drives, SignedIn};
use crate::far_folder::{Fetched, Known};
use crate::phone_folder::{self, PhoneFolder};
use crate::places::{self, Checked, Copied, Place, Reach, To, Trouble};
use pos_domain::ErrorCode;
use pos_local_db::LocalDb;
use pos_local_db::backup::{self, BackupInfo, BackupKind};
use pos_local_db::crypto::{self, FileKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
const HALF_A_GIGABYTE: u64 = 512 * 1024 * 1024;
/// How often the worker looks.
const TICK: Duration = Duration::from_secs(300);
/// Days without a copy outside the till before the owner is reminded.
const REMIND_AFTER: u32 = 7;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    places: Vec<Place>,
    /// What there was before there could be several.
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_folder: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_place: Option<phone_folder::Place>,
    /// Days; 0 is never.
    #[serde(skip_serializing_if = "Option::is_none")]
    remind_after: Option<u32>,
    /// When this till began to back itself up (epoch ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<i64>,
    /// The newest backup on the till itself was read back.
    #[serde(skip_serializing_if = "Option::is_none")]
    checked_here: Option<Checked>,
    /// When the owner confirmed writing the recovery key down (ADR-023), epoch ms.
    recovery_key_confirmed_at: Option<i64>,
    cloud: Sent,
    /// The file could not be read once, and where the copies went is not known any more.
    forgotten: bool,
}

impl Config {
    /// What is remembered in the file, which may be missing, or damaged.
    fn read(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            text => text,
        };
        let read = text
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Self>(&t).map_err(|e| e.to_string()));
        match read {
            Ok(config) => config.up_to_date(),
            Err(e) => {
                tracing::error!(error = %e, "the settings of the backups could not be read");
                Self {
                    forgotten: true,
                    ..Self::default()
                }
            }
        }
    }

    /// The one second folder of earlier versions is the first of the places.
    fn up_to_date(mut self) -> Self {
        let folder = self.secondary_folder.take().map(|path| To::Folder { path });
        let phone = self.secondary_place.take().map(|place| To::Phone { place });
        if let Some(to) = phone.or(folder)
            && self.places.is_empty()
        {
            let online = match &to {
                To::Folder { path } => places::goes_online(path, &places::drives()),
                To::Phone { .. } | To::Drive { .. } => false,
            };
            let mut place = Place::new(to, online);
            // The same each time it is read, until something is written.
            place.id = "second".into();
            self.places.push(place);
        }
        self
    }

    fn place(&mut self, id: &str) -> Option<&mut Place> {
        self.places.iter_mut().find(|p| p.id == id)
    }
}

/// For copies that are looked into, and what is fetched from elsewhere. Emptied at every start.
pub(crate) fn work_in(data_dir: &Path) -> PathBuf {
    data_dir.join("backup-work")
}

const REMEMBERED: &str = "backup-config.json";

/// The backups in the places of the till in `data_dir`, whose database may not open.
pub(crate) async fn elsewhere(data_dir: &Path, reach: &Reach) -> Vec<(BackupInfo, Place)> {
    let mut all = Vec::new();
    for place in Config::read(&data_dir.join(REMEMBERED)).places {
        let (there, reach) = (place.clone(), reach.clone());
        match blocking(move || there.list(&reach, &mut Known::new())).await {
            Ok(found) => all.extend(found.into_iter().map(|b| (b, place.clone()))),
            Err(e) => tracing::warn!(error = %e, "a backup place could not be read"),
        }
    }
    all
}

/// Where a backup is.
#[derive(Clone, PartialEq)]
pub(crate) enum At {
    Here,
    /// In one of the places.
    Place(Place),
    Cloud,
}

/// A backup as a file that can be opened, for as long as this is kept.
pub(crate) struct Opened {
    pub path: PathBuf,
    _fetched: Option<Fetched>,
}

/// What the owner should hear of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupNotice {
    /// The last backup was not written, or not where it should go, or a copy is damaged.
    Failed,
    /// No copy has left the till for so many days.
    Old { days: u32 },
}

/// What the places do just now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopiesNow {
    /// Goes up whenever something is noted of a place: a copy arrived, or did not.
    pub changes: u64,
    /// The drives a backup goes to, by the id of their place, with how many hundredths are there.
    pub sending: Vec<(String, u8)>,
}

pub(crate) struct Backups {
    db: LocalDb,
    data_dir: PathBuf,
    config_path: PathBuf,
    /// One change to that file at a time.
    changing: Mutex<()>,
    changes: AtomicU64,
    /// The way to the cloud, when this app has one.
    cloud: Option<CloudCopies>,
    /// For copies that are looked into, and what is fetched.
    work: PathBuf,
    phone: OnceLock<Arc<dyn PhoneFolder>>,
    /// Descriptions that were read, by place.
    known: Mutex<HashMap<String, Known>>,
    /// Places that something is copied to just now.
    copying: Mutex<HashSet<String>>,
    /// The owner's drives on the web.
    drives: Arc<Drives>,
    /// This is the shop's main till: its backups hold what the tills share.
    shop: OnceLock<Arc<crate::shop::Main>>,
    /// What is in them, as last heard: a page does not wait for the network.
    in_drives: Mutex<HashMap<String, Vec<BackupInfo>>>,
    /// Drives that the owner wants a copy in now, and what wakes their worker.
    asked: Mutex<HashSet<String>>,
    bell: Arc<tokio::sync::Notify>,
    /// The last attempt made no backup.
    failed: AtomicBool,
    /// The database turned out to be damaged.
    damaged: Arc<AtomicBool>,
    /// Days without a copy outside the till, once they are worth a word; 0 until then.
    old: AtomicI64,
    /// What the till had done at the last look.
    seen: AtomicI64,
    /// One backup at a time (the worker, "Back up now" and shutdown never overlap).
    running: tokio::sync::Mutex<()>,
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the worker should do now, given the backups there are, the time and the last outbox
/// sequence: a daily copy once a day; otherwise an hourly one if an hour has passed since the
/// newest backup and something was written since. Of a till with years of sales in it they come
/// further apart: an hour more for every half gigabyte.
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
    let hours = 1 + i64::try_from(last.size_bytes / HALF_A_GIGABYTE).unwrap_or(0);
    (now - last.meta.created_at >= hours * HOUR_MS && outbox_sequence != last.meta.outbox_sequence)
        .then_some(BackupKind::Hourly)
}

/// Days without a copy outside the till, when that is as long as `after`. `out` is the last copy
/// that left it, `sequence` what the till has done by now: a shop that was closed since is fine.
fn overdue(out: Option<(i64, i64)>, began: i64, now: i64, sequence: i64, after: u32) -> Option<u32> {
    let since = match out {
        Some((_, had)) if had >= sequence => return None,
        Some((made_at, _)) => made_at,
        None => began,
    };
    let days = u32::try_from((now - since) / DAY_MS).unwrap_or(0);
    (after > 0 && days >= after).then_some(days)
}

impl Backups {
    pub(crate) fn new(
        db: LocalDb,
        data_dir: &Path,
        cloud: Option<CloudCopies>,
        drives: Arc<Drives>,
        damaged: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let work = work_in(data_dir);
        // What a crash left: copies of the shop's data.
        let _ = std::fs::remove_dir_all(&work);
        Arc::new(Self {
            db,
            data_dir: data_dir.to_owned(),
            config_path: data_dir.join(REMEMBERED),
            changing: Mutex::default(),
            changes: AtomicU64::new(0),
            cloud,
            work,
            phone: OnceLock::new(),
            known: Mutex::default(),
            copying: Mutex::default(),
            drives,
            shop: OnceLock::new(),
            in_drives: Mutex::default(),
            asked: Mutex::default(),
            bell: Arc::default(),
            failed: AtomicBool::new(false),
            damaged,
            old: AtomicI64::new(0),
            seen: AtomicI64::new(-1),
            running: tokio::sync::Mutex::new(()),
        })
    }

    /// Starts the worker on the current runtime. It ends with the services it belongs to.
    pub(crate) fn start(self: &Arc<Self>, keys: Arc<dyn DbKeyStore>) {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            // The first look a minute after start-up, not during it.
            tokio::time::sleep(Duration::from_secs(60)).await;
            if let Some(me) = me.upgrade() {
                me.settle_keys(keys.as_ref()).await;
            }
            while let Some(me) = me.upgrade() {
                if let Err(e) = me.look(now_ms()).await {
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
        let (me, bell) = (Arc::downgrade(self), self.bell.clone());
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(150);
            loop {
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = bell.notified() => {}
                }
                let Some(me) = me.upgrade() else { return };
                me.tend_drives(now_ms()).await;
                wait = TICK;
            }
        });
    }

    /// Brings the owner's drives up to date, side by side: an upload that was cut off goes on, and
    /// each gets its backup of the day.
    pub(crate) async fn tend_drives(&self, now: i64) {
        let here = self.to_copy();
        let mut wanting = Vec::new();
        for place in self.places().into_iter().filter(|p| p.company().is_some()) {
            if held(&self.copying).contains(&place.id) {
                continue;
            }
            let asked = held(&self.asked).remove(&place.id);
            if place.rests(now) && !asked {
                continue;
            }
            let begun = self.drives.uploads.backup_for(&place.id);
            let begun = here.iter().find(|b| !asked && Some(&b.id) == begun.as_ref());
            let next = here.first().filter(|newest| place.wants(newest, now, asked));
            let Some(this) = begun.or(next) else { continue };
            if crypto::file_kind(&this.path) == FileKind::Encrypted {
                wanting.push((place, this.clone()));
            } else {
                tracing::error!(file = %this.id, "not encrypted, so not sent");
                self.note(&place.id, |p| {
                    p.trouble = Some(Trouble::Failed {
                        says: "the backup is not encrypted".into(),
                        at: now,
                    });
                });
            }
        }
        if wanting.is_empty() {
            return;
        }
        let ids: Vec<String> = wanting.iter().map(|(p, _)| p.id.clone()).collect();
        self.copy_to(wanting, now).await;
        for id in ids {
            self.look_into_drive(&id).await;
        }
        self.refresh().await;
    }

    /// Hears what is in a drive.
    async fn look_into_drive(&self, id: &str) {
        let Some(place) = self.place(id) else { return };
        let mut known = held(&self.known).get(id).cloned().unwrap_or_default();
        let reach = self.reach();
        let found = blocking(move || place.list(&reach, &mut known).map(|all| (all, known))).await;
        match found {
            Ok((all, known)) => {
                held(&self.known).entry(id.to_owned()).or_default().extend(known);
                held(&self.in_drives).insert(id.to_owned(), all);
            }
            Err(e) => tracing::info!(error = %e, "a drive could not be read"),
        }
    }

    /// Hears what is in all of them.
    pub(crate) async fn look_into_drives(&self) {
        for place in self.places().iter().filter(|p| p.company().is_some()) {
            self.look_into_drive(&place.id).await;
        }
    }

    /// Hundredths of the backup that goes to this drive now; `None` when none does.
    pub(crate) fn sending(&self, id: &str) -> Option<u8> {
        let under_way = held(&self.copying).contains(id);
        under_way.then(|| self.drives.uploads.hundredths(id).unwrap_or(0))
    }

    pub(crate) fn under_way(&self) -> CopiesNow {
        let mut ids: Vec<String> = held(&self.copying).iter().cloned().collect();
        ids.sort();
        CopiesNow {
            changes: self.changes.load(Ordering::Relaxed),
            sending: ids
                .into_iter()
                .filter_map(|id| Some((id.clone(), self.drives.uploads.hundredths(&id)?)))
                .collect(),
        }
    }

    /// The owner signed in: a new place, or one that goes on. Its copy goes there by itself.
    pub(crate) async fn signed_in(&self, done: SignedIn) -> Result<(), AddError> {
        let to = To::Drive {
            company: done.company,
            owner: done.owner.clone(),
        };
        let places = self.places();
        // The same drive once more is a permission renewed, not a second place.
        let same = |p: &&Place| done.place.as_ref() == Some(&p.id) || done.owner.is_some() && p.to == to;
        let id = match places.iter().find(same) {
            Some(there) => there.id.clone(),
            None if places.len() >= places::MOST => return Err(AddError::TooMany),
            None => String::new(),
        };
        let place = Place::new(to.clone(), true);
        let new = id.is_empty();
        let id = if new { place.id.clone() } else { id };
        self.drives.keep(&id, &done).await.map_err(AddError::Failed)?;
        self.change(|c| {
            c.forgotten = false;
            if new {
                c.places.push(place);
            } else if let Some(p) = c.place(&id) {
                // Another person's drive has none of the copies.
                if p.to != to {
                    p.to = to;
                    p.last = None;
                    p.checked = None;
                }
                p.trouble = None;
            }
        })
        .map_err(|e| AddError::Failed(e.to_string()))?;
        self.ask_for_a_copy(&id);
        Ok(())
    }

    /// A till that was brought back from its owner's drive keeps it as a place.
    pub(crate) async fn goes_on_in(&self, from: &Place, backup: &BackupInfo) {
        let mut place = Place::new(from.to.clone(), true);
        place.last = Some(Copied {
            backup: backup.id.clone(),
            made_at: backup.meta.created_at,
            at: backup.meta.created_at,
            sequence: backup.meta.outbox_sequence,
        });
        let kept = match self.drives.stay(&place.id).await {
            Ok(()) => self.change(|c| c.places.push(place)).map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        if let Err(e) = kept {
            tracing::warn!(error = %e, "the drive the till came back from gets no more copies");
        }
    }

    fn ask_for_a_copy(&self, id: &str) {
        held(&self.asked).insert(id.to_owned());
        self.bell.notify_one();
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
        let here = self.to_copy();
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

    /// The backups that go elsewhere, newest first.
    fn to_copy(&self) -> Vec<BackupInfo> {
        let mut here = self.db.backups();
        here.retain(|b| places::is_a_copy_for_elsewhere(b.meta.kind));
        here
    }

    /// One round of the worker: a backup when it is time, a copy where one is missing, something
    /// to check when nothing else happens, and how long it is since a copy left the till.
    pub(crate) async fn look(&self, now: i64) -> Result<(), pos_local_db::StoreError> {
        let (sequence, _) = self.db.change_marker().await?;
        let quiet = self.seen.swap(sequence, Ordering::Relaxed) == sequence;
        if let Some(kind) = due(&self.db.backups(), now, sequence) {
            self.make_at(kind, now).await?;
        } else if let Some(newest) = self.to_copy().first() {
            // A stick that was out, or a place that failed.
            let _one = self.running.lock().await;
            self.hand_out(newest, now, false).await;
        }
        self.check_one(now, quiet).await;
        self.old
            .store(self.days_without(now, sequence).await, Ordering::Relaxed);
        Ok(())
    }

    /// Makes a backup now, and copies it where copies go. A copy that fails is reported on the
    /// settings page; the backup itself still stands.
    pub(crate) async fn make(&self, kind: BackupKind) -> Result<BackupInfo, pos_local_db::StoreError> {
        self.make_at(kind, now_ms()).await
    }

    async fn make_at(&self, kind: BackupKind, now: i64) -> Result<BackupInfo, pos_local_db::StoreError> {
        let _one = self.running.lock().await;
        let mut made = self.write(kind).await;
        if matches!(made, Err(pos_local_db::StoreError::DiskFull)) {
            tracing::warn!("the disk is full: older backups give way to a new one");
            if let Err(e) = backup::make_room(self.db.backups_dir()) {
                tracing::warn!(error = %e, "older backups could not be removed");
            }
            made = self.write(kind).await;
        }
        self.failed.store(made.is_err(), Ordering::Relaxed);
        if matches!(made, Err(pos_local_db::StoreError::Corrupt(_))) {
            self.damaged.store(true, Ordering::Relaxed);
        }
        let made = made?;
        self.hand_out(&made, now, kind == BackupKind::Manual).await;
        Ok(made)
    }

    async fn write(&self, kind: BackupKind) -> Result<BackupInfo, pos_local_db::StoreError> {
        match self.shared().await {
            Ok(Some((files, _own))) => self.db.backup_with(kind, &files).await,
            Ok(None) => self.db.backup(kind).await,
            Err(message) => Err(pos_local_db::StoreError::Io {
                context: "back up what the shop's tills share",
                message,
            }),
        }
    }

    /// This is the shop's main till.
    pub(crate) fn of_the_shop(&self, main: Arc<crate::shop::Main>) {
        let _ = self.shop.set(main);
    }

    /// What the shop's tills share, as files of its moment: taken before the till's own data, so that
    /// this till never has less than the shop knows of it.
    async fn shared(&self) -> Result<Option<(Vec<PathBuf>, Fetched)>, String> {
        let Some(main) = self.shop.get().cloned() else {
            return Ok(None);
        };
        let work = self.work.clone();
        blocking(move || {
            let own = Fetched::new(&work).map_err(|e| e.to_string())?;
            main.copy_to(own.dir()).map(|files| Some((files, own)))
        })
        .await
    }

    /// Copies a backup to every place that should get it now, all at once.
    async fn hand_out(&self, made: &BackupInfo, now: i64, asked: bool) {
        let (drives, wanting): (Vec<Place>, Vec<Place>) = self
            .config()
            .places
            .into_iter()
            .filter(|p| p.wants(made, now, asked) && (asked || !p.rests(now)))
            .partition(|p| p.company().is_some());
        // On their own: a slow line must not hold up the backups made here.
        if asked {
            drives.iter().for_each(|p| self.ask_for_a_copy(&p.id));
        } else if !drives.is_empty() {
            self.bell.notify_one();
        }
        self.copy_to(wanting.into_iter().map(|p| (p, made.clone())).collect(), now)
            .await;
    }

    async fn copy_to(&self, wanting: Vec<(Place, BackupInfo)>, now: i64) {
        let mut under_way = tokio::task::JoinSet::new();
        for (place, made) in wanting {
            // A place that has not answered yet is not asked a second time.
            if !held(&self.copying).insert(place.id.clone()) {
                continue;
            }
            let known = held(&self.known).remove(&place.id).unwrap_or_default();
            let reach = self.reach();
            under_way.spawn(async move {
                let (done, known) = places::copied(place.clone(), made.clone(), reach, known, now).await;
                (place, made, done, known)
            });
        }
        while let Some(finished) = under_way.join_next().await {
            let Ok((place, made, done, known)) = finished else {
                continue;
            };
            held(&self.copying).remove(&place.id);
            self.drives.uploads.rests(&place.id);
            held(&self.known).insert(place.id.clone(), known);
            if done.is_ok() {
                self.renew(&place).await;
            }
            self.note(&place.id, |p| match done {
                Ok(()) => {
                    p.last = Some(Copied {
                        backup: made.id.clone(),
                        made_at: made.meta.created_at,
                        at: now,
                        sequence: made.meta.outbox_sequence,
                    });
                    p.trouble = None;
                }
                Err(trouble) => {
                    tracing::warn!(?trouble, "a backup was not copied to one of its places");
                    p.trouble = Some(trouble);
                }
            });
        }
    }

    /// Keeps what is known of a place.
    fn note(&self, id: &str, change: impl FnOnce(&mut Place)) {
        let kept = self.change(|config| {
            if let Some(place) = config.place(id) {
                change(place);
            }
        });
        if let Err(e) = kept {
            tracing::warn!(error = %e, "what is known of a backup place was not kept");
        }
    }

    /// Keeps a folder's new key, when the system replaced the old one.
    async fn renew(&self, place: &Place) {
        let (To::Phone { place: was }, Some(phone)) = (place.to.clone(), self.phone()) else {
            return;
        };
        let old = was.key.clone();
        if let Ok(Some(new)) = blocking(move || Ok(phone.renewed(&was))).await {
            self.note(&place.id, |p| match &mut p.to {
                To::Phone { place } if place.key == old => *place = new,
                _ => {}
            });
        }
    }

    /// Reads one copy back when its week is over: the newest here, or in one of the places.
    async fn check_one(&self, now: i64, quiet: bool) {
        let config = self.config();
        if places::check_due(config.checked_here.as_ref(), now, quiet)
            && let Some(newest) = self.to_copy().first()
        {
            let good = backup::verify(&newest.path, self.db.key(), &self.work)
                .await
                .is_ok_and(|v| v.restorable());
            if !good {
                tracing::error!(file = %newest.id, "the newest backup is damaged");
                self.failed.store(true, Ordering::Relaxed);
            }
            if let Err(e) = self.change(|c| c.checked_here = Some(Checked { at: now, good })) {
                tracing::warn!(error = %e, "the check of a backup was not noted");
            }
            return;
        }
        if let Some(place) = config.places.iter().find(|p| p.check_due(now, quiet)) {
            let _ = self.check(&place.id, now).await;
        }
    }

    /// Reads the last copy in a place back, all of it. `Ok(false)`: it is not whole, and a new one
    /// goes there next.
    pub(crate) async fn check(&self, id: &str, now: i64) -> Result<bool, String> {
        let place = self.place(id).ok_or("no such place")?;
        // What comes over the internet can take long.
        let _one = match place.company() {
            None => Some(self.running.lock().await),
            Some(_) => None,
        };
        let last = place.last.clone().ok_or("nothing was copied there yet")?;
        let (there, reach) = (place.clone(), self.reach());
        let fetched = blocking(move || {
            let mut all = there.list(&reach, &mut Known::new())?;
            all.retain(|b| b.id == last.backup);
            match all.first() {
                Some(copy) => there.fetch(copy, &reach).map(Some),
                // Taken away by someone: as good as damaged.
                None => Ok(None),
            }
        })
        .await;
        let fetched = match fetched {
            Ok(f) => f,
            Err(e) => {
                tracing::info!(error = %e, "a backup place could not be checked");
                self.note(id, |p| p.trouble = Some(Trouble::Away));
                return Err(e);
            }
        };
        let good = match &fetched {
            None => false,
            Some((file, _own)) => backup::verify(file, self.db.key(), &self.work)
                .await
                .is_ok_and(|v| v.restorable()),
        };
        self.note(id, |p| {
            p.checked = Some(Checked { at: now, good });
            if good {
                p.trouble = None;
            } else {
                tracing::error!("the copy in a backup place is not whole");
                p.trouble = Some(Trouble::Damaged);
                p.last = None;
            }
        });
        Ok(good)
    }

    /// The last copy that is not on the till's own disk: when it was made and what the till had
    /// done by then.
    async fn outside(&self) -> Option<(i64, i64)> {
        let mut all: Vec<(i64, i64)> = Vec::new();
        for p in self.config().places {
            if let Some(last) = &p.last
                && !p.same_disk(&self.data_dir)
            {
                all.push((last.made_at, last.sequence));
            }
        }
        if let Some(at) = self.sent_made_at().await {
            let had = self
                .db
                .backups()
                .iter()
                .find(|b| b.meta.created_at == at)
                .map(|b| b.meta.outbox_sequence);
            all.push((at, had.unwrap_or(0)));
        }
        all.into_iter().max()
    }

    /// When the last copy that left the till was made.
    pub(crate) async fn safe_at(&self) -> Option<i64> {
        self.outside().await.map(|(at, _)| at)
    }

    /// Days without a copy outside the till, once they are worth a word; else 0. A till where
    /// people only practise has nothing to lose.
    async fn days_without(&self, now: i64, sequence: i64) -> i64 {
        let config = self.config();
        let Some(began) = config.since else {
            if let Err(e) = self.change(|c| c.since = Some(now)) {
                tracing::warn!(error = %e, "when the backups began was not noted");
            }
            return 0;
        };
        if !self.db.sells().await.unwrap_or(false) {
            return 0;
        }
        let after = config.remind_after.unwrap_or(REMIND_AFTER);
        overdue(self.outside().await, began, now, sequence, after).map_or(0, i64::from)
    }

    fn reach(&self) -> Reach {
        Reach {
            phone: self.phone(),
            drives: self.drives.clone(),
            work: self.work.clone(),
        }
    }

    /// How this phone opens folders. The first stays.
    pub(crate) fn set_phone(&self, phone: Arc<dyn PhoneFolder>) {
        let _ = self.phone.set(phone);
    }

    pub(crate) fn phone(&self) -> Option<Arc<dyn PhoneFolder>> {
        self.phone.get().cloned()
    }

    /// A folder of our own for copies that are looked into. Emptied at every start.
    pub(crate) fn work(&self) -> &Path {
        &self.work
    }

    pub(crate) fn db(&self) -> &LocalDb {
        &self.db
    }

    fn config(&self) -> Config {
        Config::read(&self.config_path)
    }

    pub(crate) fn places(&self) -> Vec<Place> {
        self.config().places
    }

    pub(crate) fn place(&self, id: &str) -> Option<Place> {
        self.places().into_iter().find(|p| p.id == id)
    }

    /// Whether a place is on the till's own disk.
    pub(crate) fn on_the_same_disk(&self, place: &Place) -> bool {
        place.same_disk(&self.data_dir)
    }

    /// What the owner should hear of, the most pressing first.
    pub(crate) fn notice(&self) -> Option<BackupNotice> {
        let bad = |p: &Place| !matches!(p.trouble, None | Some(Trouble::Away));
        let config = self.config();
        if self.failed.load(Ordering::Relaxed)
            || config.forgotten
            || config.places.iter().any(bad)
            // The one trouble in the cloud that will not pass by itself.
            || self.cloud.as_ref().and_then(CloudCopies::problem) == Some(ErrorCode::SyncBackupsFull)
        {
            return Some(BackupNotice::Failed);
        }
        match u32::try_from(self.old.load(Ordering::Relaxed)) {
            Ok(days) if days > 0 => Some(BackupNotice::Old { days }),
            _ => None,
        }
    }

    /// Where the copies went is not known any more: the owner chooses again.
    pub(crate) fn forgotten(&self) -> bool {
        self.config().forgotten
    }

    /// A new place, with a first copy straight away, so a wrong one shows at once and is not kept.
    pub(crate) async fn add(&self, to: To, online: bool) -> Result<(), AddError> {
        let config = self.config();
        if config.places.iter().any(|p| p.to == to) {
            return Err(AddError::Already);
        }
        if config.places.len() >= places::MOST {
            return Err(AddError::TooMany);
        }
        let place = Place::new(to, online);
        let id = place.id.clone();
        let io = |e: std::io::Error| AddError::Failed(e.to_string());
        self.change(|c| {
            c.forgotten = false;
            c.places.push(place);
        })
        .map_err(io)?;
        let first = {
            let _one = self.running.lock().await;
            match (self.to_copy().first(), self.place(&id)) {
                (Some(newest), Some(place)) => {
                    self.copy_to(vec![(place, newest.clone())], now_ms()).await;
                    self.place(&id).and_then(|p| p.trouble)
                }
                _ => None,
            }
        };
        self.refresh().await;
        match first {
            None => Ok(()),
            Some(trouble) => {
                let _ = self.remove(&id);
                Err(AddError::Failed(match trouble {
                    Trouble::Failed { says, .. } => says,
                    _ => "it is not there".into(),
                }))
            }
        }
    }

    /// No more copies go there. Those that are there stay.
    pub(crate) fn remove(&self, id: &str) -> std::io::Result<()> {
        let gone = self.change(|c| {
            c.forgotten = false;
            let at = c.places.iter().position(|p| p.id == id)?;
            Some(c.places.remove(at))
        })?;
        held(&self.known).remove(id);
        held(&self.in_drives).remove(id);
        match (gone.map(|p| p.to), self.phone()) {
            (Some(To::Phone { place }), Some(phone)) => phone.forget(&place),
            (Some(To::Drive { .. }), _) => {
                let (drives, id) = (self.drives.clone(), id.to_owned());
                tokio::spawn(async move { drives.forget(&id).await });
            }
            _ => {}
        }
        Ok(())
    }

    /// Brings one place up to date now; a drive by itself, while the owner goes on.
    pub(crate) async fn copy_now(&self, id: &str) -> Result<(), String> {
        if self.place(id).is_some_and(|p| p.company().is_some()) {
            self.ask_for_a_copy(id);
            return Ok(());
        }
        {
            let _one = self.running.lock().await;
            let place = self.place(id).ok_or("no such place")?;
            if let Some(newest) = self.to_copy().first() {
                self.copy_to(vec![(place, newest.clone())], now_ms()).await;
            }
        }
        self.refresh().await;
        match self.place(id).and_then(|p| p.trouble) {
            None => Ok(()),
            Some(Trouble::Failed { says, .. }) => Err(says),
            Some(_) => Err("it is not there".into()),
        }
    }

    /// The reminder follows what was just done, not the next look.
    async fn refresh(&self) {
        if let Ok((sequence, _)) = self.db.change_marker().await {
            self.old
                .store(self.days_without(now_ms(), sequence).await, Ordering::Relaxed);
        }
    }

    /// Days without a copy outside the till before anyone is reminded; 0 is never.
    pub(crate) fn remind_after(&self) -> u32 {
        self.config().remind_after.unwrap_or(REMIND_AFTER)
    }

    pub(crate) async fn set_remind_after(&self, days: u32) -> std::io::Result<()> {
        self.change(|c| c.remind_after = Some(days))?;
        self.refresh().await;
        Ok(())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Config) -> T) -> std::io::Result<T> {
        let _one = held(&self.changing);
        let mut config = self.config();
        let out = change(&mut config);
        let text = serde_json::to_vec_pretty(&config).map_err(std::io::Error::other)?;
        pos_local_db::write_whole(&self.config_path, &text)?;
        self.changes.fetch_add(1, Ordering::Relaxed);
        Ok(out)
    }

    pub(crate) fn recovery_key_confirmed(&self) -> bool {
        self.config().recovery_key_confirmed_at.is_some()
    }

    /// Whether the owner has the key on paper.
    pub(crate) fn confirm_recovery_key(&self, has_it: bool) -> std::io::Result<()> {
        self.change(|c| c.recovery_key_confirmed_at = has_it.then(now_ms))
    }

    /// After a new key: the backups on the till get it too, and a new one goes to every place. The
    /// old key stays in the keychain until then. `false`: there is still something to do.
    pub(crate) async fn settle_keys(&self, keys: &dyn DbKeyStore) -> bool {
        let (Some(new), Ok(Some(old))) = (self.db.key(), keys.read(Slot::Previous).await) else {
            return true;
        };
        let left = {
            let _one = self.running.lock().await;
            backup::change_key(self.db.backups_dir(), &old, new).await
        };
        if left > 0 || !crate::shop::all_open(&self.data_dir, new).await {
            tracing::warn!(left, "some files still need the old key; tried again later");
            return false;
        }
        if let Err(e) = self.make(BackupKind::Manual).await {
            tracing::warn!(error = %e, "no backup with the new key yet");
            return false;
        }
        if let Err(e) = keys.write(Slot::Previous, None).await {
            tracing::warn!(error = %e, "the old key stays in the keychain");
            return false;
        }
        true
    }

    /// The backups on this device, in its places and, as last heard, in the cloud, newest first.
    /// One that is in several is listed for the nearest.
    pub(crate) async fn all(&self) -> Vec<(BackupInfo, At)> {
        let mut out: Vec<(BackupInfo, At)> = self.db.backups().into_iter().map(|b| (b, At::Here)).collect();
        let mut listed: HashSet<String> = out.iter().map(|(b, _)| b.id.clone()).collect();
        for place in self.places() {
            if place.company().is_some() {
                let there = held(&self.in_drives).get(&place.id).cloned().unwrap_or_default();
                for b in there {
                    if listed.insert(b.id.clone()) {
                        out.push((b, At::Place(place.clone())));
                    }
                }
                continue;
            }
            let known = held(&self.known).get(&place.id).cloned().unwrap_or_default();
            let (there, reach) = (place.clone(), self.reach());
            let found = blocking(move || {
                let mut known = known;
                there.list(&reach, &mut known).map(|all| (all, known))
            });
            match found.await {
                Ok((all, known)) => {
                    held(&self.known)
                        .entry(place.id.clone())
                        .or_default()
                        .extend(known);
                    for b in all {
                        if listed.insert(b.id.clone()) {
                            out.push((b, At::Place(place.clone())));
                        }
                    }
                }
                // An unplugged stick, mostly. The next copy says so on the settings page.
                Err(e) => tracing::info!(error = %e, "a backup place could not be read"),
            }
        }
        if let Some(cloud) = &self.cloud
            && self.linked_as().await.is_some()
        {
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

    /// Makes a backup a file to open: what is not a file with a path is fetched first.
    pub(crate) async fn open(&self, (backup, at): &(BackupInfo, At)) -> Result<Opened, ApiError> {
        match (at, &self.cloud) {
            (At::Cloud, Some(cloud)) => {
                let (path, fetched) = cloud.fetch(backup, &self.work).await?;
                Ok(Opened {
                    path,
                    _fetched: Some(fetched),
                })
            }
            (At::Place(place), _) => {
                let (place, backup, reach) = (place.clone(), backup.clone(), self.reach());
                let (path, fetched) = blocking(move || place.fetch(&backup, &reach))
                    .await
                    .map_err(|e| {
                        ApiError::coded(
                            ErrorCode::StoreIo,
                            format!("The backup could not be read from where it is: {e}"),
                        )
                    })?;
                Ok(Opened {
                    path,
                    _fetched: Some(fetched),
                })
            }
            _ => Ok(Opened {
                path: backup.path.clone(),
                _fetched: None,
            }),
        }
    }
}

/// Why a place was not added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddError {
    Already,
    TooMany,
    Failed(String),
}

/// Work on files, which can take long on a stick or a network folder.
pub(crate) async fn blocking<T: Send + 'static>(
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
                till: None,
                key: None,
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
        // One that takes a gigabyte is written every third hour.
        let mut large = today;
        large[0].size_bytes = 2 * HALF_A_GIGABYTE;
        assert_eq!(due(&large, now, 41), None);
        assert_eq!(due(&large, now + HOUR_MS, 41), Some(BackupKind::Hourly));
    }

    #[test]
    fn a_reminder_comes_after_a_week_without_a_copy_elsewhere() {
        let now = 100 * DAY_MS;
        let days = |n: i64| now - n * DAY_MS;
        assert_eq!(overdue(None, days(6), now, 9, 7), None);
        assert_eq!(overdue(None, days(7), now, 9, 7), Some(7), "never one at all");
        assert_eq!(overdue(Some((days(8), 5)), days(90), now, 9, 7), Some(8));
        assert_eq!(overdue(Some((days(1), 5)), days(90), now, 9, 7), None);
        assert_eq!(
            overdue(Some((days(30), 9)), days(90), now, 9, 7),
            None,
            "closed since: nothing is missing"
        );
        assert_eq!(overdue(None, days(90), now, 9, 0), None, "not wanted");
    }
}
