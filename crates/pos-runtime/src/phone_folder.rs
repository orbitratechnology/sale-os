//! A backup folder on a phone or tablet: a USB stick, an SD card or a cloud drive that only the
//! system opens for the app, after the user picked it. The app supplies the access
//! ([`PhoneFolder`]); how backups lie in it is decided in [`crate::far_folder`].

use crate::far_folder::{FarFolder, FolderFile};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;
use std::pin::Pin;

/// A folder the user picked, as the till keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// How the system finds it again: a `content:` address, or a bookmark.
    pub key: String,
    /// What the user calls it.
    pub name: String,
}

/// What the user picked; `None` when they cancelled, else why it cannot be used.
pub type Chosen = Pin<Box<dyn Future<Output = Result<Option<Place>, String>> + Send>>;

/// The system's way to a folder outside the app. All but [`PhoneFolder::choose`] block, and run on
/// threads made for that.
pub trait PhoneFolder: Send + Sync {
    /// Has the user pick a folder. It stays allowed after a restart.
    fn choose(&self) -> Chosen;

    /// The files right inside it.
    fn files(&self, place: &Place) -> io::Result<Vec<FolderFile>>;

    /// Copies `from` into it as `name`, in place of one of that name, and is done only when the
    /// folder has all of it.
    fn put(&self, place: &Place, name: &str, from: &Path) -> io::Result<()>;

    /// Copies its file `name` to `to`.
    fn get(&self, place: &Place, name: &str, to: &Path) -> io::Result<()>;

    /// Removes its file `name`; one that is not there is no error.
    fn remove(&self, place: &Place, name: &str) -> io::Result<()>;

    /// The same folder under a new key, when the system wants the old one replaced.
    fn renewed(&self, place: &Place) -> Option<Place> {
        let _ = place;
        None
    }

    /// The till no longer uses it.
    fn forget(&self, place: &Place) {
        let _ = place;
    }
}

/// Such a folder with the way to it.
pub(crate) struct OnPhone<'a> {
    pub phone: &'a dyn PhoneFolder,
    pub place: &'a Place,
}

impl FarFolder for OnPhone<'_> {
    fn files(&self) -> io::Result<Vec<FolderFile>> {
        self.phone.files(self.place)
    }
    fn put(&self, name: &str, from: &Path) -> io::Result<()> {
        self.phone.put(self.place, name, from)
    }
    fn get(&self, name: &str, to: &Path) -> io::Result<()> {
        self.phone.get(self.place, name, to)
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        self.phone.remove(self.place, name)
    }
}
