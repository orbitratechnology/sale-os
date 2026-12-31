//! A till and the shop's main till, over TLS on this computer: joining with a code, being sent away, and
//! a main till that came back from a backup.

use pos_application::link::CredentialStore;
use pos_application::sync::{SyncTransport, TransportError};
use pos_domain::Secret;
use pos_shop_server::{NewShop, Newcomer, Options, ShopServer};
use pos_sync::shop::{Invitation, JoinCode, Joined, JoiningTill};
use pos_sync_http::shop::{JoinError, MainTill, is_there, join};
use pos_sync_http::{CloudClient, DeviceSession, MemoryCredentials};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const KEY: &str = "\"x'5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A5A'\"";

fn options(dir: &Path, anew: bool) -> Options {
    Options {
        dir: dir.to_owned(),
        key: Some(KEY.into()),
        app_version: "0.1.0".into(),
        anew,
        alone: true,
        port: None,
    }
}

struct Shop {
    server: ShopServer,
    business: Uuid,
    register: Uuid,
}

impl Shop {
    async fn open(dir: &Path) -> Self {
        let server = ShopServer::start(options(dir, false)).await.unwrap();
        let (business, register) = (Uuid::now_v7(), Uuid::now_v7());
        let shop = NewShop {
            business_id: business,
            name: "Nuwan Stores".into(),
            country_code: "LK".into(),
            timezone: "Asia/Colombo".into(),
            currency_code: "LKR".into(),
            currency_exponent: 2,
            prices_include_tax: true,
        };
        server.make(&shop).await.unwrap();
        server.make(&shop).await.unwrap();
        let itself = Newcomer {
            register_id: register,
            name: "Till 1".into(),
            code: Some("R01".into()),
            location: Some(Uuid::now_v7()),
            installation: Uuid::now_v7(),
            app_version: "0.1.0".into(),
            os: "linux".into(),
        };
        assert_eq!(
            server.admit_itself(business, itself).unwrap().register_code,
            "R01"
        );
        Self {
            server,
            business,
            register,
        }
    }

    fn invitation(&self, code: JoinCode) -> Invitation {
        at(&self.server, code)
    }

    fn invite(&self) -> Invitation {
        self.invitation(self.server.invite(true).unwrap().0)
    }
}

fn at(server: &ShopServer, code: JoinCode) -> Invitation {
    Invitation {
        code,
        addresses: vec!["127.0.0.1".into()],
        port: server.port(),
    }
}

fn till(business: Uuid, register: Uuid) -> JoiningTill {
    JoiningTill {
        business_id: business,
        register_id: register,
        register_name: "Till 2".into(),
        register_code: "R01".into(),
        installation_id: Uuid::now_v7(),
        app_version: "0.1.0".into(),
        os: "android".into(),
    }
}

/// Why it was not let in. What it is given otherwise is never printed.
async fn refused(invited: &Invitation, till: JoiningTill) -> JoinError {
    join(invited, till).await.err().expect("it was let in")
}

fn stranger() -> JoiningTill {
    till(Uuid::now_v7(), Uuid::now_v7())
}

