//! A till brought back without a cloud. On a device where no shop is set up yet: from a backup on
//! a stick, in a folder or in a file, with the recovery key that opens it. Where the till's own
//! database is damaged: from its newest good backup, with what can still be read of the damaged
//! file done again.
//!
//! Nobody is signed in here. A damaged till still has its key, so there the PIN of an owner who is
//! in the backup is asked for.

use super::backup::{DriveAnswerDto, DriveCodeDto, drive_code, drive_error};
use super::restore::moved_here;
use crate::api::shop::ShopPart;
use crate::backups;
use crate::db_key::Encryption;
use crate::drives::{Company, GUEST, Step};
use crate::far_folder::{self, Fetched};
use crate::places::{self, Place, Reach, To};
use crate::services::Cloud;
use crate::{ApiError, AppServices, ErrorDetails, card_guard};
use pos_application::backups::BackupAudit;
use pos_application::context::{Actor, AppError, CommandContext};
use pos_application::queries::{SetupQueries, StaffQueries};
use pos_application::records::StaffRecord;
use pos_application::replay::{ReplayService, Replayer};
use pos_domain::staff::{FREE_ATTEMPTS, Pin, lockout_duration_ms};
use pos_domain::{ErrorCode, Role, SessionId, Timestamp};
use pos_local_db::backup::{self, BackupInfo, BackupKind, Later, TillIn};
use pos_local_db::crypto::{self, BadRecoveryKey, DbKey, FileKind, KeyTyped};
use pos_local_db::main_till::{self, Role as Part};
use pos_local_db::{DbOptions, LocalDb, SqliteStore, StoreError};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// How many backups are looked into for one that is whole.
const CANDIDATES: usize = 12;

/// What was found so far; memory only.
#[derive(Default)]
pub(crate) struct Recovering {
    /// With where each is, unless it is a file with a path.
    found: Vec<(BackupInfo, Option<Place>)>,
    /// The one that was looked into last, in a folder of our own: a mistyped key does not read a
    /// slow stick again.
    opened: Option<(String, PathBuf, Fetched)>,
    wrong_pins: u32,
    /// Epoch ms.
    locked_until: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundBackupDto {
    pub id: String,
    /// RFC 3339.
    pub created_at: String,
    pub size_kb: u32,
    /// Not known when only the file is left, without its description.
    pub sales: Option<u32>,
    /// The number of the key that opens it, as it stands on the owner's sheet.
    pub key: Option<String>,
}

/// The ways to bring a till back on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverWaysDto {
    /// No shop is set up here, so a till can come here.
    pub possible: bool,
    /// Backups of a till are on this device, though its database is gone.
    pub here: bool,
    pub cloud: bool,
    /// The owner can sign in to their drive.
    pub google: bool,
    pub microsoft: bool,
}

/// Whether the owner has agreed on their phone, and then the backups in their drive.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverDriveDto {
    pub answer: DriveAnswerDto,
    pub found: Vec<FoundBackupDto>,
}

/// The till in a backup.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TillInBackupDto {
    pub backup: FoundBackupDto,
    pub business: String,
    pub register: String,
    pub code: String,
    pub sales: u32,
    pub last_receipt: Option<String>,
    /// RFC 3339.
    pub last_sale_at: Option<String>,
    /// It was linked to the cloud, so the owner has to sign in there first.
    pub needs_cloud: bool,
    /// What it was in a shop with several tills. One that joined a main till needs a code from it to
    /// be of the shop again.
    pub part: ShopPart,
}

/// What a damaged till can come back to.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairDto {
    pub till: TillInBackupDto,
    /// Sales made since that backup, which come back from the damaged file.
    pub sales_since: u32,
    /// Everything since can be read. When not, some sales after the backup may be missing.
    pub whole: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairedDto {
    /// Sales made after the backup that were brought over.
    pub sales_back: u32,
    pub whole: bool,
}

fn refused(why: &str) -> ApiError {
    ApiError::coded(ErrorCode::ValidationFailed, why)
}

fn store(e: StoreError) -> ApiError {
    ApiError::from_error(&e)
}

fn io(e: impl std::fmt::Display) -> ApiError {
    ApiError::coded(ErrorCode::StoreIo, e.to_string())
}

fn app(e: impl Into<AppError>) -> ApiError {
    ApiError::from_error(&e.into())
}

fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn dto(b: &BackupInfo) -> FoundBackupDto {
    FoundBackupDto {
        id: b.id.clone(),
        created_at: Timestamp::from_millis(b.meta.created_at).to_rfc3339(),
        size_kb: u32::try_from(b.size_bytes / 1024).unwrap_or(u32::MAX),
        sales: b.meta.sales.map(small),
        key: b.meta.key.clone(),
    }
}

/// How far a recovery key was typed, for the screen that asks for one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyTypedDto {
    /// Groups that are right, of 8.
    pub right: u8,
    /// The first that is not.
    pub wrong: Option<u8>,
    pub whole: bool,
    /// From before the groups had a ninth character: a slip is not noticed.
    pub old: bool,
}

pub fn recovery_key_typed(text: &str) -> KeyTypedDto {
    let KeyTyped {
        right,
        wrong,
        whole,
        old,
    } = KeyTyped::of(text);
    KeyTypedDto {
        right,
        wrong,
        whole,
        old,
    }
}

/// The group that was typed wrong is in the details, for the screen to say which.
pub(super) fn wrong_group(n: u8) -> ApiError {
    let mut e = refused(&format!("group {n} of the recovery key was typed wrong"));
    e.details = Some(Box::new(ErrorDetails {
        field: Some("recoveryKey".into()),
        value: Some(n.to_string()),
        ..ErrorDetails::default()
    }));
    e
}

pub(super) fn typed_key(text: &str) -> Result<DbKey, ApiError> {
    DbKey::from_recovery_key(text).map_err(|e| match e {
        BadRecoveryKey::Group(n) => wrong_group(n),
        BadRecoveryKey::Incomplete => refused(&e.to_string()),
    })
}

/// Whether a till may be put on this device.
#[derive(Clone, Copy, PartialEq)]
enum Here {
    /// No shop is set up.
    New,
    /// A shop is, and its database is damaged.
    Damaged,
}

async fn here(services: &AppServices) -> Result<Here, ApiError> {
    if services.damaged() {
        return Ok(Here::Damaged);
    }
    let shop = services.app()?.queries.register_context().await.map_err(app)?;
    match shop {
        None => Ok(Here::New),
        Some(_) => Err(refused("A shop is already set up on this device.")),
    }
}

fn work(services: &AppServices) -> PathBuf {
    backups::work_in(&services.data_dir)
}

fn reach(services: &AppServices) -> Reach {
    Reach {
        phone: services.phone.get().cloned(),
        drives: services.drives.clone(),
        work: work(services),
    }
}

/// The key this device has, if any.
async fn own_key(services: &AppServices) -> Option<DbKey> {
    match &services.db {
        Ok(db) => db.key().cloned(),
        Err(_) => services.db_keys.get().await.ok().flatten(),
    }
}

/// What the first screen offers besides setting up a new shop.
pub async fn recover_ways(services: &AppServices) -> Result<RecoverWaysDto, ApiError> {
    if here(services).await.ok() != Some(Here::New) {
        return Ok(RecoverWaysDto::default());
    }
    Ok(RecoverWaysDto {
        possible: true,
        here: !of_a_till(services).await.is_empty(),
        cloud: super::restore::cloud_restore_offered(services).await?,
        google: services.drives.offered().contains(&Company::Google),
        microsoft: services.drives.offered().contains(&Company::Microsoft),
    })
}

/// The backups on this device that are of a till: a database that is gone was made anew, empty,
/// and has backups of its own by now.
async fn of_a_till(services: &AppServices) -> Vec<BackupInfo> {
    let key = own_key(services).await;
    let mut all = Vec::new();
    for b in backup::list(&DbOptions::in_dir(&services.data_dir).backups_dir) {
        if b.meta.sales != Some(0)
            || matches!(
                backup::till_in(&b.path, key.as_ref(), &work(services)).await,
                Ok(Some(_)) | Err(StoreError::Locked)
            )
        {
            all.push(b);
        }
    }
    all
}

/// The backups that are still on this device.
pub async fn recover_look_here(services: &AppServices) -> Result<Vec<FoundBackupDto>, ApiError> {
    here(services).await?;
    let found = of_a_till(services).await;
    let out = found.iter().map(dto).collect();
    services.recovering.lock().await.found = found.into_iter().map(|b| (b, None)).collect();
    Ok(out)
}

