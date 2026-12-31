//! Several tills in one shop without a cloud (ADR-041). One computer is the shop's main till; the others
//! join it with a code. To the till's syncing the main till is the cloud: it speaks the same API, only on
//! the shop's own network. What this till is stands in its database ([`pos_local_db::main_till`]).

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[path = "server.rs"]
mod server;
#[cfg(any(target_os = "android", target_os = "ios"))]
#[path = "no_server.rs"]
mod server;

pub(crate) use server::{Itself, Main, POSSIBLE};

use crate::db_key::{DbKeyStore, Slot};
use crate::services::CloudAt;
use pos_application::link::{CloudAccount, CloudBusiness, CredentialStore, DeviceRegistration, LinkError};
use pos_application::link::{LinkFacts, LinkStore, NewCloudBusiness, OwnerSession, Registered};
use pos_application::sync::SyncStore;
use pos_domain::Secret;
use pos_local_db::crypto::{self, FileKind};
use pos_local_db::main_till::{self, MainTill as Known, Role};
use pos_local_db::{LocalDb, SqliteStore, backup};
use pos_sync::shop::{hex, unhex};
use pos_sync_http::shop::{self as network, MainTill};
use pos_sync_http::{CloudClient, DeviceSession};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use uuid::Uuid;

/// A till of the shop, as the main till lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Till {
    pub device_id: Uuid,
    pub register_id: Uuid,
    pub name: String,
    pub code: String,
    pub os: String,
    /// Epoch ms.
    pub joined_at: i64,
    pub last_seen_at: Option<i64>,
}

/// The main till's files, in the till's data folder.
pub(crate) fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("shop")
}

/// The files came out of a backup and are not in use yet: the tills are to hear of it.
const ANEW: &str = "from-a-backup";

/// What this till is in its shop.
pub(crate) struct Shop {
    pub known: Option<Known>,
    /// It is the main till, and at work.
    pub main: Option<Arc<Main>>,
    /// Why the main till is not at work.
    pub problem: Option<String>,
    /// Keeps what the main till gave this one to come in with.
    pub credentials: Arc<dyn CredentialStore>,
    /// Tests: this computer alone is the network.
    pub alone: bool,
}

impl Shop {
    /// Takes up what the database says this till is.
    pub async fn start(
        db: &LocalDb,
        data_dir: &Path,
        keys: &dyn DbKeyStore,
        credentials: Arc<dyn CredentialStore>,
        alone: bool,
    ) -> Self {
        let mut shop = Self {
            known: None,
            main: None,
            problem: None,
            credentials,
            alone,
        };
        let known = match main_till::get(db).await {
            Ok(known) => known,
            Err(e) => {
                tracing::error!(error = %e, "what this till is in its shop could not be read");
                None
            }
        };
        // Also when this is the main till no longer: its files are kept, and open again later.
        let opens = with_todays_key(&folder(data_dir), db, keys).await;
        let Some(known) = known else { return shop };
        shop.known = Some(known.clone());
        if known.role == Role::Joined && matches!(shop.credentials.get_refresh_token().await, Ok(None)) {
            // It left, and came back from a backup of before: the main till does not let it in like that.
            let store = SqliteStore::new(db.clone());
            if let Err(e) = store.mark_revoked().await {
                tracing::error!(error = %e, "that this till has to join again was not noted");
            }
        }
        if known.role == Role::Main {
            let main = match opens {
                Ok(()) => shop.open(db, data_dir, &known).await,
                Err(e) => Err(e),
            };
            match main {
                Ok(main) => shop.main = Some(Arc::new(main)),
                Err(e) => {
                    tracing::error!(error = %e, "the main till is not at work");
                    shop.problem = Some(e);
                }
            }
        }
        shop
    }

