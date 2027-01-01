//! Several tills in one shop without a cloud (ADR-041): making this computer the shop's main till,
//! letting other tills in with a code, joining one, and leaving.

use crate::api::app::err;
use crate::far_folder::Fetched;
use crate::shop::{self, Agree, Main, NoAccount, OwnAccount, POSSIBLE, folder};
use crate::{ApiError, AppServices, card_guard};
use pos_application::context::{Actor, AppError, CommandContext};
use pos_application::link::{LinkFacts, LinkPath, LinkProgress, LinkService, LinkStore, SessionSeed};
use pos_application::mode::live_as_its_shop;
use pos_application::queries::SetupQueries;
use pos_application::records::RegisterMode;
use pos_application::setup::{CreateWorkspace, NewTaxRate, SetupService};
use pos_application::sync::{SyncStore, SyncTransport, TransportError};
use pos_domain::staff::Pin;
use pos_domain::{ErrorCode, Permission, RatePpm, Role, Secret, SessionId, Timestamp};
use pos_local_db::backup::{self, BackupKind};
use pos_local_db::main_till::{self, MainTill as Known, Role as Part};
use pos_local_db::{DbOptions, LocalDb, SqliteStore};
pub use pos_sync::shop::CODE_MINUTES;
use pos_sync::shop::{Invitation, Joined, JoiningTill, hex};
use pos_sync_http::shop::{JoinError, MainTill, own_addresses};
use pos_sync_http::{CloudClient, DeviceSession};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

/// What this till is in its shop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShopPart {
    /// On its own.
    #[default]
    Alone,
    Main,
    Joined,
}