/// Asks for a folder in the system dialog, a stick mostly, and lists the backups in it; `None`
/// when it was cancelled.
pub async fn recover_choose_folder(services: &AppServices) -> Result<Option<Vec<FoundBackupDto>>, ApiError> {
    here(services).await?;
    let found: Vec<(BackupInfo, Option<Place>)> = if let Some(phone) = services.phone.get() {
        let Some(place) = phone.choose().await.map_err(io)? else {
            return Ok(None);
        };
        let place = Place::new(To::Phone { place }, false);
        let (there, reach) = (place.clone(), reach(services));
        let all = backups::blocking(move || there.list(&reach, &mut far_folder::Known::new()))
            .await
            .map_err(io)?;
        all.into_iter().map(|b| (b, Some(place.clone()))).collect()
    } else {
        let Ok(Some(folder)) = services.file_dialog.folder().await else {
            return Ok(None);
        };
        let looked = tokio::task::spawn_blocking(move || backup::look_in(&folder));
        let all = looked.await.map_err(io)?;
        all.into_iter().map(|b| (b, None)).collect()
    };
    let out = found.iter().map(|(b, _)| dto(b)).collect();
    services.recovering.lock().await.found = found;
    Ok(Some(out))
}

/// Asks Google or Microsoft for a code with which the owner opens their drive to this device, from
/// their phone.
pub async fn recover_drive_sign_in(
    services: &AppServices,
    company: Company,
) -> Result<DriveCodeDto, ApiError> {
    here(services).await?;
    let code = services.drives.sign_in(company, None).await;
    Ok(drive_code(company, code.map_err(drive_error)?))
}

/// Waits a few seconds, then says whether the owner has agreed by now, and lists the backups in their
/// drive once they have.
pub async fn recover_drive_signed_in(services: &AppServices) -> Result<RecoverDriveDto, ApiError> {
    here(services).await?;
    let done = match services.drives.signed_in().await.map_err(drive_error)? {
        Step::Done(done) => done,
        other => {
            return Ok(RecoverDriveDto {
                answer: match other {
                    Step::Declined => DriveAnswerDto::Declined,
                    Step::Expired => DriveAnswerDto::Expired,
                    _ => DriveAnswerDto::Waiting,
                },
                found: Vec::new(),
            });
        }
    };
    let to = To::Drive {
        company: done.company,
        owner: done.owner.clone(),
    };
    let mut place = Place::new(to, true);
    place.id = GUEST.into();
    services.drives.keep(GUEST, &done).await.map_err(io)?;
    let (there, reach) = (place.clone(), reach(services));
    let all = backups::blocking(move || there.list(&reach, &mut far_folder::Known::new()))
        .await
        .map_err(io)?;
    let found = all.iter().map(dto).collect();
    services.recovering.lock().await.found = all.into_iter().map(|b| (b, Some(place.clone()))).collect();
    Ok(RecoverDriveDto {
        answer: DriveAnswerDto::Done,
        found,
    })
}

/// Asks for one file, whatever it is called now; `None` when it was cancelled.
pub async fn recover_choose_file(services: &AppServices) -> Result<Option<FoundBackupDto>, ApiError> {
    here(services).await?;
    let Ok(Some(file)) = services.file_dialog.open(("Sale OS", &["db"])).await else {
        return Ok(None);
    };
    let found = backup::look_at(&file);
    let out = dto(&found);
    services.recovering.lock().await.found = vec![(found, None)];
    Ok(Some(out))
}

/// A backup that was looked into: the file in a folder of our own, and the key that opens it.
struct Known {
    info: BackupInfo,
    file: PathBuf,
    key: Option<DbKey>,
    till: TillIn,
}

