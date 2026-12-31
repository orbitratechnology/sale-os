//! The sync transport (E17-T03/T07 ports) for a linked register.

use crate::client::CloudClient;
use pos_application::link::{CredentialStore, SessionSeed};
use pos_application::sync::{SyncTransport, TransportError};
use pos_domain::Secret;
use pos_sync::backups::{BackupProgress, CloudBackup, NewBackup};
use pos_sync::pull::{BootstrapPage, ChangesResponse, ReplayPage};
use pos_sync::reports::{GroupBy, SalesReport};
use pos_sync::{PushRequest, PushResponse};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Refresh this long before the access token expires.
const MARGIN: Duration = Duration::from_secs(60);

type HearsEpoch = Box<dyn Fn(&str) + Send + Sync>;

/// A linked register's connection: the cached device token, refreshed with the refresh
/// token from the credential store when it is about to expire or is refused.
pub struct DeviceSession {
    client: CloudClient,
    credentials: Arc<dyn CredentialStore>,
    access: Mutex<Option<(Secret<String>, Instant)>>,
    /// One refresh at a time: two concurrent rotations of one refresh token would look like
    /// reuse to the cloud, which revokes the device.
    refreshing: tokio::sync::Mutex<()>,
    /// Hears the main till's epoch with each new token.
    epoch: OnceLock<HearsEpoch>,
}

impl DeviceSession {
    pub fn new(client: CloudClient, credentials: Arc<dyn CredentialStore>) -> Self {
        Self {
            client,
            credentials,
            access: Mutex::new(None),
            refreshing: tokio::sync::Mutex::new(()),
            epoch: OnceLock::new(),
        }
    }

    /// `hears` is told the main till's epoch whenever this till gets a new token. The first stays.
    pub fn when_told_the_epoch(&self, hears: impl Fn(&str) + Send + Sync + 'static) {
        let _ = self.epoch.set(Box::new(hears));
    }

    /// The last of this register's events that the server has.
    pub async fn ack(&self) -> Result<u64, TransportError> {
        self.call(|t| async move { self.client.ack(&t).await }).await
    }

    fn cached(&self) -> Option<Secret<String>> {
        let guard = self.access.lock().ok()?;
        let (token, until) = guard.as_ref()?;
        (Instant::now() + MARGIN < *until).then(|| token.clone())
    }

    fn forget(&self) {
        if let Ok(mut g) = self.access.lock() {
            *g = None;
        }
    }

    /// A usable access token: the cached one, or a fresh one from a refresh.
    async fn token(&self) -> Result<Secret<String>, TransportError> {
        if let Some(t) = self.cached() {
            return Ok(t);
        }
        let _one = self.refreshing.lock().await;
        if let Some(t) = self.cached() {
            return Ok(t);
        }
        let refresh = self
            .credentials
            .get_refresh_token()
            .await
            .map_err(|_| TransportError::Unauthorized)?
            .ok_or(TransportError::Unauthorized)?;
        let fresh = self.client.refresh(&refresh).await?;
        // The old refresh token is spent now: keep the new one before anything else.
        if self
            .credentials
            .set_refresh_token(fresh.refresh_token)
            .await
            .is_err()
        {
            tracing::error!("could not store the rotated refresh token");
            return Err(TransportError::Unauthorized);
        }
        self.seed(fresh.access_token.clone(), fresh.expires_in);
        if let (Some(epoch), Some(hears)) = (&fresh.epoch, self.epoch.get()) {
            hears(epoch);
        }
        Ok(fresh.access_token)
    }

    /// Runs a call, refreshing once if the access token was refused.
    async fn call<T, F, Fut>(&self, f: F) -> Result<T, TransportError>
    where
        F: Fn(Secret<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, TransportError>>,
    {
        let token = self.token().await?;
        match f(token).await {
            Err(TransportError::Unauthorized) => {
                self.forget();
                f(self.token().await?).await
            }
            other => other,
        }
    }

    // ---------- this register's own backups (ADR-028) ----------

    pub async fn start_backup(&self, new: &NewBackup) -> Result<BackupProgress, TransportError> {
        self.call(|t| async move { self.client.start_backup(&t, new).await })
            .await
    }

    pub async fn send_backup_piece(
        &self,
        backup_id: &str,
        n: u64,
        piece: &[u8],
    ) -> Result<BackupProgress, TransportError> {
        self.call(|t| async move {
            self.client
                .send_backup_piece(&t, backup_id, n, piece.to_vec())
                .await
        })
        .await
    }

    pub async fn backups(&self) -> Result<Vec<CloudBackup>, TransportError> {
        self.call(|t| async move { self.client.backups(&t).await }).await
    }

    pub async fn backup_piece(&self, backup_id: &str, n: u64) -> Result<Vec<u8>, TransportError> {
        self.call(|t| async move { self.client.backup_piece(&t, backup_id, n).await })
            .await
    }
}

impl SessionSeed for DeviceSession {
    fn seed(&self, access_token: Secret<String>, expires_in_secs: i64) {
        let ttl = Duration::from_secs(u64::try_from(expires_in_secs).unwrap_or(0));
        if let Ok(mut g) = self.access.lock() {
            *g = Some((access_token, Instant::now() + ttl));
        }
    }
}

#[async_trait::async_trait]
impl SyncTransport for DeviceSession {
    async fn push(&self, request: PushRequest) -> Result<PushResponse, TransportError> {
        self.call(|t| {
            let request = request.clone();
            async move { self.client.push(&t, &request).await }
        })
        .await
    }

    async fn changes(
        &self,
        cursor: Option<String>,
        limit: u32,
        unsent: Option<u64>,
    ) -> Result<ChangesResponse, TransportError> {
        self.call(|t| {
            let cursor = cursor.clone();
            async move { self.client.changes(&t, cursor.as_deref(), limit, unsent).await }
        })
        .await
    }

    async fn sales_report(
        &self,
        from: &str,
        to: &str,
        group_by: GroupBy,
    ) -> Result<SalesReport, TransportError> {
        self.call(|t| async move { self.client.sales_report(&t, from, to, group_by).await })
            .await
    }

    async fn bootstrap(&self, page: Option<String>) -> Result<BootstrapPage, TransportError> {
        self.call(|t| {
            let page = page.clone();
            async move { self.client.bootstrap(&t, page.as_deref()).await }
        })
        .await
    }

    async fn replay(&self, after: u64, limit: u32) -> Result<ReplayPage, TransportError> {
        self.call(|t| async move { self.client.replay(&t, after, limit).await })
            .await
    }
}