async fn session(main: &MainTill, joined: &Joined) -> (DeviceSession, Arc<Mutex<Vec<String>>>) {
    let kept = Arc::new(MemoryCredentials::default());
    kept.set_refresh_token(Secret::new(joined.refresh_token.clone()))
        .await
        .unwrap();
    let session = DeviceSession::new(CloudClient::of_main_till(main, "0.1.0").unwrap(), kept);
    let epochs = Arc::new(Mutex::new(Vec::new()));
    let hears = epochs.clone();
    session.when_told_the_epoch(move |e| hears.lock().unwrap().push(e.to_owned()));
    (session, epochs)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_till_joins_with_the_code_once() {
    let dir = tempfile::tempdir().unwrap();
    let shop = Shop::open(dir.path()).await;
    let invited = shop.invite();
    let (main, joined) = join(&invited, stranger()).await.unwrap();
    assert_eq!(main.certificate, shop.server.fingerprint());
    assert_eq!((joined.business_id, joined.again), (shop.business, false));
    assert_eq!(joined.business_name, "Nuwan Stores");
    assert_eq!(joined.register_code, "R02", "R01 is the main till's");
    assert!(is_there(&main).await);

    let (session, epochs) = session(&main, &joined).await;
    assert_eq!(session.ack().await.unwrap(), 0);
    session.bootstrap(None).await.unwrap();
    assert_eq!(epochs.lock().unwrap()[0], joined.epoch);

    // Used: for this till too.
    assert_eq!(refused(&invited, stranger()).await, JoinError::Code);
    let names: Vec<_> = shop
        .server
        .tills()
        .unwrap()
        .into_iter()
        .map(|t| (t.code, t.name, t.os))
        .collect();
    let of = |code: &str, name: &str, os: &str| (code.to_owned(), name.to_owned(), Some(os.to_owned()));
    assert_eq!(
        names,
        [of("R01", "Till 1", "linux"), of("R02", "Till 2", "android")]
    );

    // Sent away, it hears so at its next question.
    assert!(shop.server.send_away(joined.device_id).unwrap());
    assert_eq!(session.ack().await.unwrap_err(), TransportError::DeviceRevoked);
    assert_eq!(shop.server.tills().unwrap().len(), 1);

    // It comes again with a new code, as the same till, and keeps its number.
    let mut back = till(shop.business, joined.register_id);
    back.register_code = "R02".into();
    let (_, again) = join(&shop.invite(), back).await.unwrap();
    assert!(again.again && again.register_id == joined.register_id && again.register_code == "R02");
    assert_ne!(again.device_id, joined.device_id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_gets_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let shop = Shop::open(dir.path()).await;
    let wrong = |n: u8| shop.invitation(JoinCode::new([n; 12]));
    // No code was given out.
    assert_eq!(refused(&wrong(1), stranger()).await, JoinError::Code);
    let right = shop.invite();
    for n in 1..=5 {
        assert_eq!(refused(&wrong(n), stranger()).await, JoinError::Code);
    }
    let e = refused(&right, stranger()).await;
    assert_eq!(e, JoinError::Code, "taken back after five wrong ones");
    let right = shop.invite();
    assert!(shop.server.take_back() && !shop.server.take_back());
    assert_eq!(refused(&right, stranger()).await, JoinError::Code);

    // Another main till that pretends to be this one does not know the code.
    let other = tempfile::tempdir().unwrap();
    let false_one = Shop::open(other.path()).await;
    let (code, _) = shop.server.invite(true).unwrap();
    let led_astray = false_one.invitation(code.clone());
    assert_eq!(refused(&led_astray, stranger()).await, JoinError::Code);
    // A copy of the main till is not another till.
    let copy = till(shop.business, shop.register);
    let e = refused(&shop.invitation(code), copy).await;
    assert_eq!(e, JoinError::Copy);

    // What else the API has is not to be had from the network.
    let (main, joined) = join(&shop.invite(), stranger()).await.unwrap();
    let away = CloudClient::of_main_till(&main, "0.1.0").unwrap();
    use pos_application::link::{CloudAccount, LinkError, OwnerSession};
    let e = away
        .login("main-till", &Secret::new("-".into()))
        .await
        .unwrap_err();
    assert!(matches!(e, LinkError::NotFound | LinkError::Other(_)), "{e:?}");
    // Not even with the owner's own token.
    let owner = OwnerSession {
        token: Secret::new(shop.server.owner_token()),
    };
    assert!(away.businesses(&owner).await.is_err());
    // A token of another shop's main till is worth nothing here.
    let elsewhere = MainTill {
        address: "127.0.0.1".into(),
        port: false_one.server.port(),
        certificate: false_one.server.fingerprint(),
    };
    let (astray, _) = session(&elsewhere, &joined).await;
    assert_eq!(astray.ack().await.unwrap_err(), TransportError::DeviceRevoked);
    // And this till's client accepts no other certificate.
    let moved = MainTill {
        port: false_one.server.port(),
        ..main
    };
    assert!(!is_there(&moved).await);
}

/// Copies the files back as a restore does.
fn brought_back(files: &[PathBuf]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for f in files {
        std::fs::copy(f, dir.path().join(f.file_name().unwrap())).unwrap();
    }
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_main_till_from_a_backup_is_still_the_same_to_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let shop = Shop::open(dir.path()).await;
    let (_, before) = join(&shop.invite(), stranger()).await.unwrap();
    let copies = tempfile::tempdir().unwrap();
    let files = shop.server.copy_to(copies.path()).unwrap();
    assert_eq!(files.len(), 3);
    for f in &files {
        let head = std::fs::read(f).unwrap();
        assert!(!head.starts_with(b"SQLite format 3"), "{f:?} is encrypted");
        assert!(pos_shop_server::is_its_file(
            &f.file_name().unwrap().to_string_lossy()
        ));
    }
    // After the backup: another till joins, and then the computer dies.
    let (_, after) = join(&shop.invite(), stranger()).await.unwrap();
    assert_eq!(after.register_code, "R03");
    let certificate = shop.server.fingerprint();
    drop(shop);

    let new = brought_back(&files);
    let server = ShopServer::start(options(new.path(), true)).await.unwrap();
    let main = MainTill {
        address: "127.0.0.1".into(),
        port: server.port(),
        certificate,
    };
    assert!(is_there(&main).await, "it has the same certificate");
    for joined in [&before, &after] {
        let (session, epochs) = session(&main, joined).await;
        assert_eq!(session.ack().await.unwrap(), 0);
        let told = epochs.lock().unwrap()[0].clone();
        assert_ne!(told, joined.epoch, "it hears that the main till came back");
    }
    let codes: Vec<_> = server.tills().unwrap().into_iter().map(|t| t.code).collect();
    assert_eq!(
        codes,
        ["R01", "R02", "R03"],
        "the one the backup did not know is back"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_files_open_with_the_key_only() {
    let dir = tempfile::tempdir().unwrap();
    drop(Shop::open(dir.path()).await);
    let mut other = options(dir.path(), false);
    other.key = Some(KEY.replace("5A", "5B"));
    assert!(ShopServer::start(other).await.is_err());
    assert!(ShopServer::start(options(dir.path(), false)).await.is_ok());
}

/// Where the shop's data is moved aside, nothing may be open in it any more: Windows does not move such a
/// folder. Also not by a till that is still connected.
#[tokio::test(flavor = "multi_thread")]
async fn once_it_has_stopped_its_files_are_closed() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("shop");
    for n in 0..20 {
        let shop = Shop::open(&folder).await;
        let (main, joined) = join(&shop.invite(), stranger()).await.unwrap();
        let (session, _) = session(&main, &joined).await;
        session.ack().await.unwrap();
        shop.server.stop().await;
        #[cfg(target_os = "linux")]
        for open in std::fs::read_dir("/proc/self/fd").unwrap().filter_map(Result::ok) {
            let file = std::fs::read_link(open.path()).unwrap_or_default();
            assert!(!file.starts_with(&folder), "{file:?} is open, round {n}");
        }
        std::fs::rename(&folder, dir.path().join(format!("before-{n}"))).unwrap();
    }
}
