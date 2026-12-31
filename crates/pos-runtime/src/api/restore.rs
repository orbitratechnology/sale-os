//! A till brought back from its backup in the cloud, on a device where no shop is set up yet
//! (ADR-028). The owner signs in to the cloud, chooses the backup and types the recovery key;
//! nobody is signed in to the till, and nothing here works once a shop is set up.

use crate::backups::Backups;
use crate::cloud_backups::{Pieces, fetch, info, owner_error};
use crate::db_key::Encryption;
use crate::phone_folder::Fetched;
use crate::services::Cloud;
use crate::{ApiError, AppServices, card_guard};
use pos_application::link::{DeviceRegistration, LinkError, LinkStore, OwnerSession};
use pos_application::queries::SetupQueries;
use pos_domain::{ErrorCode, Secret, Timestamp};
use pos_local_db::backup::{self, BackupKind};
use pos_local_db::crypto::{self, DbKey};
use pos_local_db::{DbOptions, LocalDb, SqliteStore};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Between the owner's sign-in and the restore; memory only.
#[derive(Default)]
pub(crate) struct Restoring {
    pub owner: Option<OwnerSession>,
    /// A backup that was fetched and is whole: a mistyped key does not fetch it again.
    fetched: Option<(String, PathBuf, Fetched)>,
}

/// A till with backups in the cloud.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudTillDto {
    pub business_id: String,
    pub business_name: String,
    pub register_code: String,
    pub register_name: String,
    /// Newest first.
    pub backups: Vec<CloudTillBackupDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudTillBackupDto {
    pub id: String,
    /// RFC 3339.
    pub created_at: String,
    pub size_kb: u32,
    pub sales: u32,
}

fn refused(why: &str) -> ApiError {
    ApiError::coded(ErrorCode::ValidationFailed, why)
}

/// The cloud and the backups, on a device where no shop is set up.
async fn unused_device(services: &AppServices) -> Result<(&Cloud, &Backups), ApiError> {
    let shop = services
        .app()?
        .queries
        .register_context()
        .await
        .map_err(|e| ApiError::from_error(&pos_application::context::AppError::from(e)))?;
    if shop.is_some() {
        return Err(refused("A shop is already set up on this device."));
    }
    Ok((super::sync::cloud(services)?, super::backup::backups(services)?))
}

/// Whether a till can be brought back from the cloud here: no shop is set up, there is a cloud,
/// and this device can keep a key.
pub async fn cloud_restore_offered(services: &AppServices) -> Result<bool, ApiError> {
    Ok(services.encryption == Encryption::On && unused_device(services).await.is_ok())
}

/// The owner signs in to the cloud; the answer is every till of theirs that has backups there.
/// The password is passed through once and never stored or logged.
pub async fn cloud_restore_sign_in(
    services: &AppServices,
    email: String,
    password: String,
) -> Result<Vec<CloudTillDto>, ApiError> {
    card_guard::check("cloud_restore_sign_in", &json!({"email": &email}))?;
    let (cloud, _) = unused_device(services).await?;
    let account = &cloud.link.account;
    let owner = account
        .login(email.trim(), &Secret::new(password))
        .await
        .map_err(owner_error)?;
    let mut tills: Vec<CloudTillDto> = Vec::new();
    for business in account.businesses(&owner).await.map_err(owner_error)? {
        let backups = match cloud.client.owner_backups(&owner, business.business_id).await {
            Ok(all) => all,
            // One about to be deleted.
            Err(LinkError::NotFound) => continue,
            Err(e) => return Err(owner_error(e)),
        };
        let from = tills.len();
        for b in &backups {
            let i = info(b);
            let line = CloudTillBackupDto {
                id: i.id,
                created_at: Timestamp::from_millis(i.meta.created_at).to_rfc3339(),
                size_kb: u32::try_from(i.size_bytes / 1024).unwrap_or(u32::MAX),
                sales: i.meta.sales.map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
            };
            match tills[from..]
                .iter_mut()
                .find(|t| t.register_code == b.register_code)
            {
                Some(till) => till.backups.push(line),
                None => tills.push(CloudTillDto {
                    business_id: business.business_id.to_string(),
                    business_name: business.name.clone(),
                    register_code: b.register_code.clone(),
                    register_name: b.register_name.clone(),
                    backups: vec![line],
                }),
            }
        }
        tills[from..].sort_by(|a, b| a.register_code.cmp(&b.register_code));
    }
    cloud.restoring.lock().await.owner = Some(owner);
    Ok(tills)
}