impl From<Part> for ShopPart {
    fn from(p: Part) -> Self {
        match p {
            Part::Main => Self::Main,
            Part::Joined => Self::Joined,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopStatusDto {
    pub part: ShopPart,
    /// This device can be the main till: it is a computer.
    pub may_be_main: bool,
    /// Its shop is in a cloud, which connects the tills already.
    pub in_a_cloud: bool,
    /// The shop's name, as the main till says it.
    pub shop: String,
    /// The main till's list, itself first.
    pub tills: Vec<ShopTillDto>,
    pub invitation: Option<InvitationDto>,
    /// The main till is not at work, for this.
    pub problem: Option<String>,
    /// The main till sent this one away; it goes on alone, and can join again.
    pub sent_away: bool,
    /// Where the main till is on the network.
    pub addresses: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopTillDto {
    pub device_id: String,
    pub name: String,
    pub code: String,
    /// "windows", "android".
    pub os: String,
    /// RFC 3339; within five minutes. None before its first question.
    pub last_seen_at: Option<String>,
    /// This one.
    pub itself: bool,
}

/// A code to join with.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvitationDto {
    /// "K7MP-4QXR-9TWH", to type.
    pub code: String,
    /// To scan: the code and where the main till is.
    pub scan: String,
    /// RFC 3339.
    pub until: String,
}

/// What became of joining.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinedShopDto {
    pub shop: String,
    /// The till's code there: its receipts have it.
    pub register_code: String,
    /// It was of this shop before, and kept what it has.
    pub again: bool,
}

fn refused(why: &str) -> ApiError {
    ApiError::coded(ErrorCode::ValidationFailed, why)
}

fn io(e: impl std::fmt::Display) -> ApiError {
    ApiError::coded(ErrorCode::StoreIo, e.to_string())
}

fn app(e: impl Into<AppError>) -> ApiError {
    ApiError::from_error(&e.into())
}

fn join_error(e: &JoinError) -> ApiError {
    ApiError::coded(
        match e {
            JoinError::NotFound => ErrorCode::SyncOffline,
            JoinError::Code => ErrorCode::AuthCredentialsInvalid,
            JoinError::Copy => ErrorCode::SyncRegisterInUse,
            JoinError::Failed(_) => ErrorCode::Internal,
        },
        e.to_string(),
    )
}

async fn owner(services: &AppServices) -> Result<CommandContext, ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(Permission::DeviceLink).map_err(err)?;
    Ok(ctx)
}

fn main(services: &AppServices) -> Result<&Arc<Main>, ApiError> {
    services
        .shop
        .main
        .as_ref()
        .ok_or_else(|| refused("This is not the main till."))
}

fn invitation(services: &AppServices, main: &Main) -> Option<InvitationDto> {
    let (code, until) = main.invited()?;
    let addresses = if services.shop.alone {
        vec!["127.0.0.1".to_owned()]
    } else {
        own_addresses().iter().map(ToString::to_string).collect()
    };
    let there = Invitation {
        code,
        addresses,
        port: main.here().port,
    };
    Some(InvitationDto {
        code: there.code.text(),
        scan: there.text(),
        until: Timestamp::from_millis(until).to_rfc3339(),
    })
}

/// What this till is in its shop, and the tills there are. The owner's.
pub async fn shop_status(services: &AppServices) -> Result<ShopStatusDto, ApiError> {
    owner(services).await?;
    let store = &services.app()?.queries;
    let facts = store.link_facts().await.map_err(app)?;
    let known = services.shop.known.as_ref();
    let mut out = ShopStatusDto {
        part: known.map(|k| k.role.into()).unwrap_or_default(),
        may_be_main: POSSIBLE,
        in_a_cloud: known.is_none() && facts.link_state == "linked",
        shop: facts.business.name.clone(),
        problem: services.shop.problem.clone(),
        sent_away: known.is_some() && facts.link_state == "revoked",
        ..ShopStatusDto::default()
    };
    if let Some(main) = &services.shop.main {
        out.addresses = own_addresses().iter().map(ToString::to_string).collect();
        out.invitation = invitation(services, main);
        let mut tills: Vec<ShopTillDto> = main
            .tills()
            .map_err(io)?
            .into_iter()
            .map(|t| ShopTillDto {
                itself: t.register_id == facts.register_id,
                device_id: t.device_id.to_string(),
                name: t.name,
                code: t.code,
                os: t.os,
                last_seen_at: t.last_seen_at.map(|ms| Timestamp::from_millis(ms).to_rfc3339()),
            })
            .collect();
        tills.sort_by_key(|t| (!t.itself, t.code.clone()));
        out.tills = tills;
    }
    Ok(out)
}

/// This computer becomes the shop's main till, with everything it has; then the app starts again.
pub async fn shop_make_main(services: &AppServices) -> Result<(), ApiError> {
    let ctx = owner(services).await?;
    if !POSSIBLE {
        return Err(refused("A phone or tablet cannot be the main till."));
    }
    let store = services.app()?.queries.clone();
    let facts = store.link_facts().await.map_err(app)?;
    if services.shop.known.is_some() || facts.link_state == "linked" {
        return Err(refused("This till is of a shop with several tills already."));
    }
    let db = store.db().clone();
    if !main_till::made_here(&db)
        .await
        .map_err(|e| ApiError::from_error(&e))?
    {
        return Err(refused(
            "This till got its goods from another main till. Bring that one back from its backup.",
        ));
    }
    let key = db.key().map(|k| k.for_sqlcipher());
    let start = async || {
        Main::start(
            &folder(&services.data_dir),
            key.clone(),
            false,
            services.shop.alone,
            None,
        )
        .await
        .map_err(|e| ApiError::coded(ErrorCode::StoreIo, format!("The main till could not start: {e}")))
    };
    let mut main = start().await?;
    if shop::agree(&main, &store, &facts).await.map_err(io)? != Agree::Yes {
        // It was the main till before, and was put back to a backup of an earlier day since.
        main.stop().await;
        shop::set_aside(&folder(&services.data_dir)).map_err(io)?;
        main = start().await?;
    }
    let main = Arc::new(main);
    let here = main.here();
    let local = Arc::new(store.clone());
    let link = LinkService {
        account: Arc::new(OwnAccount(main.clone())),
        credentials: services.shop.credentials.clone(),
        store: local.clone(),
        local,
        transport: Arc::new(crate::sync_loop::NotLinked),
        seed: Arc::new(DeviceSession::new(
            CloudClient::of_main_till(&here, env!("CARGO_PKG_VERSION")).map_err(io)?,
            services.shop.credentials.clone(),
        )),
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    // First: should the power go now, it takes its place in the shop at the next start.
    let known = Known {
        role: Part::Main,
        certificate: hex(&here.certificate),
        address: here.address,
        port: here.port,
        epoch: main.epoch(),
    };
    let sql = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    main_till::set(&db, &known).await.map_err(sql)?;
    if let Err(e) = link.create(&ctx, &shop::nobody(), true).await {
        main_till::leave(&db).await.map_err(sql)?;
        return Err(err(e));
    }
    // Its door is free again before the app opens it anew.
    drop(link);
    drop(main);
    tracing::info!("this is the shop's main till from now on; restarting");
    (services.restart)();
    Ok(())
}

/// A code with which one till can join in the next ten minutes; the one before is no longer good.
pub async fn shop_invite(services: &AppServices) -> Result<InvitationDto, ApiError> {
    owner(services).await?;
    let main = main(services)?;
    let store = &services.app()?.queries;
    main.invite(is_live(store).await?).map_err(io)?;
    invitation(services, main).ok_or_else(|| ApiError::internal("the code is gone"))
}

/// No till can join with the code any more.
pub async fn shop_take_back(services: &AppServices) -> Result<(), ApiError> {
    owner(services).await?;
    main(services)?.take_back();
    Ok(())
}

/// A till is no longer of the shop. It keeps what it has and goes on alone.
pub async fn shop_send_away(services: &AppServices, device_id: String) -> Result<ShopStatusDto, ApiError> {
    card_guard::check("shop_send_away", &json!({"deviceId": &device_id}))?;
    let ctx = owner(services).await?;
    let main = main(services)?;
    let id: Uuid = device_id
        .parse()
        .map_err(|_| ApiError::coded(ErrorCode::NotFound, "no such till"))?;
    let tills = main.tills().map_err(io)?;
    let gone = tills
        .iter()
        .find(|t| t.device_id == id)
        .ok_or_else(|| ApiError::coded(ErrorCode::NotFound, "no such till"))?;
    if gone.register_id == *ctx.register.register_id.as_uuid() {
        return Err(refused("The main till cannot send itself away."));
    }
    main.send_away(id).map_err(io)?;
    tracing::warn!(register = %gone.code, "a till was sent away from the shop");
    shop_status(services).await
}

/// This till goes on alone, then the app starts again. A main till closes its door: the others go on
/// selling, each for itself. What it had together with them stays, for when it is the main till again.
pub async fn shop_leave(services: &AppServices) -> Result<(), ApiError> {
    owner(services).await?;
    if services.shop.known.is_none() {
        return Err(refused("This till is on its own."));
    }
    let db = services.app()?.queries.db().clone();
    if let (None, Some(cloud)) = (&services.shop.main, &services.cloud)
        && let Ok(Some(pass)) = services.shop.credentials.get_refresh_token().await
        && let Err(e) = cloud.client.leave_the_shop(&pass).await
    {
        // It stays on the main till's list until someone removes it there.
        tracing::info!(error = %e, "the main till did not hear that this one left");
    }
    main_till::leave(&db)
        .await
        .map_err(|e| ApiError::from_error(&e))?;
    if let Err(e) = services.shop.credentials.clear().await {
        tracing::warn!(error = %e, "what the main till gave this one stays in the keychain");
    }
    (services.restart)();
    Ok(())
}

/// Joins the main till that a code is of, scanned or typed, then restarts the app. On a device where
/// no shop is set up anyone may, else the owner. A till of another shop, or none, gets the main till's
/// goods, prices and staff in place of its own; one that was of this shop before keeps what it has.
pub async fn shop_join(services: &AppServices, code: String) -> Result<JoinedShopDto, ApiError> {
    card_guard::check("shop_join", &json!({"code": &code}))?;
    let store = services.app()?.queries.clone();
    let new = store.register_context().await.map_err(app)?.is_none();
    if !new {
        owner(services).await?;
    }
    let invited = invited(&code)?;
    let facts = if new {
        None
    } else {
        Some(store.link_facts().await.map_err(app)?)
    };
    if services.shop.main.is_some() {
        return Err(refused("This is the main till itself."));
    }
    if facts
        .as_ref()
        .is_some_and(|f| f.link_state == "linked" && services.shop.known.is_none())
    {
        return Err(refused("This till is linked to a cloud."));
    }
    let me = facts.as_ref().map_or_else(nobody_yet, who);
    let there = there(services, &invited, me).await?;
    if there.joined.again {
        take_up_again(services, &store, &there).await?;
    } else {
        if facts.as_ref().is_some_and(|f| !f.may_join()) {
            there.give_back().await;
            return Err(ApiError::coded(
                ErrorCode::SyncJoinNotAllowed,
                "This till has sales or products of its own.",
            ));
        }
        start_with_what_is_there(services, new, &there).await?;
    }
    services.set_session(None).await;
    let joined = there.joined;
    tracing::info!(register = %joined.register_code, "this till joined its shop's main till; restarting");
    (services.restart)();
    Ok(JoinedShopDto {
        shop: joined.business_name,
        register_code: joined.register_code,
        again: joined.again,
    })
}

pub(super) fn invited(code: &str) -> Result<Invitation, ApiError> {
    Invitation::parse(code).ok_or_else(|| {
        ApiError::coded(
            ErrorCode::AuthCredentialsInvalid,
            "That is no code of a main till.",
        )
    })
}

async fn is_live(store: &SqliteStore) -> Result<bool, ApiError> {
    let till = store.device_identity().await.map_err(app)?;
    Ok(till.is_some_and(|t| t.mode == RegisterMode::Live))
}

/// What a till says of itself to its main till.
pub(super) fn who(f: &LinkFacts) -> JoiningTill {
    JoiningTill {
        business_id: f.business.business_id,
        register_id: f.register_id,
        register_name: f.register_name.clone(),
        register_code: f.register_code.clone(),
        installation_id: f.installation_id,
        app_version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
    }
}

/// A device where no shop is set up; the main till gives it a name.
fn nobody_yet() -> JoiningTill {
    JoiningTill {
        business_id: Uuid::now_v7(),
        register_id: Uuid::now_v7(),
        register_name: String::new(),
        register_code: String::new(),
        installation_id: Uuid::now_v7(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
    }
}

/// A main till that let this one in; nothing is written here yet.
pub(super) struct There {
    main: MainTill,
    client: CloudClient,
    session: Arc<DeviceSession>,
    pub joined: Joined,
}

pub(super) async fn there(
    services: &AppServices,
    invited: &Invitation,
    me: JoiningTill,
) -> Result<There, ApiError> {
    let (main, joined) = pos_sync_http::shop::join(invited, me)
        .await
        .map_err(|e| join_error(&e))?;
    let client = CloudClient::of_main_till(&main, env!("CARGO_PKG_VERSION")).map_err(io)?;
    let session = Arc::new(DeviceSession::new(
        client.clone(),
        services.shop.credentials.clone(),
    ));
    session.seed(Secret::new(joined.access_token.clone()), joined.expires_in);
    Ok(There {
        main,
        client,
        session,
        joined,
    })
}

impl There {
    pub fn known(&self) -> Known {
        Known {
            role: Part::Joined,
            certificate: hex(&self.main.certificate),
            address: self.main.address.clone(),
            port: self.main.port,
            epoch: self.joined.epoch.clone(),
        }
    }

    pub async fn keep_the_pass(&self, services: &AppServices) -> Result<(), ApiError> {
        services
            .shop
            .credentials
            .set_refresh_token(Secret::new(self.joined.refresh_token.clone()))
            .await
            .map_err(|e| ApiError::coded(ErrorCode::StoreIo, e.to_string()))
    }

    /// The place this till was just given, which it does not take.
    pub async fn give_back(&self) {
        let pass = Secret::new(self.joined.refresh_token.clone());
        if let Err(e) = self.client.leave_the_shop(&pass).await {
            tracing::warn!(error = %e, "a place at the main till stays taken");
        }
    }

    /// The last of this till's events that the main till has. `Err` when what it has is not what this
    /// till did: it went on by itself after it was brought back from a backup.
    pub async fn has(&self, store: &SqliteStore) -> Result<u64, ApiError> {
        let away = |e: TransportError| ApiError::coded(ErrorCode::SyncOffline, e.to_string());
        let has = self.session.ack().await.map_err(away)?;
        let both = has.min(store.push_state().await.map_err(app)?.max_sequence);
        if both > 0 {
            let theirs = self.session.replay(both - 1, 1).await.map_err(away)?;
            let ours = store.outbox_batch(both - 1, 1, usize::MAX).await.map_err(app)?;
            let same = theirs.events.first().map(|e| e.event_id) == ours.first().map(|e| e.event_id);
            if !same {
                return Err(ApiError::coded(
                    ErrorCode::SyncRegisterInUse,
                    "This till went on by itself after it was brought back, so its numbers are taken twice.",
                ));
            }
        }
        Ok(has)
    }
}

/// This till was of the shop before, and keeps what it has. What only one of the two has goes to the
/// other.
async fn take_up_again(services: &AppServices, store: &SqliteStore, there: &There) -> Result<(), ApiError> {
    let has = match there.has(store).await {
        Ok(has) => has,
        Err(e) => {
            there.give_back().await;
            return Err(e);
        }
    };
    there.keep_the_pass(services).await?;
    let device = there.joined.device_id.to_string();
    main_till::joined_again(store.db(), &there.known(), &device, has)
        .await
        .map_err(|e| ApiError::from_error(&e))
}

/// This till starts with the shop's goods, prices and staff, in place of what is here. That is made
/// ready beside the till's database and takes its place at once: a power cut leaves the one or the
/// other.
async fn start_with_what_is_there(services: &AppServices, new: bool, there: &There) -> Result<(), ApiError> {
    let sql = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    let b = super::backup::backups(services)?;
    let own = Fetched::new(b.work()).map_err(io)?;
    let mut aside = DbOptions::in_dir(own.dir());
    aside.reader_connections = 1;
    aside.key = b.db().key().cloned();
    if !new {
        b.db().copy_to(&aside.path).await.map_err(sql)?;
    }
    let db = LocalDb::open(&aside).await.map_err(sql)?;
    let ready = async {
        let ctx = if new {
            for_now(services, &db).await?
        } else {
            services.context().await?
        };
        take_the_shops_goods(services, &db, &ctx, there).await?;
        main_till::set(&db, &there.known()).await.map_err(sql)?;
        let store = SqliteStore::new(db.clone());
        if there.joined.live && !is_live(&store).await? {
            let ctx = super::recover::context(services, &db, None).await?;
            live_as_its_shop(&store, &ctx).await.map_err(err)?;
        }
        db.backup(BackupKind::Manual).await.map_err(sql)
    }
    .await;
    db.close().await;
    let ready = ready?.path;

    there.keep_the_pass(services).await?;
    let _no_backup = b.hold().await;
    let db = b.db().clone();
    let opts = db.options();
    db.close().await;
    let placed = if new {
        backup::install(&opts, opts.key.as_ref(), &ready).await
    } else {
        backup::restore(&opts, &ready).await
    };
    if placed.is_err() {
        // The database is closed; the app opens it again as it was.
        (services.restart)();
    }
    placed.map(drop).map_err(sql)
}

async fn take_the_shops_goods(
    services: &AppServices,
    db: &LocalDb,
    ctx: &CommandContext,
    there: &There,
) -> Result<(), ApiError> {
    let joined = &there.joined;
    let store = Arc::new(SqliteStore::new(db.clone()));
    let progress = LinkProgress {
        path: LinkPath::Join,
        business_id: joined.business_id,
        register_id: joined.register_id,
        register_name: joined.register_name.clone(),
        device_id: Some(joined.device_id),
        register_code: Some(joined.register_code.clone()),
        location_id: Some(joined.location_id),
        staged_cursor: None,
    };
    store.save_progress(&progress).await.map_err(app)?;
    let link = LinkService {
        account: Arc::new(NoAccount),
        credentials: services.shop.credentials.clone(),
        store: store.clone(),
        local: store,
        transport: there.session.clone(),
        seed: there.session.clone(),
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    link.join(ctx, &shop::nobody(), joined.business_id)
        .await
        .map(drop)
        .map_err(err)
}

/// A till's database out of its backup, on the device that takes its place in the shop: the main till
/// lets it in again, and what it did after the backup comes back from there.
pub(super) async fn back_in_the_shop(
    services: &AppServices,
    db: &LocalDb,
    code: &str,
) -> Result<(), ApiError> {
    let sql = |e: pos_local_db::StoreError| ApiError::from_error(&e);
    let invited = invited(code)?;
    let store = SqliteStore::new(db.clone());
    let facts = store.link_facts().await.map_err(app)?;
    let installation = Uuid::now_v7();
    let me = JoiningTill {
        installation_id: installation,
        ..who(&facts)
    };
    let there = there(services, &invited, me).await?;
    let checked = if there.joined.again {
        there.has(&store).await.map(drop)
    } else {
        Err(refused("That code is of another shop's main till."))
    };
    if let Err(e) = checked {
        there.give_back().await;
        return Err(e);
    }
    there.keep_the_pass(services).await?;
    let device = there.joined.device_id;
    backup::move_to_device(db, &installation.to_string(), &device.to_string())
        .await
        .map_err(sql)?;
    main_till::set(db, &there.known()).await.map_err(sql)
}

/// A shop for as long as it takes to join another one: only a till that is set up can.
async fn for_now(services: &AppServices, db: &LocalDb) -> Result<CommandContext, ApiError> {
    let store = Arc::new(SqliteStore::new(db.clone()));
    let made = SetupService {
        store: store.clone(),
        setup: store.clone(),
        hasher: services.app()?.setup.hasher.clone(),
        clock: services.clock.clone(),
        ids: services.ids.clone(),
    }
    .create_workspace(CreateWorkspace {
        business_name: "-".into(),
        shop_kind: None,
        colour: None,
        legal_name: None,
        address: json!({ "lines": [] }),
        phone: None,
        email: None,
        country_code: "LK".into(),
        timezone: "Asia/Colombo".into(),
        currency_code: "LKR".into(),
        prices_include_tax: true,
        location_name: "-".into(),
        register_name: "-".into(),
        owner_name: "-".into(),
        // Nobody signs in with it: it is gone before anyone could.
        owner_pin: Pin::parse(&format!("{:08}", Uuid::now_v7().as_u128() % 100_000_000))
            .map_err(|e| err(e.into()))?,
        tax_rates: vec![NewTaxRate {
            name: "-".into(),
            rate: RatePpm::ZERO,
        }],
    })
    .await
    .map_err(err)?;
    let actor = Actor {
        user_id: made.owner_user_id,
        role: Role::Owner,
        session_id: SessionId::generate(services.ids.as_ref()),
    };
    super::recover::context(services, db, Some(actor)).await
}