    async fn open(&mut self, db: &LocalDb, data_dir: &Path, known: &Known) -> Result<Main, String> {
        let text = |e: pos_local_db::StoreError| e.to_string();
        let dir = folder(data_dir);
        let key = db.key().map(|k| k.for_sqlcipher());
        let store = SqliteStore::new(db.clone());
        let facts = store.link_facts().await.map_err(|e| e.to_string())?;
        if main_till::has_files(db).await.map_err(text)? {
            if !is_its_own(&dir, key.clone(), known, self.alone, &store, &facts).await {
                from_the_backup(db, &dir).await?;
            }
            main_till::drop_files(db).await.map_err(text)?;
        }
        let anew = dir.join(ANEW).exists();
        let start = async || Main::start(&dir, key.clone(), anew, self.alone, Some(known.port)).await;
        let mut main = start().await?;
        let _ = std::fs::remove_file(dir.join(ANEW));
        match agree(&main, &store, &facts).await? {
            Agree::Yes => {}
            // It was put back to a backup: what it did since then is there.
            Agree::ThereIsMore => drop(backup::begin_replay(db).await.map_err(text)?),
            Agree::No => {
                tracing::warn!("the shop's shared data is not that of this till; it begins anew");
                main.stop().await;
                set_aside(&dir)?;
                main = start().await?;
            }
        }

        // Its own place, which a new computer or a lost folder does not have.
        main.make(&facts.business).await?;
        let here = main.here();
        let pass = self.credentials.get_refresh_token().await.ok().flatten();
        let here_before = facts.link_state == "linked" && known.certificate == hex(&here.certificate);
        if pass.is_none() || !here_before {
            take_its_place(&main, &facts, self.credentials.as_ref(), &store).await?;
        }
        let now = Known {
            certificate: hex(&here.certificate),
            port: here.port,
            ..known.clone()
        };
        if now != *known {
            main_till::set(db, &now).await.map_err(text)?;
        }
        self.known = Some(now);
        Ok(main)
    }

    /// How this till reaches its main till, in place of a cloud.
    pub fn at(&self) -> Option<CloudAt> {
        let known = self.known.as_ref()?;
        let main = match &self.main {
            Some(main) => main.here(),
            None => there(known)?,
        };
        let client = CloudClient::of_main_till(&main, env!("CARGO_PKG_VERSION"))
            .inspect_err(|e| tracing::error!(error = %e, "the main till cannot be asked"))
            .ok()?;
        Some(CloudAt::of(client, self.credentials.clone()))
    }
}

/// Gives the main till its own place in its shop, and keeps what it is let in with.
pub(crate) async fn take_its_place(
    main: &Main,
    facts: &LinkFacts,
    credentials: &dyn CredentialStore,
    store: &SqliteStore,
) -> Result<(), String> {
    let me = main.admit_itself(Itself {
        business: facts.business.business_id,
        register_id: facts.register_id,
        name: facts.register_name.clone(),
        code: facts.register_code.clone(),
        location: facts.location_id,
        installation: facts.installation_id,
    })?;
    credentials
        .set_refresh_token(me.refresh_token)
        .await
        .map_err(|e| e.to_string())?;
    store.finish_create(me.device_id).await.map_err(|e| e.to_string())
}

/// The main till of another device, where it was heard last.
pub(crate) fn there(known: &Known) -> Option<MainTill> {
    Some(MainTill {
        address: known.address.clone(),
        port: known.port,
        certificate: unhex(&known.certificate)?.try_into().ok()?,
    })
}

/// The shop's files get the till's new key too, after it was changed. One that a power cut left with
/// room and nothing in it goes: it is made anew.
async fn with_todays_key(dir: &Path, db: &LocalDb, keys: &dyn DbKeyStore) -> Result<(), String> {
    for file in files_in(dir) {
        pos_local_db::begin_anew_if_unwritten(&file).map_err(|e| e.to_string())?;
    }
    let Some(now) = db.key() else { return Ok(()) };
    for file in files_in(dir) {
        crypto::clear_half_done(&file);
        if crypto::file_kind(&file) == FileKind::Missing || crypto::key_opens(&file, now).await {
            continue;
        }
        let before = keys.read(Slot::Previous).await?;
        let before = before.ok_or("the shop's shared data does not open with this till's key")?;
        crypto::change_key(&file, &before, now)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether all the shop's files open with this key; the one before may be forgotten then.
pub(crate) async fn all_open(data_dir: &Path, key: &crypto::DbKey) -> bool {
    for file in files_in(&folder(data_dir)) {
        if !crypto::key_opens(&file, key).await {
            return false;
        }
    }
    true
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok);
    all.map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sqlite"))
        .collect()
}

/// Whether the shop's data goes with this till's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Agree {
    Yes,
    /// It has all of this till's events, and later ones that are not here.
    ThereIsMore,
    /// It has others under the same numbers: this till went on from an older backup.
    No,
}

