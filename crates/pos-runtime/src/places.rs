//! Where a till's backups are kept besides the till itself: a stick, another disk, a network
//! folder, the folder of a drive on the web, a folder that a phone opens for the app, or the owner's
//! drive that they signed in to ([`crate::drives`]). Each is
//! remembered with its last copy, its last check and what went wrong, in `backup-config.json`.

use crate::backups::blocking;
use crate::drives::{self, Company, Drives};
use crate::far_folder::{self, FarFolder, Fetched, Known};
use crate::phone_folder::{self, OnPhone, PhoneFolder};
use pos_local_db::backup::{self, BackupInfo, BackupKind, Keep};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// As many as anyone looks after.
pub(crate) const MOST: usize = 5;
/// A place that goes over the internet gets one copy a day and keeps this many: a line and the
/// room there cost money.
const ONLINE_KEEP: usize = 7;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// A copy is read back and checked this often.
const CHECK_EVERY_MS: i64 = 7 * DAY_MS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum To {
    Folder {
        path: PathBuf,
    },
    /// One the system opens for the app ([`crate::phone_folder`]).
    Phone {
        place: phone_folder::Place,
    },
    /// The owner's drive, without a folder on this computer.
    Drive {
        company: Company,
        /// Whose, shortened.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
}

/// The last copy that arrived whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Copied {
    pub backup: String,
    /// When the backup was made, and when it had arrived (epoch ms).
    pub made_at: i64,
    pub at: i64,
    /// What the till had done by then ([`backup::BackupMeta::outbox_sequence`]).
    pub sequence: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Checked {
    /// Epoch ms.
    pub at: i64,
    pub good: bool,
}

/// Why the last copy did not arrive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Trouble {
    /// It is not there now: a stick that went home for the night. Only a long time without a copy
    /// is worth a word.
    Away,
    Failed {
        says: String,
        /// Epoch ms.
        at: i64,
    },
    /// The copy was read back and is not whole.
    Damaged,
    /// The owner has to sign in to the drive again.
    SignIn,
    /// The drive has no room.
    Full {
        /// Epoch ms.
        at: i64,
    },
}

