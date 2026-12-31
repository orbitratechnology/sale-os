//! Backups and restore (E19-T03), owner only: the backups there are, "Back up now", the places
//! copies go to (a folder is chosen in the system dialog), a full check of a backup, and restore.

use crate::api::app::err;
use crate::backups::{AddError, At, Backups, Opened, now_ms};
use crate::places::{self, To, Trouble};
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
    /// Only in this place (the copy on this computer was cleared away or lost).
    pub only_in: Option<String>,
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
    /// Where copies go.
    pub places: Vec<BackupPlaceDto>,
    /// Drives on the web whose folders are on this computer and get no copies yet.
    pub drives: Vec<FoundDriveDto>,
    /// Another place can be added.
    pub room: bool,
    /// Where the copies went is not known any more: the note of it was damaged.
    pub places_forgotten: bool,
    /// When the last copy that is not on this computer's own disk was made (RFC 3339).
    pub safe_at: Option<String>,
    /// So many days without such a copy, once they are worth a word.
    pub days_without: Option<u32>,
    /// After so many days; 0 is never.
    pub remind_after: u32,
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

/// A place that gets copies of the backups.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPlaceDto {
    pub id: String,
    /// As the system names it.
    pub name: String,
    /// What is put there goes over the internet: one copy a day.
    pub online: bool,
    /// On the disk this till's data is on, so it does not help when that dies.
    pub same_disk: bool,
    /// Made (RFC 3339).
    pub last_at: Option<String>,
    /// Read back, all of it, and found whole.
    pub checked_at: Option<String>,
    /// It was not there the last time: a stick that is out.
    pub away: bool,
    /// The copy there was read back and is not whole.
    pub damaged: bool,
    /// The last copy failed with this.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundDriveDto {
    /// Its folder.
    pub id: String,
    /// "Google Drive".
    pub name: String,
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
        cloud_only: at == At::Cloud,
        only_in: match at {
            At::Place(place) => Some(place.name()),
            At::Here | At::Cloud => None,
        },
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
    let at = |ms: i64| Timestamp::from_millis(ms).to_rfc3339();
    let kept = b.places();
    let drives = places::drives()
        .into_iter()
        .filter(|d| {
            !kept
                .iter()
                .any(|p| matches!(&p.to, To::Folder { path } if path.starts_with(&d.folder)))
        })
        .map(|d| FoundDriveDto {
            id: d.folder.display().to_string(),
            name: d.name,
        })
        .collect();
    let room = kept.len() < places::MOST;
    Ok(BackupStatusDto {
        backups: b.all().await.into_iter().map(dto).collect(),
        places: kept
            .into_iter()
            .map(|p| BackupPlaceDto {
                name: p.name(),
                online: p.online,
                same_disk: b.on_the_same_disk(&p),
                last_at: p.last.as_ref().map(|l| at(l.made_at)),
                checked_at: p.checked.as_ref().filter(|c| c.good).map(|c| at(c.at)),
                away: p.trouble == Some(Trouble::Away),
                damaged: p.trouble == Some(Trouble::Damaged),
                problem: match p.trouble {
                    Some(Trouble::Failed { says, .. }) => Some(says),
                    _ => None,
                },
                id: p.id,
            })
            .collect(),
        drives,
        room,
        places_forgotten: b.forgotten(),
        safe_at: b.safe_at().await.map(at),
        days_without: match b.notice() {
            Some(crate::BackupNotice::Old { days }) => Some(days),
            _ => None,
        },
        remind_after: b.remind_after(),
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

fn not_added(e: AddError) -> ApiError {
    match e {
        AddError::Already => ApiError::coded(ErrorCode::ValidationFailed, "Copies already go there."),
        AddError::TooMany => ApiError::coded(
            ErrorCode::ValidationFailed,
            "That is as many places as there can be.",
        ),
        AddError::Failed(why) => ApiError::coded(
            ErrorCode::StoreIo,
            format!("Backups cannot be written there: {why}"),
        ),
    }
}

/// Asks for a folder in the system dialog and copies every backup there from now on; cancelling
/// changes nothing.
pub async fn backup_add_folder(services: &AppServices) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    let b = backups(services)?;
    if let Some(phone) = b.phone() {
        let answer = phone.choose().await;
        if let Some(place) = answer.map_err(|e| ApiError::coded(ErrorCode::StoreIo, e))? {
            b.add(To::Phone { place }, false).await.map_err(not_added)?;
        }
    } else if let Ok(Some(path)) = services.file_dialog.folder().await {
        let online = places::goes_online(&path, &places::drives());
        std::fs::create_dir_all(&path).map_err(|e| not_added(AddError::Failed(e.to_string())))?;
        b.add(To::Folder { path }, online).await.map_err(not_added)?;
    }
    status(services).await
}

/// Copies a backup a day into the folder that a drive on the web keeps on this computer, in one of
/// its own.
pub async fn backup_add_drive(services: &AppServices, drive_id: String) -> Result<BackupStatusDto, ApiError> {
    card_guard::check("backup_add_drive", &json!({"driveId": &drive_id}))?;
    owner(services).await?;
    let drive = places::drives()
        .into_iter()
        .find(|d| d.folder.display().to_string() == drive_id)
        .ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "that drive is not on this computer"))?;
    let path = drive.folder.join("Sale OS");
    std::fs::create_dir_all(&path).map_err(|e| not_added(AddError::Failed(e.to_string())))?;
    backups(services)?
        .add(To::Folder { path }, true)
        .await
        .map_err(not_added)?;
    status(services).await
}