pub(crate) async fn agree(main: &Main, store: &SqliteStore, facts: &LinkFacts) -> Result<Agree, String> {
    let text = |e: pos_application::queries::QueryError| e.to_string();
    let mine = store.push_state().await.map_err(text)?.max_sequence;
    let (has, _) = main.has(facts.register_id, 0)?;
    let both = has.min(mine);
    if both > 0 {
        let (_, theirs) = main.has(facts.register_id, both)?;
        let ours = store.outbox_batch(both - 1, 1, usize::MAX).await.map_err(text)?;
        if theirs != ours.first().map(|e| e.event_id) {
            return Ok(Agree::No);
        }
    }
    Ok(if has > mine {
        Agree::ThereIsMore
    } else {
        Agree::Yes
    })
}

/// Keeps the shop's data beside its place, which is empty then.
pub(crate) fn set_aside(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        let aside = dir.with_file_name(format!("shop-before-{}", crate::backups::now_ms()));
        pos_local_db::move_folder(dir, &aside).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether the shop's data on this computer is that of the main till this one is, and opens: then
/// it is newer than what is in a backup.
async fn is_its_own(
    dir: &Path,
    key: Option<String>,
    known: &Known,
    alone: bool,
    store: &SqliteStore,
    facts: &LinkFacts,
) -> bool {
    if !dir.join(server::OWN).exists() || dir.join(ANEW).exists() {
        return false;
    }
    match Main::start(dir, key, false, alone, Some(known.port)).await {
        Ok(main) => {
            let its_own = hex(&main.here().certificate) == known.certificate
                && agree(&main, store, facts).await.is_ok_and(|a| a != Agree::No);
            main.stop().await;
            its_own
        }
        Err(e) => {
            tracing::warn!(error = %e, "the shop's shared data does not open; that of the backup is taken");
            false
        }
    }
}

/// Puts the shop's files of a backup in their place. What was there is kept beside them.
async fn from_the_backup(db: &LocalDb, dir: &Path) -> Result<(), String> {
    set_aside(dir)?;
    // Under another name until all of it is there.
    let coming = dir.with_file_name("shop-coming");
    let _ = std::fs::remove_dir_all(&coming);
    main_till::take_out(db, &coming)
        .await
        .map_err(|e| e.to_string())?;
    std::fs::write(coming.join(ANEW), b"").map_err(|e| e.to_string())?;
    pos_local_db::move_folder(&coming, dir).map_err(|e| e.to_string())
}

/// Tells this till when the main till came back from a backup: what that one lost goes there again.
/// To be called before anything asks it: the first token already says so.
pub(crate) fn hear_of_a_return(session: &Arc<DeviceSession>, db: &LocalDb) {
    let (me, db): (Weak<DeviceSession>, _) = (Arc::downgrade(session), db.clone());
    session.when_told_the_epoch(move |epoch| {
        let (me, db, epoch) = (me.clone(), db.clone(), epoch.to_owned());
        tokio::spawn(async move {
            let known = main_till::get(&db).await.ok().flatten();
            if known.is_none_or(|k| k.epoch == epoch) {
                return;
            }
            let Some(session) = me.upgrade() else { return };
            let ack = match session.ack().await {
                Ok(ack) => ack,
                Err(e) => {
                    tracing::warn!(error = %e, "the main till came back; it is asked again later");
                    return;
                }
            };
            match main_till::came_back(&db, &epoch, ack).await {
                Ok(()) => tracing::warn!(
                    ack,
                    "the main till came back from a backup; what it lost goes there"
                ),
                Err(e) => tracing::error!(error = %e, "the main till's return was not noted"),
            }
        });
    });
}

/// Looks for the main till when it does not answer where it was.
pub(crate) async fn find(
    db: &LocalDb,
    client: &CloudClient,
    own: &[std::net::Ipv4Addr],
) -> Result<bool, String> {
    let known = main_till::get(db).await.map_err(|e| e.to_string())?;
    let Some(main) = known.as_ref().and_then(there) else {
        return Ok(false);
    };
    if network::is_there(&main).await {
        return Ok(false);
    }
    let Some(found) = network::find_again(&main, own).await else {
        return Ok(false);
    };
    tracing::info!(address = %found.address, "the main till has another address");
    client.move_to(&found);
    main_till::moved(db, &found.address, found.port)
        .await
        .map_err(|e| e.to_string())?;
    Ok(true)
}

/// While the main till cannot be reached, looks for it now and then: soon at first, then every five
/// minutes, as it is off at night.
pub(crate) fn keep_finding(
    db: LocalDb,
    client: CloudClient,
    retry: impl Fn() + Send + 'static,
) -> tokio::task::AbortHandle {
    const SOON: Duration = Duration::from_secs(30);
    const LATE: Duration = Duration::from_secs(300);
    tokio::spawn(async move {
        let mut wait = SOON;
        loop {
            tokio::time::sleep(wait).await;
            let trouble = main_till::trouble(&db).await;
            if !matches!(trouble.as_deref(), Some("OFFLINE" | "TIMEOUT")) {
                wait = SOON;
                continue;
            }
            match find(&db, &client, &network::own_addresses()).await {
                Ok(true) => {
                    wait = SOON;
                    retry();
                }
                Ok(false) => wait = (wait * 2).min(LATE),
                Err(e) => tracing::warn!(error = %e, "the main till could not be looked for"),
            }
        }
    })
    .abort_handle()
}

/// The owner's side of linking, for the main till: it is its own cloud.
pub(crate) struct OwnAccount(pub Arc<Main>);

/// Nobody signs in to the main till: who may do this was asked on the till itself.
pub(crate) fn nobody() -> OwnerSession {
    OwnerSession {
        token: Secret::new(String::new()),
    }
}

#[async_trait::async_trait]
impl CloudAccount for OwnAccount {
    async fn login(&self, _: &str, _: &Secret<String>) -> Result<OwnerSession, LinkError> {
        Err(LinkError::NotFound)
    }
    async fn businesses(&self, _: &OwnerSession) -> Result<Vec<CloudBusiness>, LinkError> {
        Ok(Vec::new())
    }
    async fn create_business(&self, _: &OwnerSession, b: &NewCloudBusiness) -> Result<(), LinkError> {
        self.0.make(b).await.map_err(LinkError::Other)
    }
    async fn register_device(
        &self,
        _: &OwnerSession,
        r: &DeviceRegistration,
    ) -> Result<Registered, LinkError> {
        let (location, _) = r.location.clone().ok_or(LinkError::NotFound)?;
        self.0
            .admit_itself(Itself {
                business: r.business_id,
                register_id: r.register_id,
                name: r.register_name.clone(),
                code: r.register_code.clone().unwrap_or_default(),
                location,
                installation: r.installation_id,
            })
            .map_err(LinkError::Other)
    }
}

/// A till that joined has nothing to ask of an account.
pub(crate) struct NoAccount;

#[async_trait::async_trait]
impl CloudAccount for NoAccount {
    async fn login(&self, _: &str, _: &Secret<String>) -> Result<OwnerSession, LinkError> {
        Err(LinkError::NotFound)
    }
    async fn businesses(&self, _: &OwnerSession) -> Result<Vec<CloudBusiness>, LinkError> {
        Ok(Vec::new())
    }
    async fn create_business(&self, _: &OwnerSession, _: &NewCloudBusiness) -> Result<(), LinkError> {
        Err(LinkError::NotFound)
    }
    async fn register_device(
        &self,
        _: &OwnerSession,
        _: &DeviceRegistration,
    ) -> Result<Registered, LinkError> {
        Err(LinkError::NotFound)
    }
}