/// Opens one of the backups found, checks all of it and reads whose it is. Without a key given,
/// this device's own is tried.
async fn look_into(
    services: &AppServices,
    r: &mut Recovering,
    id: &str,
    given: Option<&str>,
) -> Result<Known, ApiError> {
    let given = given.map(str::trim).filter(|k| !k.is_empty());
    let given = given.map(typed_key).transpose()?;
    let (info, place) = r
        .found
        .iter()
        .find(|(b, _)| b.id == id)
        .cloned()
        .ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "no such backup"))?;
    let work = work(services);
    let file = match &r.opened {
        Some((of, path, _)) if of == id => path.clone(),
        _ => {
            r.opened = None;
            let (one, reach) = (info.clone(), reach(services));
            let (path, own) = backups::blocking(move || match place {
                Some(place) => place.fetch(&one, &reach),
                None => places::own_copy(&one.path, &reach.work),
            })
            .await
            .map_err(io)?;
            r.opened = Some((id.to_owned(), path.clone(), own));
            path
        }
    };
    let key = if crypto::file_kind(&file) == FileKind::Encrypted {
        let key = match given {
            Some(k) => Some(k),
            None => own_key(services).await,
        };
        let opens = match &key {
            Some(k) => crypto::key_opens(&file, k).await,
            None => false,
        };
        if !opens {
            return Err(ApiError::coded(
                ErrorCode::StoreLocked,
                "That recovery key does not open this backup.",
            ));
        }
        key
    } else {
        None
    };
    let v = backup::verify(&file, key.as_ref(), &work).await.map_err(store)?;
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
    let till = backup::till_in(&file, key.as_ref(), &work)
        .await
        .map_err(store)?
        .ok_or_else(|| refused("No shop was set up in that backup."))?;
    Ok(Known {
        info,
        file,
        key,
        till,
    })
}

fn till_dto(services: &AppServices, k: &Known) -> TillInBackupDto {
    TillInBackupDto {
        backup: FoundBackupDto {
            sales: Some(small(k.till.sales)),
            ..dto(&k.info)
        },
        business: k.till.business.clone(),
        register: k.till.register.clone(),
        code: k.till.code.clone(),
        sales: small(k.till.sales),
        last_receipt: k.till.last_receipt.clone(),
        last_sale_at: k
            .till
            .last_sale_at
            .map(|ms| Timestamp::from_millis(ms).to_rfc3339()),
        needs_cloud: k.till.link_state == "linked" && k.till.part.is_none() && services.cloud.is_some(),
        part: k.till.part.map(ShopPart::from).unwrap_or_default(),
    }
}

/// Whose till a backup holds, once it was checked and opened with the recovery key. Nothing
/// changes yet.
pub async fn recover_check(
    services: &AppServices,
    backup_id: String,
    recovery_key: Option<String>,
) -> Result<TillInBackupDto, ApiError> {
    card_guard::check("recover_check", &json!({"backupId": &backup_id}))?;
    here(services).await?;
    let mut r = services.recovering.lock().await;
    let known = look_into(services, &mut r, &backup_id, recovery_key.as_deref()).await?;
    Ok(till_dto(services, &known))
}

/// Puts the till in a backup on this device, where no shop is set up, then restarts the app.
/// Nothing is changed until the backup was opened with its key and found whole. One that was
/// linked to the cloud takes its place there again: the owner is signed in to it. One that joined a
/// main till does with `shop_code`, a new code from there; without one it goes on alone.
pub async fn recover_here(
    services: &AppServices,
    backup_id: String,
    recovery_key: Option<String>,
    shop_code: Option<String>,
) -> Result<(), ApiError> {
    card_guard::check(
        "recover_here",
        &json!({"backupId": &backup_id, "shopCode": &shop_code}),
    )?;
    if here(services).await? != Here::New {
        return Err(refused("A shop is already set up on this device."));
    }
    let b = super::backup::backups(services)?;
    let mut r = services.recovering.lock().await;
    let known = look_into(services, &mut r, &backup_id, recovery_key.as_deref()).await?;
    if known.key.is_some() && services.encryption != Encryption::On {
        return Err(refused("This device cannot keep the key."));
    }
    let own = Fetched::new(b.work()).map_err(io)?;
    let ready = match services
        .cloud
        .as_ref()
        .filter(|_| known.till.link_state == "linked" && known.till.part.is_none())
    {
        Some(cloud) => back_in_the_cloud(cloud, &known, own.dir()).await?,
        None => made_ready(services, &known, own.dir(), shop_code.as_deref()).await?,
    };
    let _no_backup = b.hold().await;
    let db = b.db().clone();
    let (mut opts, old_key) = (db.options(), db.key().cloned());
    db.close().await;
    opts.key = known.key.clone().or(old_key.clone());
    backup::install(&opts, old_key.as_ref(), &ready)
        .await
        .map_err(store)?;
    if let Some(key) = &known.key
        && let Err(e) = services.db_keys.set(key).await
    {
        // The app then starts locked, and asks for the same recovery key.
        tracing::error!(error = %e, "the till's key was not kept");
    }
    let from = r.found.iter().find(|(b, _)| b.id == known.info.id);
    if let Some((_, Some(place))) = from
        && place.company().is_some()
    {
        b.goes_on_in(place, &known.info).await;
    }
    *r = Recovering::default();
    tracing::warn!("a till was brought back from its backup; restarting");
    (services.restart)();
    Ok(())
}

