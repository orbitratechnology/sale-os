//! Backups and restore (E19-T03), owner only: the backups there are, "Back up now", the second
//! folder (chosen in the system dialog, opened by Rust), a full check of a backup, and restore.

use crate::api::app::err;
use crate::backups::{At, Backups, Opened};
use crate::{ApiError, AppServices, card_guard};
use pos_domain::{ErrorCode, Permission, Timestamp};
use pos_local_db::backup::{self, BackupInfo, BackupKind};
use pos_local_db::{LocalDb, SqliteStore};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupDto {
    /// The file name: how the UI names a backup (never a path).
    pub id: String,
    /// `hourly`, `daily`, `shutdown`, `pre_migration`, `manual` or `pre_restore`.
    pub kind: String,
    /// RFC 3339.
    pub created_at: String,
    pub size_kb: u32,
    /// Not known when its description is gone.
    pub sales: Option<u32>,
    /// Only in the second folder (the copy on this computer was pruned or lost).
    pub second_folder_only: bool,
    /// Only in the cloud: it is fetched when it is checked or restored.
    pub cloud_only: bool,
}

/// This till's backups in the cloud (ADR-028).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudCopyDto {
    /// When the newest backup there was made (RFC 3339).
    pub last_at: Option<String>,
    /// The last attempt to send one failed with this.
    pub problem: Option<ErrorCode>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatusDto {
    pub backups: Vec<BackupDto>,
    /// Where the second copies go, as the system names the folder (shown to the owner).
    pub second_folder: Option<String>,
    /// The last copy to it failed with this.
    pub second_folder_problem: Option<String>,
    /// Where they went is not known any more: the note of it was damaged.
    pub second_folder_forgotten: bool,
    /// A linked register gets its sales after the backup back from the cloud; an unlinked one
    /// loses them.
    pub linked: bool,
    /// The database and backups are encrypted (ADR-023).
    pub encrypted: bool,
    /// Why they are not, when they are not.
    pub encryption_problem: Option<String>,
    /// The owner confirmed writing the recovery key down.
    pub recovery_key_confirmed: bool,
    /// Only a linked till has any. One that is not encrypted sends none.
    pub cloud: Option<CloudCopyDto>,
}

/// A finished full data export (E19-T04).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataExportDto {
    /// Where the owner chose to save it (shown to the owner).
    pub path: String,
    pub file_name: String,
    pub tables: u32,
    pub rows: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCheckDto {
    pub restorable: bool,
    pub problem: Option<String>,
    pub too_new: bool,
}

fn dto((b, at): (BackupInfo, At)) -> BackupDto {
    BackupDto {
        id: b.id,
        kind: b.meta.kind.as_str().into(),
        created_at: Timestamp::from_millis(b.meta.created_at).to_rfc3339(),
        size_kb: u32::try_from(b.size_bytes / 1024).unwrap_or(u32::MAX),
        sales: b.meta.sales.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        second_folder_only: at == At::Second,
        cloud_only: at == At::Cloud,
    }
}

pub(super) fn backups(services: &AppServices) -> Result<&Arc<Backups>, ApiError> {
    services
        .backups
        .as_ref()
        .ok_or_else(|| ApiError::coded(ErrorCode::StoreIo, "the database is not open"))
}

async fn owner(services: &AppServices) -> Result<pos_application::context::CommandContext, ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(Permission::SettingsEdit).map_err(err)?;
    Ok(ctx)
}