impl Trouble {
    /// Out of what a folder said.
    fn of(e: &std::io::Error, now: i64) -> Self {
        use pos_sync_http::drives::DriveError;
        match drives::said(e) {
            Some(DriveError::Offline) => Self::Away,
            Some(DriveError::SignIn) => Self::SignIn,
            Some(DriveError::Full) => Self::Full { at: now },
            _ => Self::Failed {
                says: e.to_string(),
                at: now,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Place {
    pub id: String,
    pub to: To,
    /// What is put there goes over the internet.
    #[serde(default)]
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Copied>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Checked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
}

/// What the places are reached with.
#[derive(Clone)]
pub(crate) struct Reach {
    pub phone: Option<Arc<dyn PhoneFolder>>,
    pub drives: Arc<Drives>,
    /// For copies that are looked into, and what is fetched.
    pub work: PathBuf,
}

impl Place {
    pub fn new(to: To, online: bool) -> Self {
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            to,
            online,
            last: None,
            checked: None,
            trouble: None,
        }
    }

    /// As the system names it.
    pub fn name(&self) -> String {
        match &self.to {
            To::Folder { path } => path.display().to_string(),
            To::Phone { place } => place.name.clone(),
            To::Drive { company, owner: None } => company.drive().to_owned(),
            To::Drive {
                company,
                owner: Some(owner),
            } => format!("{} · {owner}", company.drive()),
        }
    }

    /// The company whose drive it is, when the owner signed in to one.
    pub fn company(&self) -> Option<Company> {
        match &self.to {
            To::Drive { company, .. } => Some(*company),
            _ => None,
        }
    }

    /// The place as a folder without a path; `None` for one that has one.
    fn far<'a>(&'a self, reach: &'a Reach) -> std::io::Result<Option<Box<dyn FarFolder + 'a>>> {
        Ok(match &self.to {
            To::Folder { .. } => None,
            To::Phone { place } => {
                let phone = reach.phone.as_deref();
                let phone = phone.ok_or_else(|| std::io::Error::other("this device opens no folders"))?;
                Some(Box::new(OnPhone { phone, place }))
            }
            To::Drive { company, .. } => Some(Box::new(reach.drives.folder(*company, &self.id)?)),
        })
    }

    /// Whether it should get this backup now. `asked`: a person wants a copy everywhere.
    pub fn wants(&self, made: &BackupInfo, now: i64, asked: bool) -> bool {
        let Some(last) = &self.last else {
            return true;
        };
        if last.backup == made.id || last.made_at >= made.meta.created_at {
            return false;
        }
        // A little under a day, so that its hour does not wander.
        asked || !self.online || !(0..20 * HOUR_MS).contains(&(now - last.at))
    }

    /// One that failed is tried again after an hour; one that was away, whenever it is looked at; one
    /// that needs its owner, not before they did something.
    pub fn rests(&self, now: i64) -> bool {
        match &self.trouble {
            Some(Trouble::Failed { at, .. } | Trouble::Full { at }) => (0..HOUR_MS).contains(&(now - at)),
            Some(Trouble::SignIn) => true,
            Some(Trouble::Away | Trouble::Damaged) | None => false,
        }
    }

    /// Whether its copy is due to be read back. `quiet`: the till does nothing just now.
    pub fn check_due(&self, now: i64, quiet: bool) -> bool {
        self.last.is_some() && check_due(self.checked.as_ref(), now, quiet)
    }

    /// On the disk the till's data is on, so a dead disk takes both.
    pub fn same_disk(&self, data_dir: &Path) -> bool {
        match &self.to {
            _ if self.online => false,
            To::Folder { path } => same_disk(data_dir, path),
            // Android's own storage; anything else it names by its serial number.
            To::Phone { place } => place.key.contains("tree/primary%3A"),
            To::Drive { .. } => false,
        }
    }

    /// Copies a backup there. It blocks.
    pub fn copy(&self, made: &BackupInfo, reach: &Reach, known: &mut Known, now: i64) -> Result<(), Trouble> {
        let mut made = made.clone();
        let keep = if self.online {
            // Beside it, anyone with the drive reads how busy the shop is.
            made.meta.sales = None;
            Keep::Newest(ONLINE_KEEP)
        } else {
            Keep::ByKind
        };
        if let To::Folder { path } = &self.to {
            if !path.is_dir() {
                return Err(Trouble::Away);
            }
            return backup::copy_to(&made, path, keep)
                .map(drop)
                .map_err(|e| Trouble::Failed {
                    says: e.to_string(),
                    at: now,
                });
        }
        let folder = match self.far(reach) {
            Ok(Some(folder)) => folder,
            Ok(None) => return Err(Trouble::Away),
            Err(e) => {
                tracing::info!(error = %e, "the backup folder is not there");
                return Err(Trouble::Away);
            }
        };
        if matches!(self.to, To::Phone { .. })
            && let Err(e) = folder.files()
        {
            tracing::info!(error = %e, "the backup folder is not there");
            return Err(Trouble::Away);
        }
        far_folder::copy(folder.as_ref(), &made, &reach.work, keep, known, now)
            .map_err(|e| Trouble::of(&e, now))
    }

    /// The backups there, newest first. It blocks.
    pub fn list(&self, reach: &Reach, known: &mut Known) -> Result<Vec<BackupInfo>, String> {
        if let To::Folder { path } = &self.to {
            return if path.is_dir() {
                Ok(backup::list(path))
            } else {
                Err("it is not there".into())
            };
        }
        match self.far(reach) {
            Ok(Some(folder)) => {
                far_folder::list(folder.as_ref(), &reach.work, known).map_err(|e| e.to_string())
            }
            Ok(None) => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// A backup from there as a file in a folder of our own. It blocks.
    pub fn fetch(&self, backup: &BackupInfo, reach: &Reach) -> Result<(PathBuf, Fetched), String> {
        match self.far(reach) {
            Ok(Some(folder)) => {
                far_folder::fetch(folder.as_ref(), backup, &reach.work).map_err(|e| e.to_string())
            }
            Ok(None) => own_copy(&backup.path, &reach.work),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Whether something that was `checked` then is to be checked again: once a week in a quiet
/// moment, and three days later in any.
pub(crate) fn check_due(checked: Option<&Checked>, now: i64, quiet: bool) -> bool {
    let since = checked.map_or(i64::MAX, |c| (now - c.at).abs());
    since >= CHECK_EVERY_MS && (quiet || since >= CHECK_EVERY_MS + 3 * DAY_MS)
}

/// A file as a copy in a folder of our own. It blocks.
pub(crate) fn own_copy(file: &Path, work: &Path) -> Result<(PathBuf, Fetched), String> {
    Fetched::new(work)
        .and_then(|own| {
            let at = own.dir().join("backup.db");
            std::fs::copy(file, &at)?;
            Ok((at, own))
        })
        .map_err(|e| e.to_string())
}

/// Copies in the background: a slow stick or a line that is down stops nothing else.
pub(crate) async fn copied(
    place: Place,
    made: BackupInfo,
    reach: Reach,
    mut known: Known,
    now: i64,
) -> (Result<(), Trouble>, Known) {
    // A network folder can keep a program waiting for ever. A drive on the web ends each of its
    // calls itself, and a long upload is no reason to give up.
    let patience = std::time::Duration::from_secs(if place.company().is_some() { 86_400 } else { 900 });
    let work = blocking(move || {
        let done = place.copy(&made, &reach, &mut known, now);
        Ok((done, known))
    });
    let failed = |says: String| (Err(Trouble::Failed { says, at: now }), Known::new());
    match tokio::time::timeout(patience, work).await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => failed(e),
        Err(_) => failed("it did not answer".into()),
    }
}

/// Which backups an online place or a folder is good for, once per kind of backup.
pub(crate) fn is_a_copy_for_elsewhere(kind: BackupKind) -> bool {
    !matches!(kind, BackupKind::PreMigration | BackupKind::PreRestore)
}

#[cfg(unix)]
fn same_disk(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// By the letter of the drive. Two letters can be one disk; that is not told apart.
#[cfg(not(unix))]
fn same_disk(a: &Path, b: &Path) -> bool {
    fn drive(p: &Path) -> Option<String> {
        let whole = std::path::absolute(p).ok()?;
        match whole.components().next()? {
            std::path::Component::Prefix(p) => Some(p.as_os_str().to_string_lossy().to_uppercase()),
            _ => None,
        }
    }
    drive(a).is_some_and(|d| Some(d) == drive(b))
}

/// A drive on the web that keeps a folder on this computer in step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Drive {
    pub name: String,
    pub folder: PathBuf,
}

/// The drives whose folders are on this computer.
pub(crate) fn drives() -> Vec<Drive> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        let letters = ('D'..='Z').map(|l| PathBuf::from(format!("{l}:\\")));
        on_windows(&var, letters)
    } else if cfg!(any(target_os = "macos", target_os = "linux")) {
        var("HOME").map(|home| in_a_home(&home)).unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn found(out: &mut Vec<Drive>, name: impl Into<String>, folder: PathBuf) {
    if folder.is_dir() && !out.iter().any(|d| d.folder == folder) {
        out.push(Drive {
            name: name.into(),
            folder,
        });
    }
}

/// Dropbox writes down where its folders are.
fn dropbox(out: &mut Vec<Drive>, info: &Path) {
    let read = std::fs::read(info)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    for of in ["personal", "business"] {
        if let Some(path) = read.as_ref().and_then(|v| v[of]["path"].as_str()) {
            found(out, "Dropbox", path.into());
        }
    }
}

fn on_windows(var: &dyn Fn(&str) -> Option<PathBuf>, letters: impl Iterator<Item = PathBuf>) -> Vec<Drive> {
    let mut out = Vec::new();
    for name in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(folder) = var(name) {
            let says = folder.file_name().map(|n| n.to_string_lossy().into_owned());
            found(&mut out, says.unwrap_or_else(|| "OneDrive".into()), folder);
        }
    }
    for letter in letters {
        found(&mut out, "Google Drive", letter.join("My Drive"));
    }
    for base in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = var(base) {
            dropbox(&mut out, &base.join("Dropbox").join("info.json"));
        }
    }
    if let Some(home) = var("USERPROFILE") {
        found(&mut out, "iCloud Drive", home.join("iCloudDrive"));
        found(&mut out, "Google Drive", home.join("My Drive"));
    }
    out
}

fn in_a_home(home: &Path) -> Vec<Drive> {
    let mut out = Vec::new();
    // Where macOS keeps them; each folder has the account in its name.
    let mut clouds: Vec<PathBuf> = std::fs::read_dir(home.join("Library/CloudStorage"))
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    clouds.sort();
    for folder in clouds {
        let is = |start: &str| {
            folder
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(start))
        };
        if is("GoogleDrive") {
            found(&mut out, "Google Drive", folder.join("My Drive"));
        } else if is("OneDrive") {
            found(&mut out, "OneDrive", folder);
        } else if is("Dropbox") {
            found(&mut out, "Dropbox", folder);
        }
    }
    found(
        &mut out,
        "iCloud Drive",
        home.join("Library/Mobile Documents/com~apple~CloudDocs"),
    );
    dropbox(&mut out, &home.join(".dropbox/info.json"));
    for (name, folder) in [
        ("Dropbox", "Dropbox"),
        ("OneDrive", "OneDrive"),
        ("Google Drive", "Google Drive"),
    ] {
        found(&mut out, name, home.join(folder));
    }
    out
}

/// Whether what is put into a folder goes over the internet, as far as can be told.
pub(crate) fn goes_online(folder: &Path, drives: &[Drive]) -> bool {
    drives.iter().any(|d| folder.starts_with(&d.folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_local_db::backup::BackupMeta;

    fn b(created_at: i64) -> BackupInfo {
        BackupInfo {
            id: format!("pos.hourly.{created_at}.db"),
            path: PathBuf::new(),
            size_bytes: 0,
            meta: BackupMeta {
                kind: BackupKind::Hourly,
                created_at,
                schema_version: 1,
                outbox_sequence: 0,
                sales: Some(1),
                app_version: String::new(),
                till: None,
                key: None,
            },
        }
    }

    fn place(online: bool, last: Option<&BackupInfo>, at: i64) -> Place {
        let mut p = Place::new(
            To::Folder {
                path: "/stick".into(),
            },
            online,
        );
        p.last = last.map(|b| Copied {
            backup: b.id.clone(),
            made_at: b.meta.created_at,
            at,
            sequence: 0,
        });
        p
    }

    #[test]
    fn a_stick_gets_every_backup_and_a_drive_one_a_day() {
        let now = 100 * DAY_MS;
        let (old, new) = (b(now - HOUR_MS), b(now));
        for online in [false, true] {
            assert!(
                place(online, None, 0).wants(&new, now, false),
                "the first at once"
            );
            assert!(!place(online, Some(&new), now).wants(&new, now, true), "has it");
        }
        assert!(place(false, Some(&old), now - HOUR_MS).wants(&new, now, false));
        let drive = place(true, Some(&old), now - HOUR_MS);
        assert!(!drive.wants(&new, now, false));
        assert!(drive.wants(&new, now, true), "asked for");
        assert!(place(true, Some(&old), now - 21 * HOUR_MS).wants(&new, now, false));
        assert!(
            place(true, Some(&old), now + DAY_MS).wants(&new, now, false),
            "the clock was put back"
        );
    }

    #[test]
    fn a_copy_is_checked_once_a_week_when_nothing_happens() {
        let now = 100 * DAY_MS;
        let ago = |days: i64| Checked {
            at: now - days * DAY_MS,
            good: true,
        };
        assert!(check_due(None, now, true) && check_due(None, now, false));
        assert!(!check_due(Some(&ago(6)), now, true));
        assert!(check_due(Some(&ago(7)), now, true));
        assert!(!check_due(Some(&ago(7)), now, false), "someone is selling");
        assert!(check_due(Some(&ago(10)), now, false), "someone always is");
    }

    #[test]
    fn the_folders_of_drives_are_found() {
        let home = tempfile::tempdir().unwrap();
        let make = |p: &str| {
            let at = home.path().join(p);
            std::fs::create_dir_all(&at).unwrap();
            at
        };
        let google = make("Library/CloudStorage/GoogleDrive-nuwan@example.com/My Drive");
        let one = make("Library/CloudStorage/OneDrive-Personal");
        let icloud = make("Library/Mobile Documents/com~apple~CloudDocs");
        let elsewhere = make("Files/Box");
        make(".dropbox");
        let text = serde_json::json!({ "personal": { "path": elsewhere } }).to_string();
        std::fs::write(home.path().join(".dropbox/info.json"), text).unwrap();
        let all = in_a_home(home.path());
        let names: Vec<(&str, &Path)> = all
            .iter()
            .map(|d| (d.name.as_str(), d.folder.as_path()))
            .collect();
        assert_eq!(
            names,
            [
                ("Google Drive", google.as_path()),
                ("OneDrive", one.as_path()),
                ("iCloud Drive", icloud.as_path()),
                ("Dropbox", elsewhere.as_path()),
            ]
        );
        assert!(goes_online(&google.join("Sale OS"), &all));
        assert!(!goes_online(&home.path().join("Files"), &all));

        let (user, g) = (make("user"), make("G"));
        make("G/My Drive");
        make("user/OneDrive - Nuwan Stores");
        let var = |name: &str| match name {
            "OneDrive" | "OneDriveCommercial" => Some(user.join("OneDrive - Nuwan Stores")),
            "USERPROFILE" => Some(user.clone()),
            _ => None,
        };
        let all = on_windows(&var, [g.clone(), home.path().join("H")].into_iter());
        let names: Vec<&str> = all.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["OneDrive - Nuwan Stores", "Google Drive"]);
    }
}