/// Brings the till back here, then restarts the app. The device it was on, if it still runs, is
/// disconnected from the cloud: one till has one device. Nothing is changed, here or in the
/// cloud, until the backup was fetched, opened with the key and found whole.
pub async fn cloud_restore(
    services: &AppServices,
    business_id: String,
    backup_id: String,
    recovery_key: String,
) -> Result<(), ApiError> {
    card_guard::check(
        "cloud_restore",
        &json!({"businessId": &business_id, "backupId": &backup_id}),
    )?;
    let (cloud, b) = unused_device(services).await?;
    if services.encryption != Encryption::On {
        return Err(refused("This device cannot keep the key."));
    }
    let key = DbKey::from_recovery_key(&recovery_key).map_err(|e| refused(&e.to_string()))?;
    let business: Uuid = business_id.parse().map_err(|_| refused("no such business"))?;
    let mut restoring = cloud.restoring.lock().await;
    let owner = restoring
        .owner
        .clone()
        .ok_or_else(|| ApiError::coded(ErrorCode::AuthRequired, "sign in to the cloud first"))?;
    let file = match &restoring.fetched {
        Some((id, path, _)) if *id == backup_id => path.clone(),
        _ => {
            restoring.fetched = None;
            let (path, own) = bring(cloud, &owner, business, &backup_id, b.work()).await?;
            restoring.fetched = Some((backup_id, path.clone(), own));
            path
        }
    };
    if !crypto::key_opens(&file, &key).await {
        return Err(ApiError::coded(
            ErrorCode::StoreLocked,
            "That recovery key does not open this backup.",
        ));
    }
    let store = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    let v = backup::verify(&file, Some(&key), b.work()).await.map_err(store)?;
    if !v.restorable() {
        return Err(ApiError::coded(
            if v.too_new {
                ErrorCode::StoreSchemaTooNew
            } else {
                ErrorCode::StoreCorrupt
            },
            "That backup cannot be restored: it failed its check.",
        ));
    }

    // Everything the till needs is written into a copy; only the finished one is put in place.
    let own = Fetched::new(b.work()).map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))?;
    let ready = moved_here(cloud, &owner, business, &file, &key, own.dir()).await?;
    let _no_backup = b.hold().await;
    let db = b.db().clone();
    let (mut opts, old_key) = (db.options(), db.key().cloned());
    db.close().await;
    opts.key = Some(key.clone());
    backup::install(&opts, old_key.as_ref(), &ready)
        .await
        .map_err(store)?;
    if let Err(e) = services.db_keys.set(&key).await {
        // The app then starts locked, and asks for the same recovery key.
        tracing::error!(error = %e, "the restored till's key was not kept");
    }
    *restoring = Restoring::default();
    tracing::warn!("this till was brought back from the cloud; restarting");
    (services.restart)();
    Ok(())
}

async fn bring(
    cloud: &Cloud,
    owner: &OwnerSession,
    business: Uuid,
    id: &str,
    work: &Path,
) -> Result<(PathBuf, Fetched), ApiError> {
    let all = cloud
        .client
        .owner_backups(owner, business)
        .await
        .map_err(owner_error)?;
    let size = all
        .iter()
        .find(|b| b.backup_id == id)
        .map(|b| b.size_bytes)
        .ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "no such backup"))?;
    let from = OwnersPieces {
        cloud,
        owner,
        business,
    };
    fetch(&from, id, size, work).await
}

struct OwnersPieces<'a> {
    cloud: &'a Cloud,
    owner: &'a OwnerSession,
    business: Uuid,
}

#[async_trait::async_trait]
impl Pieces for OwnersPieces<'_> {
    async fn piece(&self, backup_id: &str, n: u64) -> Result<Vec<u8>, ApiError> {
        self.cloud
            .client
            .owner_backup_piece(self.owner, self.business, backup_id, n)
            .await
            .map_err(owner_error)
    }
}

/// Registers this device as the till in `file` and gives the till's database made its own, as one
/// file in `dir`.
pub(super) async fn moved_here(
    cloud: &Cloud,
    owner: &OwnerSession,
    business: Uuid,
    file: &Path,
    key: &DbKey,
    dir: &Path,
) -> Result<PathBuf, ApiError> {
    let store = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    let io = |e: std::io::Error| ApiError::coded(ErrorCode::StoreIo, e.to_string());
    let mut opts = DbOptions::in_dir(dir).with_key(key.clone());
    opts.reader_connections = 1;
    std::fs::copy(file, &opts.path).map_err(io)?;
    // An older till's data is brought up to date here.
    let db = LocalDb::open(&opts).await.map_err(store)?;
    let made = async {
        let facts = SqliteStore::new(db.clone())
            .link_facts()
            .await
            .map_err(|e| ApiError::from_error(&pos_application::context::AppError::from(e)))?;
        if facts.link_state != "linked" || facts.business.business_id != business {
            return Err(ApiError::coded(
                ErrorCode::StoreCorrupt,
                "that backup is not of a till linked to this business",
            ));
        }
        let installation_id = Uuid::now_v7();
        let registered = cloud
            .link
            .account
            .register_device(
                owner,
                &DeviceRegistration {
                    business_id: business,
                    register_id: facts.register_id,
                    register_name: facts.register_name,
                    register_code: Some(facts.register_code),
                    location: Some((facts.location_id, facts.location_name)),
                    installation_id,
                    app_version: cloud.link.app_version.clone(),
                    replace_existing: true,
                },
            )
            .await
            .map_err(owner_error)?;
        cloud
            .link
            .credentials
            .set_refresh_token(registered.refresh_token)
            .await
            .map_err(owner_error)?;
        backup::move_to_device(
            &db,
            &installation_id.to_string(),
            &registered.device_id.to_string(),
        )
        .await
        .map_err(store)?;
        db.backup(BackupKind::Manual).await.map_err(store)
    }
    .await;
    db.close().await;
    Ok(made?.path)
}