/// Stops copying backups to a place. The copies there stay.
pub async fn backup_remove_place(
    services: &AppServices,
    place_id: String,
) -> Result<BackupStatusDto, ApiError> {
    card_guard::check("backup_remove_place", &json!({"placeId": &place_id}))?;
    owner(services).await?;
    backups(services)?
        .remove(&place_id)
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))?;
    status(services).await
}

/// Copies the newest backup to a place now.
pub async fn backup_copy_now(services: &AppServices, place_id: String) -> Result<BackupStatusDto, ApiError> {
    card_guard::check("backup_copy_now", &json!({"placeId": &place_id}))?;
    owner(services).await?;
    let done = backups(services)?.copy_now(&place_id).await;
    done.map_err(|e| ApiError::coded(ErrorCode::StoreIo, e))?;
    status(services).await
}

/// Reads the last copy in a place back, all of it, and says whether it is whole.
pub async fn backup_check_place(services: &AppServices, place_id: String) -> Result<bool, ApiError> {
    card_guard::check("backup_check_place", &json!({"placeId": &place_id}))?;
    owner(services).await?;
    backups(services)?
        .check(&place_id, now_ms())
        .await
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e))
}

/// Reminds after so many days without a copy outside the till; 0 is never.
pub async fn backup_remind_after(services: &AppServices, days: u32) -> Result<BackupStatusDto, ApiError> {
    owner(services).await?;
    if days > 90 {
        return Err(ApiError::coded(ErrorCode::ValidationFailed, "at most 90 days"));
    }
    backups(services)?
        .set_remind_after(days)
        .await
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))?;
    status(services).await
}

/// Saves one backup where the owner wants, or on a phone hands it to another app: email, a chat,
/// a drive. A new one is made for it unless one is named. `None`: cancelled. Audited
/// `backup.copied` with the file's name.
pub async fn backup_save_copy(
    services: &AppServices,
    backup_id: Option<String>,
) -> Result<Option<String>, ApiError> {
    card_guard::check("backup_save_copy", &json!({"backupId": &backup_id}))?;
    let ctx = owner(services).await?;
    let b = backups(services)?;
    let io = |e: std::io::Error| ApiError::coded(ErrorCode::StoreIo, e.to_string());
    let (backup, file) = match backup_id {
        Some(id) => opened(b, &id).await?,
        None => {
            let made = b
                .make(BackupKind::Manual)
                .await
                .map_err(|e| ApiError::from_error(&e))?;
            let file = b.open(&(made.clone(), At::Here)).await?;
            (made, file)
        }
    };
    let day: String = Timestamp::from_millis(backup.meta.created_at)
        .to_rfc3339()
        .chars()
        .take(10)
        .collect();
    let Some(to) = services
        .save_where(&format!("sale-os-backup-{day}.db"), "Sale OS", "db")
        .await
    else {
        return Ok(None);
    };
    let (from, target) = (file.path.clone(), to.clone());
    tokio::task::spawn_blocking(move || std::fs::copy(from, target))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(io)?;
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    services
        .app()?
        .backup_audit
        .copied(&ctx, &backup.id, &name)
        .await
        .map_err(err)?;
    services.file_dialog.saved(&to);
    Ok(Some(name))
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
