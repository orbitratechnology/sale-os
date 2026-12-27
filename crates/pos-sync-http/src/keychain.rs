//! The operating system's keychain: Keychain on macOS and iOS, Credential Manager on Windows,
//! the Secret Service on Linux, and the Keystore on Android. An entry is `service` / `account`.
//!
//! Every call blocks (the platforms' APIs do), so callers use the blocking pool.

/// The entry's text, `None` when there is no such entry.
///
/// # Errors
/// The keychain could not be used, in the platform's words.
pub fn get(service: &str, account: &str) -> Result<Option<String>, String> {
    match os::entry(service, account)?.get_password() {
        Ok(text) => Ok(Some(text)),
        Err(os::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the entry, replacing what it held.
///
/// # Errors
/// The keychain could not be used.
pub fn set(service: &str, account: &str, text: &str) -> Result<(), String> {
    os::entry(service, account)?
        .set_password(text)
        .map_err(|e| e.to_string())
}

/// Removes the entry; one that is not there is fine.
///
/// # Errors
/// The keychain could not be used.
pub fn delete(service: &str, account: &str) -> Result<(), String> {
    match os::entry(service, account)?.delete_credential() {
        Ok(()) | Err(os::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(target_os = "android"))]
mod os {
    pub use keyring::Error;

    pub fn entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(service, account).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "android")]
mod os {
    pub use keyring_core::Error;

    pub fn entry(service: &str, account: &str) -> Result<keyring_core::Entry, String> {
        // The app's context is there once its activity started, before any database is opened.
        if keyring_core::get_default_store().is_none() {
            let store = android_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
            keyring_core::set_default_store(store);
        }
        keyring_core::Entry::new(service, account).map_err(|e| e.to_string())
    }
}
