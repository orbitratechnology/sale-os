//! Backups in a folder that has no path: one that a phone opens for the app
//! ([`crate::phone_folder`]), or the owner's drive on the web ([`crate::drives`]). How backups lie
//! in it is decided here, once for all of them.
//!
//! A backup is a file and its description. The description is written last and removed first, so
//! a file without one is a copy that was cut off, and is never offered as a backup.

use pos_local_db::backup::{BackupInfo, BackupMeta, Keep};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const DESCRIPTION: &str = ".json";
/// A cut-off copy is cleared away once it is this old: another till may be writing it now.
const ABANDONED_MS: i64 = 24 * 3_600_000;

/// A file in such a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderFile {
    pub name: String,
    pub size: u64,
}

/// The folder. Every call blocks, and runs on a thread made for that.
pub(crate) trait FarFolder {
    /// The files right inside it.
    fn files(&self) -> io::Result<Vec<FolderFile>>;
    /// Copies `from` into it as `name`, in place of one of that name, and is done only when the
    /// folder has all of it.
    fn put(&self, name: &str, from: &Path) -> io::Result<()>;
    /// Copies its file `name` to `to`.
    fn get(&self, name: &str, to: &Path) -> io::Result<()>;
    /// Removes its file `name`; one that is not there is no error.
    fn remove(&self, name: &str) -> io::Result<()>;
}

/// A new folder of our own for what is fetched, removed when dropped.
#[derive(Debug)]
pub(crate) struct Fetched(PathBuf);

impl Fetched {
    pub(crate) fn new(work: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(work)?;
        let dir = work.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // What a crash left under this very name.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.0
    }
}

impl Drop for Fetched {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A backup's name in the folder: ours, so nothing else there is touched or read.
fn is_backup(name: &str) -> bool {
    name.strip_prefix("pos.")
        .and_then(|n| n.strip_suffix(".db"))
        .is_some_and(|n| {
            !n.is_empty()
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

/// `pos.daily.1700000000000.db`: when it was made.
fn made_at(name: &str) -> Option<i64> {
    name.strip_suffix(".db")?.rsplit('.').next()?.parse().ok()
}

fn description(name: &str) -> String {
    format!("{name}{DESCRIPTION}")
}

/// Reads descriptions once: a backup never changes after it was described.
pub(crate) type Known = HashMap<String, BackupMeta>;

/// The backups in the folder, newest first.
pub(crate) fn list(folder: &dyn FarFolder, work: &Path, known: &mut Known) -> io::Result<Vec<BackupInfo>> {
    let files = folder.files()?;
    let described: Vec<&str> = files
        .iter()
        .filter_map(|f| f.name.strip_suffix(DESCRIPTION))
        .collect();
    let mut fetched = None;
    let mut out = Vec::new();
    for f in &files {
        if !is_backup(&f.name) || !described.contains(&f.name.as_str()) {
            continue;
        }
        if !known.contains_key(&f.name) {
            let dir = match &fetched {
                Some(dir) => dir,
                None => &*fetched.insert(Fetched::new(work)?),
            };
            let at = dir.0.join("description.json");
            let read = folder
                .get(&description(&f.name), &at)
                .and_then(|()| std::fs::read(&at))
                .and_then(|bytes| Ok(serde_json::from_slice::<BackupMeta>(&bytes)?));
            match read {
                Ok(meta) => known.insert(f.name.clone(), meta),
                Err(e) => {
                    tracing::warn!(backup = %f.name, error = %e, "a backup's description could not be read");
                    continue;
                }
            };
        }
        out.push(BackupInfo {
            id: f.name.clone(),
            path: PathBuf::new(),
            size_bytes: f.size,
            meta: known[&f.name].clone(),
        });
    }
    out.sort_by(|a, b| b.meta.created_at.cmp(&a.meta.created_at).then(b.id.cmp(&a.id)));
    Ok(out)
}

fn remove(folder: &dyn FarFolder, name: &str) -> io::Result<()> {
    folder.remove(&description(name))?;
    folder.remove(name)
}

/// Copies a backup and its description there, then clears away what is too many.
pub(crate) fn copy(
    folder: &dyn FarFolder,
    backup: &BackupInfo,
    work: &Path,
    keep: Keep,
    known: &mut Known,
    now: i64,
) -> io::Result<()> {
    folder.remove(&description(&backup.id))?;
    known.remove(&backup.id);
    folder.put(&backup.id, &backup.path)?;
    let there = folder
        .files()?
        .into_iter()
        .find(|f| f.name == backup.id)
        .map(|f| f.size);
    if there != Some(backup.size_bytes) {
        return Err(io::Error::other(format!(
            "the copy has {} of {} bytes",
            there.unwrap_or(0),
            backup.size_bytes
        )));
    }
    let own = Fetched::new(work)?;
    let at = own.0.join("description.json");
    std::fs::write(&at, serde_json::to_vec_pretty(&backup.meta)?)?;
    folder.put(&description(&backup.id), &at)?;
    // Without it the copy would never be offered.
    if !folder.files()?.iter().any(|f| f.name == description(&backup.id)) {
        return Err(io::Error::other("the copy's description is not there"));
    }
    known.insert(backup.id.clone(), backup.meta.clone());
    tidy(folder, &backup.meta, work, keep, known, now)
}

/// Removes the till's backups over the number that is kept, and copies cut off long ago.
fn tidy(
    folder: &dyn FarFolder,
    newest: &BackupMeta,
    work: &Path,
    keep: Keep,
    known: &mut Known,
    now: i64,
) -> io::Result<()> {
    let all = list(folder, work, known)?;
    let (same_kind, most) = match keep {
        Keep::ByKind => (true, newest.kind.keep()),
        Keep::Newest(most) => (false, most),
    };
    let ours = |b: &&BackupInfo| b.meta.same_till(newest) && (!same_kind || b.meta.kind == newest.kind);
    for old in all.iter().filter(ours).skip(most) {
        remove(folder, &old.id)?;
        known.remove(&old.id);
    }
    let files = folder.files()?;
    for f in &files {
        let cut_off = is_backup(&f.name) && !files.iter().any(|d| d.name == description(&f.name));
        if cut_off && made_at(&f.name).is_some_and(|at| now - at > ABANDONED_MS) {
            folder.remove(&f.name)?;
        }
    }
    Ok(())
}

/// Brings a backup into a folder of our own, to be checked or restored from there.
pub(crate) fn fetch(
    folder: &dyn FarFolder,
    backup: &BackupInfo,
    work: &Path,
) -> io::Result<(PathBuf, Fetched)> {
    let own = Fetched::new(work)?;
    let at = own.0.join("backup.db");
    folder.get(&backup.id, &at)?;
    let size = std::fs::metadata(&at)?.len();
    if size != backup.size_bytes {
        return Err(io::Error::other(format!(
            "only {size} of {} bytes could be read",
            backup.size_bytes
        )));
    }
    Ok((at, own))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_files_are_backups() {
        for ours in [
            "pos.daily.1700000000000.db",
            "pos.pre-migrate-v3-v4-1700000000000.db",
        ] {
            assert!(is_backup(ours), "{ours}");
        }
        for other in [
            "holiday.jpg",
            "pos.db.json",
            "pos..db/../x.db",
            "pos.daily.1.db.json",
            "my.db",
            "pos.db",
        ] {
            assert!(!is_backup(other), "{other}");
        }
        assert_eq!(made_at("pos.daily.1700000000000.db"), Some(1_700_000_000_000));
        assert_eq!(made_at("pos.pre-migrate-v3-v4-1700000000000.db"), None);
    }
}