async fn back_in_the_cloud(cloud: &Cloud, known: &Known, dir: &Path) -> Result<PathBuf, ApiError> {
    let restoring = cloud.restoring.lock().await;
    let owner = restoring
        .owner
        .as_ref()
        .ok_or_else(|| ApiError::coded(ErrorCode::AuthRequired, "sign in to the cloud first"))?;
    let business: Uuid = known.till.business_id.parse().map_err(io)?;
    let key = known
        .key
        .as_ref()
        .ok_or_else(|| refused("That backup is not encrypted."))?;
    moved_here(cloud, owner, business, &known.file, key, dir).await
}

/// The till's database brought up to date in a folder of our own, as one file: what it says there
/// is written before it takes its place.
async fn made_ready(
    services: &AppServices,
    known: &Known,
    dir: &Path,
    shop_code: Option<&str>,
) -> Result<PathBuf, ApiError> {
    let mut opts = DbOptions::in_dir(dir);
    opts.reader_connections = 1;
    opts.key = match &known.key {
        Some(k) => Some(k.clone()),
        // A backup from before encryption is encrypted with this device's key.
        None => own_key(services).await,
    };
    std::fs::copy(&known.file, &opts.path).map_err(io)?;
    let db = LocalDb::open(&opts).await.map_err(store)?;
    let made = async {
        if let (Some(Part::Joined), Some(code)) = (known.till.part, shop_code) {
            // Nothing is written that its main till might have under the same number.
            super::shop::back_in_the_shop(services, &db, code).await?;
            return db.backup(BackupKind::Manual).await.map_err(store);
        }
        backup::on_a_new_device(&db, &Uuid::now_v7().to_string())
            .await
            .map_err(store)?;
        if known.till.part == Some(Part::Joined) || !crate::shop::POSSIBLE {
            main_till::leave(&db).await.map_err(store)?;
            main_till::drop_files(&db).await.map_err(store)?;
        }
        let audit = BackupAudit {
            store: Arc::new(SqliteStore::new(db.clone())),
        };
        let ctx = context(services, &db, None).await?;
        let about = json!({ "backupCreatedAt": known.info.meta.created_at, "newDevice": true });
        audit
            .brought_back(&ctx, &known.info.id, about)
            .await
            .map_err(app)?;
        db.backup(BackupKind::Manual).await.map_err(store)
    }
    .await;
    db.close().await;
    Ok(made?.path)
}

/// For writing into a till's database that is not the one in use.
pub(super) async fn context(
    services: &AppServices,
    db: &LocalDb,
    actor: Option<Actor>,
) -> Result<CommandContext, ApiError> {
    let register = SqliteStore::new(db.clone())
        .register_context()
        .await
        .map_err(app)?
        .ok_or_else(|| refused("No shop was set up in that backup."))?;
    Ok(CommandContext {
        register,
        actor,
        clock: services.clock.clone(),
        ids: services.ids.clone(),
        approval: None,
    })
}

