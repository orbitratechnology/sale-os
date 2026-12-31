//! Where the database key lives (ADR-023): the operating system's keychain
//! ([`pos_sync_http::keychain`]), one entry per data folder.
//!
//! The first start generates a key, stores it, and reads it back before using it: a database
//! is never encrypted with a key that could not be read again. If the keychain cannot be used,
//! the till runs unencrypted and the Backups page says why.
//!
//! The owner can have a new key made. While the database is written anew the keychain holds both,
//! so that a power cut at any moment leaves a till that opens ([`change`]); the old one stays until
//! the till's own backups have the new one too.

use pos_local_db::crypto::{self, DbKey, FileKind};
use pos_sync_http::keychain;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

/// Which of a till's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    /// The one its database opens with.
    Current,
    /// The one its database is about to open with.
    Next,
    /// The one it opened with before; some of its backups may still.
    Previous,
}

#[async_trait::async_trait]
pub trait DbKeyStore: Send + Sync {
    async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String>;
    /// `None` takes it away.
    async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String>;

    async fn get(&self) -> Result<Option<DbKey>, String> {
        self.read(Slot::Current).await
    }
    async fn set(&self, key: &DbKey) -> Result<(), String> {
        self.write(Slot::Current, Some(key)).await
    }
}

/// The OS keychain.
pub struct KeychainDbKey {
    account: String,
}

const SERVICE: &str = "sale-os.database";

impl KeychainDbKey {
    /// The entry of the database in `data_dir`. Phones and tablets have one data folder, whose
    /// path changes with updates on iOS, so there the entry is not named after it.
    pub fn new(data_dir: &Path) -> Self {
        let account = if cfg!(any(target_os = "ios", target_os = "android")) {
            "pos.db".to_owned()
        } else {
            format!("pos.db@{}", data_dir.display())
        };
        Self { account }
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&str) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let account = self.account.clone();
        tokio::task::spawn_blocking(move || f(&account))
            .await
            .map_err(|e| e.to_string())?
    }
}

/// The entry of a slot; the current key's is named as it always was.
fn entry(account: &str, slot: Slot) -> String {
    match slot {
        Slot::Current => account.to_owned(),
        Slot::Next => format!("{account}#next"),
        Slot::Previous => format!("{account}#previous"),
    }
}

#[async_trait::async_trait]
impl DbKeyStore for KeychainDbKey {
    async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String> {
        let text = self.run(move |a| keychain::get(SERVICE, &entry(a, slot))).await?;
        text.map(|t| DbKey::from_recovery_key(&t).map_err(|e| e.to_string()))
            .transpose()
    }

    async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String> {
        let text = key.map(DbKey::stored);
        self.run(move |a| match &text {
            Some(text) => keychain::set(SERVICE, &entry(a, slot), text),
            None => keychain::delete(SERVICE, &entry(a, slot)),
        })
        .await
    }
}

/// In memory (tests).
#[derive(Default)]
pub struct MemoryDbKey(pub Mutex<BTreeMap<Slot, DbKey>>);

#[async_trait::async_trait]
impl DbKeyStore for MemoryDbKey {
    async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.get(&slot).cloned())
    }
    async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String> {
        let mut all = self.0.lock().map_err(|e| e.to_string())?;
        match key {
            Some(key) => all.insert(slot, key.clone()),
            None => all.remove(&slot),
        };
        Ok(())
    }
}

/// No keychain at all: the database stays plain (tests and tools).
pub struct NoDbKey;

#[async_trait::async_trait]
impl DbKeyStore for NoDbKey {
    async fn read(&self, _: Slot) -> Result<Option<DbKey>, String> {
        Ok(None)
    }
    async fn write(&self, _: Slot, _: Option<&DbKey>) -> Result<(), String> {
        Err("no keychain".into())
    }
}

/// Whether this till's data is encrypted, for the Backups page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Encryption {
    On,
    /// Running unencrypted, and why.
    Off(String),
}

/// The key to open the database with at start-up: the stored one; or, for a database that
/// is not encrypted yet (or not there yet), a new one, stored and read back first. `None` with
/// the reason when the keychain cannot be used. An encrypted database without a key stays
/// locked (the recovery-key screen).
pub async fn key_for_start(store: &dyn DbKeyStore, db_path: &Path) -> (Option<DbKey>, Encryption) {
    match store.get().await {
        Ok(Some(k)) => return (Some(after_a_change(store, db_path, k).await), Encryption::On),
        Ok(None) => {}
        Err(e) => {
            tracing::error!(error = %e, "the keychain could not be read");
            return (
                None,
                Encryption::Off(format!("the keychain could not be read: {e}")),
            );
        }
    }
    if crypto::file_kind(db_path) == FileKind::Encrypted {
        // Encrypted, and this computer has no key: needs the owner's recovery key.
        return (None, Encryption::On);
    }
    let key = match DbKey::generate() {
        Ok(k) => k,
        Err(e) => return (None, Encryption::Off(e.to_string())),
    };
    if let Err(e) = store.set(&key).await {
        tracing::warn!(error = %e, "no keychain: the database stays unencrypted");
        return (
            None,
            Encryption::Off(format!("the keychain is not available: {e}")),
        );
    }
    match store.get().await {
        Ok(Some(back)) if back == key => (Some(key), Encryption::On),
        other => {
            tracing::error!(read_back = ?other.map(|k| k.is_some()), "the stored key did not read back");
            (
                None,
                Encryption::Off("the key could not be read back from the keychain".into()),
            )
        }
    }
}