async fn status(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    let b = backups(services)?;
    let link = services
        .app()?
        .queries
        .sync_status()
        .await
        .map_err(|e| err(e.into()))?
        .link_state;
    let linked = link == "linked";
    let cloud = match b.cloud().filter(|_| linked) {
        Some(c) => Some(CloudCopyDto {
            last_at: b
                .sent_made_at()
                .await
                .map(|ms| Timestamp::from_millis(ms).to_rfc3339()),
            problem: c.problem(),
        }),
        None => None,
    };
    Ok(BackupStatusDto {
        backups: b.all().await.into_iter().map(dto).collect(),
        second_folder: b.second_name(),
        second_folder_problem: b.secondary_state().problem,
        second_folder_forgotten: b.forgotten(),
        linked,
        encrypted: b.db().key().is_some(),
        encryption_problem: match &services.encryption {
            crate::db_key::Encryption::Off(why) => Some(why.clone()),
            crate::db_key::Encryption::On => None,
        },
        recovery_key_confirmed: b.recovery_key_confirmed(),
        cloud,
    })
}

/// Asks the cloud which backups of this till it has; from then on [`backup_status`] lists them.
/// Apart from it, so the page does not wait for the network.
pub async fn backup_look_in_cloud(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    let now = status(services).await?;
    let Some(cloud) = backups(services)?.cloud().filter(|_| now.linked) else {
        return Ok(now);
    };
    cloud
        .look()
        .await
        .map_err(|c| ApiError::coded(c, "the cloud did not say which backups it has"))?;
    status(services).await
}

/// Makes a backup now and sends it to the cloud.
pub async fn backup_send_to_cloud(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    let ctx = owner(services).await?;
    let b = backups(services)?;
    if b.db().key().is_none() {
        return Err(ApiError::coded(
            ErrorCode::ValidationFailed,
            "Only encrypted backups go to the cloud.",
        ));
    }
    if status(services).await?.cloud.is_none() {
        return Err(ApiError::coded(
            ErrorCode::ValidationFailed,
            "This till is not linked to a cloud.",
        ));
    }
    let made = b
        .make(BackupKind::Manual)
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    services
        .app()?
        .backup_audit
        .created(&ctx, &made.id, made.meta.sales.unwrap_or(0))
        .await
        .map_err(err)?;
    b.send(Some(made))
        .await
        .map_err(|c| ApiError::coded(c, "the backup was not sent to the cloud"))?;
    status(services).await
}

/// The backups on this computer, in the second folder and in the cloud, newest first.
pub async fn backup_status(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    status(services).await
}

/// Makes a backup now (and its second copy), audited as `backup.created`.
pub async fn backup_now(services: &AppServices) -> Result<BackupDto, ApiError> {
    let ctx = owner(services).await?;
    let made = backups(services)?
        .make(BackupKind::Manual)
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    services
        .app()?
        .backup_audit
        .created(&ctx, &made.id, made.meta.sales.unwrap_or(0))
        .await
        .map_err(err)?;
    Ok(dto((made, At::Here)))
}

/// Asks for the second folder in the system dialog; cancelling changes nothing.
pub async fn backup_choose_folder(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    let b = backups(services)?;
    let io = |e: std::io::Error| ApiError::coded(ErrorCode::StoreIo, e.to_string());
    let chosen = if let Some(phone) = b.phone() {
        let answer = phone.choose().await;
        match answer.map_err(|e| ApiError::coded(ErrorCode::StoreIo, e))? {
            Some(place) => {
                b.set_place(place).map_err(io)?;
                true
            }
            None => false,
        }
    } else if let Ok(Some(folder)) = services.file_dialog.folder().await {
        b.set_folder(folder).map_err(io)?;
        true
    } else {
        false
    };
    if chosen && let Err(e) = b.copy_newest().await {
        return Err(ApiError::coded(
            ErrorCode::StoreIo,
            format!("Backups cannot be written to that folder: {e}"),
        ));
    }
    status(services).await
}

/// Stops copying backups to a second folder.
pub async fn backup_clear_folder(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    backups(services)?
        .clear_second()
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))?;
    status(services).await
}

/// A backup by its id, as a file to open.
async fn opened(b: &Backups, id: &str) -> Result<(BackupInfo, Opened), ApiError> {
    let found = b
        .find(id)
        .await
        .ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "no such backup"))?;
    let file = b.open(&found).await?;
    Ok((found.0, file))
}