/// What the damaged till can come back to: its newest backup that is whole, here or in one of its
/// places, and what was sold since. `None` when there is no such backup; one can still be chosen.
pub async fn repair_offer(services: &AppServices) -> Result<Option<RepairDto>, ApiError> {
    if here(services).await? != Here::Damaged {
        return Err(refused("This till's data is not damaged."));
    }
    let mut r = services.recovering.lock().await;
    let mut found: Vec<(BackupInfo, Option<Place>)> = Vec::new();
    for b in backup::list(&DbOptions::in_dir(&services.data_dir).backups_dir) {
        found.push((b, None));
    }
    for (b, place) in backups::elsewhere(&services.data_dir, &reach(services)).await {
        if !found.iter().any(|(have, _)| have.id == b.id) {
            found.push((b, Some(place)));
        }
    }
    // What a restore put aside was put aside for a reason.
    found.retain(|(b, _)| b.meta.kind != BackupKind::PreRestore);
    found.sort_by_key(|(b, _)| std::cmp::Reverse(b.meta.created_at));
    r.found = found;
    let ids: Vec<String> = r
        .found
        .iter()
        .take(CANDIDATES)
        .map(|(b, _)| b.id.clone())
        .collect();
    for id in ids {
        match look_into(services, &mut r, &id, None).await {
            Ok(known) => return repair_dto(services, &known).await.map(Some),
            Err(e) => tracing::warn!(backup = %id, code = e.code.as_str(), "passed over"),
        }
    }
    Ok(None)
}

/// The same for a backup that was chosen.
pub async fn repair_check(
    services: &AppServices,
    backup_id: String,
    recovery_key: Option<String>,
) -> Result<RepairDto, ApiError> {
    card_guard::check("repair_check", &json!({"backupId": &backup_id}))?;
    if here(services).await? != Here::Damaged {
        return Err(refused("This till's data is not damaged."));
    }
    let mut r = services.recovering.lock().await;
    let known = look_into(services, &mut r, &backup_id, recovery_key.as_deref()).await?;
    repair_dto(services, &known).await
}

fn is_sale(e: &pos_sync::pull::ReplayedEvent) -> bool {
    e.event_type == "sale.completed"
}

/// What the damaged file still tells of the time after a backup of the same till.
async fn since(services: &AppServices, known: &Known, damaged: &Path) -> Later {
    let after = known.till.outbox_sequence;
    match backup::later_than(damaged, known.key.as_ref(), after, &work(services)).await {
        Ok(later) => later,
        Err(e) => {
            tracing::warn!(error = %e, "nothing could be read of the damaged database");
            Later::default()
        }
    }
}

async fn repair_dto(services: &AppServices, known: &Known) -> Result<RepairDto, ApiError> {
    let later = since(services, known, &DbOptions::in_dir(&services.data_dir).path).await;
    let sales = later.events.iter().filter(|e| is_sale(e)).count();
    Ok(RepairDto {
        till: till_dto(services, known),
        sales_since: u32::try_from(sales).unwrap_or(u32::MAX),
        whole: later.whole,
    })
}

/// Puts a backup in place of the damaged database, does again what can be read of it since, then
/// restarts the app. An owner who is in the backup gives their PIN. The damaged files are kept as
/// a "before a restore" backup.
pub async fn repair(
    services: &AppServices,
    backup_id: String,
    recovery_key: Option<String>,
    pin: String,
) -> Result<RepairedDto, ApiError> {
    card_guard::check("repair", &json!({"backupId": &backup_id}))?;
    if here(services).await? != Here::Damaged {
        return Err(refused("This till's data is not damaged."));
    }
    let mut r = services.recovering.lock().await;
    let known = look_into(services, &mut r, &backup_id, recovery_key.as_deref()).await?;
    let owner = owner_with(services, &mut r, &known, pin).await?;

    let _no_backup = match &services.backups {
        Some(b) => Some(b.hold().await),
        None => None,
    };
    if let Ok(db) = &services.db {
        db.clone().close().await;
    }
    let mut opts = DbOptions::in_dir(&services.data_dir);
    opts.key = match &known.key {
        Some(k) => Some(k.clone()),
        None => own_key(services).await,
    };
    let report = backup::restore(&opts, &known.file).await.map_err(store)?;
    let db = LocalDb::open(&opts).await.map_err(store)?;
    let done = async {
        let mut out = RepairedDto {
            sales_back: 0,
            whole: false,
        };
        let kept = report.kept.as_ref();
        if let Some(kept) = kept {
            out = carried(services, &known, &db, &kept.path).await;
        }
        let actor = Actor {
            user_id: owner.user_id,
            role: owner.role,
            session_id: SessionId::generate(services.ids.as_ref()),
        };
        let ctx = context(services, &db, Some(actor)).await?;
        let audit = BackupAudit {
            store: Arc::new(SqliteStore::new(db.clone())),
        };
        let about = json!({
            "backupCreatedAt": known.info.meta.created_at,
            "kept": kept.map(|k| &k.id),
            "damaged": true,
            "salesBack": out.sales_back,
            "whole": out.whole,
        });
        if let Err(e) = audit.brought_back(&ctx, &known.info.id, about).await {
            tracing::warn!(error = %e, "repaired, but the audit row could not be written");
        }
        if known.till.link_state == "linked" {
            // The cloud has the rest, and brings products and prices up to date.
            backup::begin_replay(&db).await.map_err(store)?;
        }
        Ok(out)
    }
    .await;
    db.close().await;
    if let (Some(key), None) = (&known.key, own_key(services).await)
        && let Err(e) = services.db_keys.set(key).await
    {
        tracing::error!(error = %e, "the till's key was not kept");
    }
    *r = Recovering::default();
    tracing::warn!("the damaged database was replaced by a backup; restarting");
    (services.restart)();
    done
}

