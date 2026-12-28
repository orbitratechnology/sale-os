//! A folder the user picks on an iPhone or iPad for the second copies of backups: in Files, on a
//! USB stick or in iCloud Drive. iOS gives the app a path to it, open only while a grant is held,
//! and a bookmark that finds it again after a restart.

use frust_file_dialogs::{FileDialog, FolderGrant};
use pos_runtime::{Chosen, FolderFile, PhoneFolder, Place};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct IosFolder;

fn told(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// The folder's path, usable while the grant is kept.
fn open(place: &Place) -> io::Result<(PathBuf, FolderGrant)> {
    let grant = FolderGrant::restore(&place.key).map_err(told)?;
    let path = grant
        .local_path()
        .ok_or_else(|| told("the folder has no path"))?
        .to_path_buf();
    Ok((path, grant))
}

impl PhoneFolder for IosFolder {
    fn choose(&self) -> Chosen {
        Box::pin(async {
            // It waits for the user, so it needs a thread of its own.
            tokio::task::spawn_blocking(|| {
                let Some(grant) = FileDialog::new().pick_folder().map_err(|e| e.to_string())? else {
                    return Ok(None);
                };
                let name = grant.display_name().ok().flatten().unwrap_or_default();
                Ok(Some(Place {
                    key: grant.token().to_owned(),
                    name,
                }))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        })
    }

    fn files(&self, place: &Place) -> io::Result<Vec<FolderFile>> {
        let (dir, _grant) = open(place)?;
        let mut all = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let about = entry.metadata()?;
            if let (true, Ok(name)) = (about.is_file(), entry.file_name().into_string()) {
                all.push(FolderFile {
                    name,
                    size: about.len(),
                });
            }
        }
        Ok(all)
    }

    fn put(&self, place: &Place, name: &str, from: &Path) -> io::Result<()> {
        let (dir, _grant) = open(place)?;
        let mut to = File::create(dir.join(name))?;
        io::copy(&mut File::open(from)?, &mut to)?;
        to.sync_all()
    }

    fn get(&self, place: &Place, name: &str, to: &Path) -> io::Result<()> {
        let (dir, _grant) = open(place)?;
        fs::copy(dir.join(name), to).map(drop)
    }

    fn remove(&self, place: &Place, name: &str) -> io::Result<()> {
        let (dir, _grant) = open(place)?;
        match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn renewed(&self, place: &Place) -> Option<Place> {
        let (_, grant) = open(place).ok()?;
        (grant.token() != place.key).then(|| Place {
            key: grant.token().to_owned(),
            name: place.name.clone(),
        })
    }
}