/// A full `integrity_check` of one backup.
pub async fn backup_verify(services: &AppServices, backup_id: String) -> Result<BackupCheckDto, ApiError> {
    card_guard::check("backup_verify", &json!({"backupId": &backup_id}))?;
    owner(services).await?;
    let b = backups(services)?;
    let (_, file) = opened(b, &backup_id).await?;
    let v = backup::verify(&file.path, b.db().key(), b.work())
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    Ok(BackupCheckDto {
        restorable: v.restorable(),
        problem: v.problem,
        too_new: v.too_new,
    })
}

/// Restores a backup, then restarts the app. The database it replaces is kept as a
/// `pre_restore` backup. On a register that is not linked, sales made after the backup are
/// lost: `confirm_loss` must say the owner saw that. A linked register gets them back from the
/// cloud after the restart, so the cloud must be reachable now and the backup must be from this
/// same link.
pub async fn backup_restore(
    services: &AppServices,
    backup_id: String,
    confirm_loss: bool,
) -> Result<(), ApiError> {
    card_guard::check("backup_restore", &json!({"backupId": &backup_id}))?;
    let ctx = owner(services).await?;
    let st = status(services).await?;
    let b = backups(services)?;
    let (found, file) = opened(b, &backup_id).await?;
    let v = backup::verify(&file.path, b.db().key(), b.work())
        .await
        .map_err(|e| ApiError::from_error(&e))?;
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
    if st.linked {
        linked_restore_allowed(services, b, &file.path).await?;
    } else if !confirm_loss {
        return Err(ApiError::coded(
            ErrorCode::ValidationFailed,
            "Confirm that sales made after the backup will be lost.",
        ));
    }
    let _no_backup = b.hold().await;
    let db = b.db().clone();
    let opts = db.options();
    db.close().await;
    let report = backup::restore(&opts, &file.path)
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    // The restored database records who restored what, then the app starts again on it.
    let reopened = LocalDb::open(&opts).await.map_err(|e| ApiError::from_error(&e))?;
    if st.linked {
        // Before anything else can write: the sync loop brings this till's later events back
        // first, and new syncing writes wait for them (SYNC_REPLAY_PENDING).
        if let Err(e) = backup::begin_replay(&reopened).await {
            tracing::error!(error = %e, "restored, but the replay from the cloud could not be scheduled");
        }
    }
    let audit = pos_application::backups::BackupAudit {
        store: Arc::new(SqliteStore::new(reopened.clone())),
    };
    let audited = audit
        .restored(
            &ctx,
            &found.id,
            found.meta.created_at,
            report.kept.as_ref().map(|k| k.id.as_str()),
        )
        .await;
    reopened.close().await;
    if let Err(e) = audited {
        tracing::warn!(error = %e, "restored, but the audit row could not be written");
    }
    (services.restart)();
    Ok(())
}

/// A linked register may restore a backup made while it had this same link, and only while the
/// cloud answers (its later sales must come back from there).
async fn linked_restore_allowed(
    services: &AppServices,
    b: &Backups,
    backup_path: &std::path::Path,
) -> Result<(), ApiError> {
    let (state, device) = backup::link_of(backup_path, b.db().key(), b.work())
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    let current = backup::device_of(b.db())
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    if state != "linked" || device != current {
        return Err(ApiError::coded(
            ErrorCode::ValidationFailed,
            "That backup was made before this till was linked to the cloud as it is now. Choose a backup made since.",
        ));
    }
    let cloud = services.cloud.as_ref().ok_or_else(|| {
        ApiError::coded(
            ErrorCode::SyncOffline,
            "The cloud cannot be reached from this till.",
        )
    })?;
    cloud.reports.transport.replay(0, 1).await.map_err(|_| {
        ApiError::coded(
            ErrorCode::SyncOffline,
            "The cloud cannot be reached. A linked till restores only while online, so its sales after the backup can come back.",
        )
    })?;
    Ok(())
}