/// Does again, in the restored database, what the damaged one says happened since.
async fn carried(services: &AppServices, known: &Known, db: &LocalDb, damaged: &Path) -> RepairedDto {
    let later = since(services, known, damaged).await;
    let linked = known.till.link_state == "linked";
    let s = Arc::new(SqliteStore::new(db.clone()));
    let replay = ReplayService {
        store: s.clone(),
        setup: s.clone(),
        receipts: s.clone(),
        returns: s,
        ids: services.ids.clone(),
    };
    let mut out = RepairedDto {
        sales_back: 0,
        whole: later.whole,
    };
    for e in &later.events {
        let by = later
            .by
            .get(&e.aggregate_id)
            .or_else(|| later.by.get(&e.event_id.to_string()));
        let mut done = replay.carry_over(e, by.copied()).await;
        if linked && done.is_err() {
            // Changed in the cloud meanwhile: its state comes from there.
            done = replay.replay(e).await;
        }
        if let Err(err) = done {
            tracing::error!(error = %err, event = e.local_sequence, "not carried over; stopped here");
            out.whole = false;
            break;
        }
        out.sales_back += u32::from(is_sale(e));
    }
    // From the hour before: the till's clock may have been put right meanwhile.
    let from = known.info.meta.created_at - 3_600_000;
    match backup::carry_local(db, damaged, from, &work(services)).await {
        Ok(lost) if lost.is_empty() => {}
        Ok(lost) => tracing::warn!(?lost, "not carried over"),
        Err(e) => tracing::warn!(error = %e, "the open orders were not carried over"),
    }
    out
}

/// The owner in the backup whose PIN this is. Wrong ones are held up as at sign-in.
async fn owner_with(
    services: &AppServices,
    r: &mut Recovering,
    known: &Known,
    pin: String,
) -> Result<StaffRecord, ApiError> {
    let now = services.clock.now().as_millis();
    if r.locked_until > now {
        return Err(ApiError::from_app(&AppError::LockedOut {
            retry_at_ms: r.locked_until,
        }));
    }
    let pin = Pin::parse(&pin).map_err(app)?;
    let own = Fetched::new(&work(services)).map_err(io)?;
    let mut opts = DbOptions::in_dir(own.dir());
    opts.reader_connections = 1;
    opts.key = known.key.clone();
    std::fs::copy(&known.file, &opts.path).map_err(io)?;
    let db = LocalDb::open(&opts).await.map_err(store)?;
    let staff = SqliteStore::new(db.clone()).active_staff().await;
    db.close().await;
    let owners: Vec<StaffRecord> = staff
        .map_err(app)?
        .into_iter()
        .filter(|s| s.role == Role::Owner)
        .collect();
    let hasher = services.hasher.clone();
    let found = tokio::task::spawn_blocking(move || {
        owners
            .into_iter()
            .find(|o| hasher.verify(&pin, &o.pin_hash).unwrap_or(false))
    })
    .await
    .map_err(io)?;
    if let Some(owner) = found {
        r.wrong_pins = 0;
        return Ok(owner);
    }
    r.wrong_pins += 1;
    Err(ApiError::from_app(&match lockout_duration_ms(r.wrong_pins) {
        Some(ms) => {
            r.locked_until = now + ms;
            AppError::LockedOut {
                retry_at_ms: r.locked_until,
            }
        }
        None => AppError::PinInvalid {
            remaining_attempts: FREE_ATTEMPTS.saturating_sub(r.wrong_pins),
        },
    }))
}