/// Gives the closed database at `path` a new key in place of `old`. Each step leaves a till that
/// opens the next time, whatever happens then: until the file is replaced it opens with `old`, and
/// from then on with the one that is kept as the next ([`after_a_change`]).
pub(crate) async fn change(
    store: &dyn DbKeyStore,
    path: &Path,
    old: &DbKey,
    new: &DbKey,
) -> Result<(), String> {
    store.write(Slot::Next, Some(new)).await?;
    if store.read(Slot::Next).await?.as_ref() != Some(new) {
        return Err("the new key could not be read back from the keychain".into());
    }
    if let Err(e) = crypto::change_key(path, old, new).await {
        let _ = store.write(Slot::Next, None).await;
        return Err(e.to_string());
    }
    take_over(store, old, new).await;
    Ok(())
}

/// The next key is the current one from now on.
async fn take_over(store: &dyn DbKeyStore, old: &DbKey, new: &DbKey) {
    // In this order: at no moment does the database's key stand in none of the slots.
    for (slot, key) in [
        (Slot::Previous, Some(old)),
        (Slot::Current, Some(new)),
        (Slot::Next, None),
    ] {
        if let Err(e) = store.write(slot, key).await {
            tracing::error!(error = %e, ?slot, "a key was not kept; tried again at the next start");
            return;
        }
    }
}

/// The key the database opens with after a change of it that was cut off, or that was not.
async fn after_a_change(store: &dyn DbKeyStore, path: &Path, current: DbKey) -> DbKey {
    let Ok(Some(next)) = store.read(Slot::Next).await else {
        return current;
    };
    crypto::clear_half_done(path);
    if next != current && crypto::key_opens(path, &next).await {
        tracing::warn!("the change of the key is finished now");
        take_over(store, &current, &next).await;
        return next;
    }
    if let Err(e) = store.write(Slot::Next, None).await {
        tracing::warn!(error = %e, "a key that was never used stays in the keychain");
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_is_made_once_and_never_used_unless_it_reads_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("pos.db");
        let store = MemoryDbKey::default();
        let (first, on) = key_for_start(&store, &db).await;
        assert_eq!(on, Encryption::On);
        let (again, _) = key_for_start(&store, &db).await;
        assert_eq!(first, again, "the same key on the next start");

        let (none, off) = key_for_start(&NoDbKey, &db).await;
        assert!(none.is_none());
        assert!(matches!(off, Encryption::Off(_)));
    }

    async fn holds(path: &Path, key: &DbKey) -> i64 {
        let db = pos_local_db::LocalDb::open(&pos_local_db::DbOptions {
            path: path.to_owned(),
            backups_dir: path.with_extension("backups"),
            reader_connections: 1,
            key: Some(key.clone()),
        })
        .await
        .unwrap();
        let version = db.schema_version().await.unwrap();
        db.close().await;
        version
    }

    /// Stops after so many writes, as a power cut does.
    struct CutOff<'a>(&'a MemoryDbKey, Mutex<usize>);

    #[async_trait::async_trait]
    impl DbKeyStore for CutOff<'_> {
        async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String> {
            self.0.read(slot).await
        }
        async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String> {
            {
                let mut left = self.1.lock().unwrap();
                if *left == 0 {
                    return Err("the power went".into());
                }
                *left -= 1;
            }
            self.0.write(slot, key).await
        }
    }

    #[tokio::test]
    async fn a_change_of_the_key_that_is_cut_off_leaves_a_till_that_opens() {
        for writes in 0..=5 {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join("pos.db");
            let kept = MemoryDbKey::default();
            let (old, _) = key_for_start(&kept, &path).await;
            let old = old.unwrap();
            let was = holds(&path, &old).await;
            let new = DbKey::generate().unwrap();
            let done = change(&CutOff(&kept, Mutex::new(writes)), &path, &old, &new).await;
            // Half of a new file lies about.
            std::fs::write(dir.path().join("pos.db.encrypting"), b"half").unwrap();

            let (key, on) = key_for_start(&kept, &path).await;
            assert_eq!(on, Encryption::On);
            let key = key.unwrap();
            assert_eq!(holds(&path, &key).await, was, "after {writes} writes");
            assert_eq!(
                key,
                if done.is_ok() { new.clone() } else { old.clone() },
                "after {writes}"
            );
            assert_eq!(kept.read(Slot::Next).await.unwrap(), None);
            assert_eq!(kept.get().await.unwrap(), Some(key.clone()));
            let previous = kept.read(Slot::Previous).await.unwrap();
            assert_eq!(previous, (key == new).then_some(old));
            assert!(!dir.path().join("pos.db.encrypting").exists() || writes == 0 || writes >= 4);
        }
    }
}