/// E19-T04: every table of this till's database as CSV in one ZIP, with a manifest, saved where
/// the owner chooses in the system dialog (null: cancelled; nothing written or audited). PIN
/// hashes are left out. Audited `data.exported` with the file's name.
pub async fn data_export_full(services: &AppServices) -> Result<Option<DataExportDto>, ApiError> {
    let ctx = owner(services).await?;
    let b = backups(services)?;
    let now = ctx.clock.now();
    let date: String = now.to_rfc3339().chars().take(10).collect();
    let Some(path) = services
        .save_where(&format!("sale-os-export-{date}.zip"), "ZIP", "zip")
        .await
    else {
        return Ok(None);
    };
    let manifest =
        pos_local_db::full_export::write(b.db(), &path, env!("CARGO_PKG_VERSION"), now.as_millis())
            .await
            .map_err(|e| ApiError::from_error(&e))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    services
        .app()?
        .backup_audit
        .data_exported(&ctx, &file_name, manifest.tables.len(), manifest.total_rows())
        .await
        .map_err(err)?;
    services.file_dialog.saved(&path);
    Ok(Some(DataExportDto {
        path: path.display().to_string(),
        file_name,
        tables: u32::try_from(manifest.tables.len()).unwrap_or(u32::MAX),
        rows: u32::try_from(manifest.total_rows()).unwrap_or(u32::MAX),
    }))
}

/// ADR-023: the database recovery key, for the owner to write down (audited
/// `security.recovery_key_viewed`; the key itself is never recorded). Without it, a backup
/// cannot be read on another computer.
pub async fn security_recovery_key(services: &AppServices) -> Result<String, ApiError> {
    let ctx = owner(services).await?;
    let key =
        backups(services)?.db().key().cloned().ok_or_else(|| {
            ApiError::coded(ErrorCode::ValidationFailed, "This till's data is not encrypted.")
        })?;
    services
        .app()?
        .backup_audit
        .recovery_key_viewed(&ctx)
        .await
        .map_err(err)?;
    Ok(key.recovery_key())
}

/// The owner wrote the recovery key down: the Backups page stops asking.
pub async fn security_recovery_key_confirmed(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    backups(services)?
        .confirm_recovery_key()
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))?;
    status(services).await
}

/// ADR-023: when the database is encrypted and this computer has no key for it (a new Windows
/// account, a reinstalled PC, a backup copied from another till), the owner types the recovery
/// key. It is checked against the database, kept in the keychain, and the app restarts. Needs
/// no session (nobody can sign in to a locked database); refused when the database is open.
pub async fn db_unlock(services: &AppServices, recovery_key: String) -> Result<(), ApiError> {
    match services.app() {
        Err(e) if e.code == ErrorCode::StoreLocked => {}
        _ => {
            return Err(ApiError::coded(
                ErrorCode::ValidationFailed,
                "The database is not locked.",
            ));
        }
    }
    let key = pos_local_db::crypto::DbKey::from_recovery_key(&recovery_key)
        .map_err(|e| ApiError::coded(ErrorCode::ValidationFailed, e.to_string()))?;
    let path = pos_local_db::DbOptions::in_dir(&services.data_dir).path;
    if !pos_local_db::crypto::key_opens(&path, &key).await {
        return Err(ApiError::coded(
            ErrorCode::StoreLocked,
            "That recovery key does not open this till's data. Check it and try again.",
        ));
    }
    services.db_keys.set(&key).await.map_err(|e| {
        ApiError::coded(
            ErrorCode::StoreIo,
            format!("The key is right, but the keychain could not keep it: {e}"),
        )
    })?;
    tracing::warn!("database unlocked with the recovery key; restarting");
    (services.restart)();
    Ok(())
}
