//! Where the device's refresh token lives (ADR-013): the OS keychain (Keychain on macOS,
//! Credential Manager on Windows, the Secret Service on Linux). Only the refresh token; the
//! access token stays in memory.

use crate::keychain;
use pos_application::link::{CredentialStore, LinkError};
use pos_domain::Secret;
use std::sync::Mutex;

/// In memory only: tests, and a session that should forget on exit.
#[derive(Default)]
pub struct MemoryCredentials(Mutex<Option<Secret<String>>>);

#[async_trait::async_trait]
impl CredentialStore for MemoryCredentials {
    async fn get_refresh_token(&self) -> Result<Option<Secret<String>>, LinkError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| LinkError::Credentials("poisoned".into()))?
            .clone())
    }
    async fn set_refresh_token(&self, token: Secret<String>) -> Result<(), LinkError> {
        *self
            .0
            .lock()
            .map_err(|_| LinkError::Credentials("poisoned".into()))? = Some(token);
        Ok(())
    }
    async fn clear(&self) -> Result<(), LinkError> {
        *self
            .0
            .lock()
            .map_err(|_| LinkError::Credentials("poisoned".into()))? = None;
        Ok(())
    }
}

/// The OS keychain entry `service` / `account` (one per installation).
pub struct KeychainCredentials {
    pub service: String,
    pub account: String,
}

impl KeychainCredentials {
    pub fn new(installation_id: &str) -> Self {
        Self {
            service: "sale-os.device".into(),
            account: installation_id.into(),
        }
    }

    /// The platform APIs block (and the Secret Service client runs its own runtime).
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&str, &str) -> Result<T, String> + Send + 'static,
    ) -> Result<T, LinkError> {
        let (service, account) = (self.service.clone(), self.account.clone());
        tokio::task::spawn_blocking(move || f(&service, &account).map_err(LinkError::Credentials))
            .await
            .map_err(|e| LinkError::Credentials(e.to_string()))?
    }
}

#[async_trait::async_trait]
impl CredentialStore for KeychainCredentials {
    async fn get_refresh_token(&self) -> Result<Option<Secret<String>>, LinkError> {
        Ok(self.run(keychain::get).await?.map(Secret::new))
    }
    async fn set_refresh_token(&self, token: Secret<String>) -> Result<(), LinkError> {
        self.run(move |s, a| keychain::set(s, a, token.expose())).await
    }
    async fn clear(&self) -> Result<(), LinkError> {
        self.run(keychain::delete).await
    }
}
