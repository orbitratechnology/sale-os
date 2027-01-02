//! Several tills in one shop without a cloud (ADR-041): they join the main till with a code, sell
//! while the shop's network fails, and find each other again after the main till was lost.

use pos_application::auth::Argon2PinHasher;
use pos_application::link::{CredentialStore, LinkError};
use pos_domain::Secret;
use pos_domain::catalog::{ProductType, Unit};
use pos_domain::settlement::TenderKind;
use pos_domain::{ErrorCode, Money};
use pos_local_db::crypto::DbKey;
use pos_runtime::api::shop::{ShopPart, ShopStatusDto};
use pos_runtime::db_key::{DbKeyStore, MemoryDbKey, Slot};
use pos_runtime::dto::{
    AddViaDto, CloudGroupByDto, CreateWorkspaceInput, DateRangeDto, ProductInputDto, TaxRateInput,
    TenderInputDto, VariantInputDto,
};
use pos_runtime::{AppServices, FileDialog, api};
use pos_sync_http::MemoryCredentials;
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot::Receiver;

const PIN: &str = "1234";

/// The way from the tills to the main till: it can be cut, fail now and then, and be listened to.
struct Network {
    address: Ipv4Addr,
    port: u16,
    main: Arc<AtomicU16>,
    up: Arc<AtomicBool>,
    /// Every how many connections one is cut after some bytes; 0: none.
    fails: Arc<AtomicU64>,
    heard: Arc<Mutex<Vec<u8>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Network {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Network {
    async fn at(address: Ipv4Addr, port: u16) -> Self {
        let door = TcpListener::bind((address, port)).await.unwrap();
        let port = door.local_addr().unwrap().port();
        let main = Arc::new(AtomicU16::new(0));
        let up = Arc::new(AtomicBool::new(true));
        let fails = Arc::new(AtomicU64::new(0));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (m, u, f, h) = (main.clone(), up.clone(), fails.clone(), heard.clone());
        let task = tokio::spawn(async move {
            let count = AtomicU64::new(0);
            loop {
                let Ok((from, _)) = door.accept().await else {
                    return;
                };
                let to = m.load(Ordering::Relaxed);
                if !u.load(Ordering::Relaxed) || to == 0 {
                    continue;
                }
                let n = count.fetch_add(1, Ordering::Relaxed) + 1;
                let every = f.load(Ordering::Relaxed);
                // Cut somewhere within: before, in the middle of or after an answer.
                let most = if every > 0 && n.is_multiple_of(every) {
                    1_500 + (n * 977 % 9_000) as usize
                } else {
                    usize::MAX
                };
                tokio::spawn(carry(from, to, u.clone(), h.clone(), most));
            }
        });
        Self {
            address,
            port,
            main,
            up,
            fails,
            heard,
            task,
        }
    }

    async fn new() -> Self {
        Self::at(Ipv4Addr::LOCALHOST, 0).await
    }

    /// The code as it is scanned, for tills on this side.
    fn through(&self, scan: &str) -> String {
        let parts: Vec<&str> = scan.split(':').collect();
        format!(
            "{}:{}:{}:{}:{}",
            parts[0], parts[1], parts[2], self.port, self.address
        )
    }

    async fn leads_to(&self, main: &AppServices) {
        let port: i64 = number(main, "SELECT port FROM main_till").await;
        self.main.store(u16::try_from(port).unwrap(), Ordering::Relaxed);
    }

    fn is_up(&self, up: bool) {
        self.up.store(up, Ordering::Relaxed);
    }
}

async fn carry(mut from: TcpStream, to: u16, up: Arc<AtomicBool>, heard: Arc<Mutex<Vec<u8>>>, most: usize) {
    let Ok(mut to) = TcpStream::connect((Ipv4Addr::LOCALHOST, to)).await else {
        return;
    };
    let (mut a, mut b) = (vec![0; 16 * 1024], vec![0; 16 * 1024]);
    let mut carried = 0;
    let mut look = tokio::time::interval(Duration::from_millis(20));
    loop {
        let (n, there) = tokio::select! {
            n = from.read(&mut a) => (n, true),
            n = to.read(&mut b) => (n, false),
            _ = look.tick() => {
                if up.load(Ordering::Relaxed) { continue }
                return
            }
        };
        let Ok(n @ 1..) = n else { return };
        carried += n;
        if carried > most {
            return;
        }
        let bytes = if there { &a[..n] } else { &b[..n] };
        heard.lock().unwrap().extend_from_slice(bytes);
        let sent = if there {
            to.write_all(bytes).await
        } else {
            from.write_all(bytes).await
        };
        if sent.is_err() {
            return;
        }
    }
}

/// Answers the system's dialogs with the path given last.
#[derive(Clone, Default)]
struct Picks(Arc<Mutex<Option<PathBuf>>>);

impl Picks {
    fn answer(&self) -> Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(self.0.lock().unwrap().take()).unwrap();
        rx
    }
}

impl FileDialog for Picks {
    fn ask(&self, _: &str, _: (&str, &[&str])) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
    fn folder(&self) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
    fn open(&self, _: (&str, &[&str])) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
}

/// A device: its folder and its keychain stay when the app starts again.
struct Device {
    dir: tempfile::TempDir,
    keys: Arc<MemoryDbKey>,
    pass: Arc<MemoryCredentials>,
    picks: Picks,
    restarts: Arc<AtomicUsize>,
}

impl Device {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            keys: Arc::default(),
            pass: Arc::default(),
            picks: Picks::default(),
            restarts: Arc::default(),
        }
    }

    async fn start(&self) -> AppServices {
        let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
        let restarts = self.restarts.clone();
        let keys: Arc<dyn DbKeyStore> = self.keys.clone();
        AppServices::start_in(self.dir.path(), None, hasher, keys, None, self.pass.clone(), true)
            .await
            .with_file_dialog(Arc::new(self.picks.clone()))
            .with_restart(Arc::new(move || {
                restarts.fetch_add(1, Ordering::Relaxed);
            }))
    }

    /// The app starts again, as it asked to.
    async fn again(&self, s: AppServices) -> AppServices {
        assert_eq!(
            self.restarts.swap(0, Ordering::Relaxed),
            1,
            "it asked to be started again"
        );
        self.on(s).await
    }

    /// It is switched off and on.
    async fn on(&self, s: AppServices) -> AppServices {
        closed(s).await;
        let s = self.start().await;
        if count(&s, "businesses").await > 0 {
            sign_in(&s).await;
        }
        s
    }
}

async fn closed(s: AppServices) {
    s.db.clone().unwrap().close().await;
    drop(s);
}

async fn number(s: &AppServices, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(s.db.as_ref().unwrap().readers())
        .await
        .unwrap()
}

async fn count(s: &AppServices, table: &str) -> i64 {
    number(s, &format!("SELECT count(*) FROM {table}")).await
}

async fn texts(s: &AppServices, sql: &str) -> Vec<String> {
    sqlx::query_scalar(sql)
        .fetch_all(s.db.as_ref().unwrap().readers())
        .await
        .unwrap()
}

async fn sign_in(s: &AppServices) {
    let who = api::app::auth_list_users(s).await.unwrap();
    api::app::auth_login(s, who[0].user_id, PIN.into()).await.unwrap();
}

async fn shop(s: &AppServices, name: &str) {
    let made = api::app::setup_create_workspace(
        s,
        CreateWorkspaceInput {
            from_setup_file: false,
            business_name: name.into(),
            legal_name: None,
            address_lines: Vec::new(),
            phone: None,
            email: None,
            country_code: "LK".into(),
            timezone: "Asia/Colombo".into(),
            currency_code: "LKR".into(),
            prices_include_tax: true,
            location_name: "Main".into(),
            register_name: "Counter".into(),
            shop_kind: None,
            colour: None,
            owner_name: "Nuwan".into(),
            owner_pin: PIN.into(),
            tax_rates: vec![TaxRateInput {
                name: "VAT".into(),
                rate_ppm: 180_000,
            }],
        },
    )
    .await
    .unwrap();
    api::app::auth_login(s, made.owner_user_id, PIN.into())
        .await
        .unwrap();
}

async fn goods(s: &AppServices, name: &str) {
    let taxes = api::sale::tax_list(s).await.unwrap();
    let input = ProductInputDto {
        name: name.into(),
        other_name: None,
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: taxes[0].tax_category_id,
        quick_select: false,
        icon: None,
        colour: None,
        variants: vec![VariantInputDto {
            variant_id: None,
            sku: None,
            options: BTreeMap::new(),
            price: Money::from_minor(25_000),
            wholesale_price: None,
            cost: None,
            track_stock: true,
            low_stock_threshold: None,
            scan_qty: None,
            shelf: None,
            barcodes: Vec::new(),
        }],
    };
    api::sale::product_create(s, input).await.unwrap();
}

async fn sell(s: &AppServices) -> String {
    let item = texts(s, "SELECT v.variant_id FROM product_variants v JOIN products p USING (product_id) WHERE p.name = 'Ceylon Tea'")
        .await
        .remove(0);
    api::sale::cart_add_variant(s, item.parse().unwrap(), None, AddViaDto::Search)
        .await
        .unwrap();
    let cart = api::sale::cart_current(s).await.unwrap();
    let paid = TenderInputDto {
        kind: TenderKind::Cash,
        amount: cart.total,
        reference: None,
    };
    api::sale::checkout_complete(s, cart.cart_id, cart.revision, vec![paid], None)
        .await
        .unwrap()
        .receipt_number
}

/// What this till says is there of the tea.
async fn stock(s: &AppServices) -> String {
    let all = api::sale::stock_overview(s, false).await.unwrap();
    let tea = all.rows.iter().find(|r| r.name == "Ceylon Tea").unwrap();
    tea.sellable.to_string()
}

/// Waits until it is so, for half a minute at most.
async fn until<F: Future<Output = Result<(), String>>>(what: &str, is_so: impl Fn() -> F) {
    let since = Instant::now();
    loop {
        match is_so().await {
            Ok(()) => return,
            Err(now) if since.elapsed() > Duration::from_secs(40) => panic!("{what}: {now}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Every till sent all it did, and all of them have the same goods, prices and stock.
async fn in_step(tills: &[&AppServices]) {
    until("in step", || async {
        let mut seen = BTreeSet::new();
        for (n, s) in tills.iter().enumerate() {
            let left = number(
                s,
                "SELECT (SELECT count(*) FROM outbox_events) - last_ack_sequence + (bootstrap_page IS NOT NULL)
                        + (replay_after IS NOT NULL) FROM sync_state",
            )
            .await;
            if left != 0 {
                let why = texts(s, "SELECT coalesce(last_error_code, '-') FROM sync_state").await;
                return Err(format!("till {n} still has {left} to send ({why:?})"));
            }
            let prices = texts(
                s,
                "SELECT p.name || ' ' || v.price_minor FROM products p JOIN product_variants v USING (product_id) ORDER BY 1",
            )
            .await;
            seen.insert(format!("{prices:?} {}", stock(s).await));
        }
        if seen.len() == 1 { Ok(()) } else { Err(format!("{seen:?}")) }
    })
    .await;
}

/// The sales that the main till counts for every till, by its code.
async fn counted(main: &AppServices) -> BTreeMap<String, u32> {
    let today = texts(main, "SELECT date('now', '+5 hours', '+30 minutes')")
        .await
        .remove(0);
    let days = DateRangeDto {
        from: today.clone(),
        to: today,
    };
    let ask = || api::report::reports_cloud_sales(main, days.clone(), CloudGroupByDto::Register);
    // The main till knows that nothing is missing once each till has asked again.
    until("the figures are whole", || async {
        let now = ask().await.unwrap().freshness;
        if now == "fully_synchronized" {
            Ok(())
        } else {
            Err(now)
        }
    })
    .await;
    let report = ask().await.unwrap();
    let code = |name: &str| {
        let of = report
            .registers
            .iter()
            .find(|r| name.contains(&r.code) || r.name == name);
        of.map_or_else(|| name.to_owned(), |r| r.code.clone())
    };
    report
        .rows
        .iter()
        .map(|r| (code(&r.label), r.sales_count))
        .collect()
}

async fn status(s: &AppServices) -> ShopStatusDto {
    api::shop::shop_status(s).await.unwrap()
}

/// A shop that sells for real, with one thing to sell.
async fn shop_that_sells(s: &AppServices) {
    shop(s, "Nuwan Stores").await;
    goods(s, "Ceylon Tea").await;
    // It does not count its drawer; the others hear of that as of everything.
    let drawer = "cash.require_session_for_sale";
    let all = api::app::settings_get(s).await.unwrap();
    let base = all.iter().find(|x| x.key == drawer).map_or(0, |x| x.version);
    api::app::settings_update(s, drawer.into(), serde_json::json!(false), base)
        .await
        .unwrap();
    api::app::register_go_live(s, PIN.into()).await.unwrap();
}

/// A main till with a shop, at work.
async fn main_till(d: &Device) -> AppServices {
    let s = d.start().await;
    shop_that_sells(&s).await;
    assert_eq!(status(&s).await.part, ShopPart::Alone);
    api::shop::shop_make_main(&s).await.unwrap();
    let s = d.again(s).await;
    let now = status(&s).await;
    assert_eq!((now.part, &now.problem), (ShopPart::Main, &None));
    assert_eq!(now.tills.len(), 1);
    s
}

/// A device where nothing was set up joins.
async fn joined(d: &Device, main: &AppServices, net: &Network) -> AppServices {
    let s = d.start().await;
    let code = api::shop::shop_invite(main).await.unwrap();
    let there = api::shop::shop_join(&s, net.through(&code.scan)).await.unwrap();
    assert_eq!((there.shop.as_str(), there.again), ("Nuwan Stores", false));
    let s = d.again(s).await;
    assert_eq!(status(&s).await.part, ShopPart::Joined);
    assert_eq!(texts(&s, "SELECT mode FROM device_identity").await, ["live"]);
    s
}

/// Three tills sell at the same time while every few connections break and the network goes away
/// now and then. In the end each sale is counted once, and all of them know the same.
#[tokio::test(flavor = "multi_thread")]
async fn three_tills_sell_over_a_network_that_fails() {
    let (one, two, three) = (Device::new(), Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    let third = joined(&three, &main, &net).await;
    in_step(&[&main, &second, &third]).await;
    assert_eq!(
        texts(
            &second,
            "SELECT code FROM registers r JOIN device_identity d USING (register_id)"
        )
        .await,
        ["R02"]
    );

    net.fails.store(3, Ordering::Relaxed);
    let numbers = Mutex::new(Vec::new());
    let selling = async |s: &AppServices| {
        for _ in 0..12 {
            let receipt = sell(s).await;
            numbers.lock().unwrap().push(receipt);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    };
    let failing = async {
        for _ in 0..4 {
            net.is_up(false);
            tokio::time::sleep(Duration::from_millis(120)).await;
            net.is_up(true);
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        goods(&third, "Sugar").await;
    };
    tokio::join!(selling(&main), selling(&second), selling(&third), failing);
    net.fails.store(0, Ordering::Relaxed);
    in_step(&[&main, &second, &third]).await;

    let all = counted(&main).await;
    let each = [("R01", 12), ("R02", 12), ("R03", 12)].map(|(c, n)| (c.to_owned(), n));
    assert_eq!(all, BTreeMap::from(each));
    assert_eq!(stock(&second).await, "-36");
    let numbers = numbers.into_inner().unwrap();
    assert_eq!(
        numbers.iter().collect::<BTreeSet<_>>().len(),
        36,
        "no receipt number twice"
    );
    assert_eq!(count(&main, "products").await, 2);
    assert_eq!(count(&main, "sync_conflicts").await, 0);

    // Whoever listened in the shop's network has nothing to read.
    let heard = net.heard.lock().unwrap().clone();
    assert!(heard.len() > 50_000, "it was listened to: {}", heard.len());
    for word in ["Nuwan", "Ceylon", "Sugar", "sales", "Bearer", "SALEOS", "receipt"] {
        let found = heard.windows(word.len()).any(|w| w == word.as_bytes());
        assert!(!found, "{word} went over the network readable");
    }
}

/// A shop that sold for a while becomes one with several tills: the main till has all of that to send
/// first, and lets others in and hears from them meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn tills_join_while_the_main_till_is_still_busy() {
    let (one, two, three) = (Device::new(), Device::new(), Device::new());
    let s = one.start().await;
    shop_that_sells(&s).await;
    for _ in 0..150 {
        sell(&s).await;
    }
    api::shop::shop_make_main(&s).await.unwrap();
    let main = one.again(s).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    let third = joined(&three, &main, &net).await;
    let selling = async |s: &AppServices| {
        for _ in 0..10 {
            sell(s).await;
        }
    };
    tokio::join!(selling(&main), selling(&second), selling(&third));
    in_step(&[&main, &second, &third]).await;
    let each = [("R01", 160), ("R02", 10), ("R03", 10)].map(|(c, n)| (c.to_owned(), n));
    assert_eq!(counted(&main).await, BTreeMap::from(each));
    assert_eq!(stock(&third).await, "-180");
}

/// The main till is switched off and has another address when it is on again. The others go on
/// selling meanwhile, and find it.
#[tokio::test(flavor = "multi_thread")]
async fn the_others_sell_on_while_the_main_till_is_off_and_find_it_again() {
    let (one, two) = (Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    in_step(&[&main, &second]).await;

    net.is_up(false);
    closed(main).await;
    for _ in 0..3 {
        sell(&second).await;
    }
    // It is known by its certificate alone: something else that answers there is not it.
    let other = Device::new();
    let stranger = main_till(&other).await;
    // A Mac has one address of its own only: there it moves to another port.
    let (address, port) = if cfg!(target_os = "macos") {
        (Ipv4Addr::LOCALHOST, pos_sync::shop::PORT + 1)
    } else {
        (Ipv4Addr::new(127, 0, 0, 7), net.port)
    };
    let elsewhere = Network::at(address, port).await;
    elsewhere.leads_to(&stranger).await;
    let near = [Ipv4Addr::new(127, 0, 0, 1)];
    assert!(!second.find_the_main_till(&near).await.unwrap());
    closed(stranger).await;

    let main = one.start().await;
    sign_in(&main).await;
    elsewhere.leads_to(&main).await;
    drop(net);
    assert!(second.find_the_main_till(&near).await.unwrap());
    let there = texts(&second, "SELECT address || ':' || port FROM main_till").await;
    assert_eq!(there, [format!("{address}:{port}")]);
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&3));
    // And from there on without looking.
    let second = two.on(second).await;
    sell(&second).await;
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&4));
}

/// The main till's computer is gone. It comes back on another one from a backup of the morning; what
/// the others did since goes there again, also of a till that joined after the backup.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_main_till_comes_back_and_the_others_bring_what_is_missing() {
    let (one, two, three) = (Device::new(), Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    sell(&main).await;
    sell(&second).await;
    in_step(&[&main, &second]).await;

    let stick = tempfile::tempdir().unwrap();
    *one.picks.0.lock().unwrap() = Some(stick.path().join("Sale OS"));
    api::backup::backup_add_folder(&main).await.unwrap();
    api::backup::backup_now(&main).await.unwrap();
    let key = api::backup::security_recovery_key(&main).await.unwrap().text;

    let third = joined(&three, &main, &net).await;
    for s in [&second, &third] {
        sell(s).await;
        sell(s).await;
    }
    goods(&second, "Sugar").await;
    in_step(&[&main, &second, &third]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&3));
    net.is_up(false);
    closed(main).await;
    drop(one);

    // The others go on.
    sell(&third).await;
    let new = Device::new();
    let s = new.start().await;
    *new.picks.0.lock().unwrap() = Some(stick.path().to_owned());
    let found = api::recover::recover_choose_folder(&s).await.unwrap().unwrap();
    let id = found[0].id.clone();
    let known = api::recover::recover_check(&s, id.clone(), Some(key.clone()))
        .await
        .unwrap();
    assert_eq!((known.part, known.needs_cloud), (ShopPart::Main, false));
    api::recover::recover_here(&s, id, Some(key), None).await.unwrap();
    let main = new.again(s).await;
    let now = status(&main).await;
    assert_eq!((now.part, &now.problem), (ShopPart::Main, &None));
    assert_eq!(now.tills.len(), 2, "the backup knows two: {:?}", now.tills);
    assert_eq!(count(&main, "products").await, 1);
    sell(&main).await;

    net.leads_to(&main).await;
    net.is_up(true);
    in_step(&[&main, &second, &third]).await;
    let all = counted(&main).await;
    let each = [("R01", 2), ("R02", 3), ("R03", 3)].map(|(c, n)| (c.to_owned(), n));
    assert_eq!(all, BTreeMap::from(each));
    assert_eq!(stock(&main).await, "-8");
    assert_eq!(count(&main, "products").await, 2);
    assert_eq!(status(&main).await.tills.len(), 3);
    // Its own next backup holds all of it, and not the files of the old one again.
    assert_eq!(
        number(
            &main,
            "SELECT count(*) FROM sqlite_schema WHERE name = 'shop_files'"
        )
        .await,
        0
    );
}

/// A till that had joined is lost too. A new code of the main till gives it its place, and what it did
/// after its backup, back; without one it goes on alone, and then cannot pretend to be the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_till_of_the_shop_comes_back_with_a_code() {
    let (one, two) = (Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    sell(&second).await;
    let stick = tempfile::tempdir().unwrap();
    *two.picks.0.lock().unwrap() = Some(stick.path().join("Sale OS"));
    api::backup::backup_add_folder(&second).await.unwrap();
    api::backup::backup_now(&second).await.unwrap();
    let key = api::backup::security_recovery_key(&second).await.unwrap().text;
    let last = sell(&second).await;
    in_step(&[&main, &second]).await;
    closed(second).await;

    let found = async |d: &Device, s: &AppServices| {
        *d.picks.0.lock().unwrap() = Some(stick.path().to_owned());
        api::recover::recover_choose_folder(s).await.unwrap().unwrap()[0]
            .id
            .clone()
    };
    let new = Device::new();
    let s = new.start().await;
    let id = found(&new, &s).await;
    let known = api::recover::recover_check(&s, id.clone(), Some(key.clone()))
        .await
        .unwrap();
    assert_eq!(known.part, ShopPart::Joined);
    let wrong = Some("SALEOS:JOIN:0000-0000-0000:1:127.0.0.1".to_owned());
    let e = api::recover::recover_here(&s, id.clone(), Some(key.clone()), wrong)
        .await
        .unwrap_err();
    assert_ne!(e.code, ErrorCode::Internal, "{e:?}");
    assert_eq!(count(&s, "businesses").await, 0, "nothing changed");
    let code = api::shop::shop_invite(&main).await.unwrap();
    let code = Some(net.through(&code.scan));
    api::recover::recover_here(&s, id, Some(key.clone()), code)
        .await
        .unwrap();
    let second = new.again(s).await;
    in_step(&[&main, &second]).await;
    assert_eq!(count(&second, "sales").await, 2, "the one after the backup too");
    assert_ne!(sell(&second).await, last, "its number is not given out again");
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&3));
    assert_eq!(status(&main).await.tills.len(), 2);

    // The same backup without a code: alone, and it sells.
    let alone = Device::new();
    let s = alone.start().await;
    let id = found(&alone, &s).await;
    api::recover::recover_here(&s, id, Some(key), None).await.unwrap();
    let s = alone.again(s).await;
    assert_eq!(status(&s).await.part, ShopPart::Alone);
    sell(&s).await;
    let code = api::shop::shop_invite(&main).await.unwrap();
    let e = api::shop::shop_join(&s, net.through(&code.scan))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::SyncRegisterInUse, "{e:?}");
    assert_eq!(status(&s).await.part, ShopPart::Alone);
}

/// Sent away, a till goes on alone and keeps what it has; with a new code it is of the shop again.
/// A till that leaves by itself is gone from the main till's list at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_till_leaves_and_comes_again() {
    let (one, two) = (Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    sell(&second).await;
    in_step(&[&main, &second]).await;

    let of_two = status(&main).await.tills.into_iter().find(|t| !t.itself).unwrap();
    let itself = status(&main).await.tills.into_iter().find(|t| t.itself).unwrap();
    assert_eq!((of_two.code.as_str(), itself.code.as_str()), ("R02", "R01"));
    assert!(of_two.last_seen_at.is_some());
    assert!(api::shop::shop_send_away(&main, itself.device_id).await.is_err());
    let left = api::shop::shop_send_away(&main, of_two.device_id).await.unwrap();
    assert_eq!(left.tills.len(), 1);
    // It hears so when it next needs a token.
    let second = two.on(second).await;
    until("sent away", || async {
        let now = status(&second).await;
        if now.sent_away {
            Ok(())
        } else {
            Err(format!("{now:?}"))
        }
    })
    .await;
    sell(&second).await;
    let code = api::shop::shop_invite(&main).await.unwrap();
    let there = api::shop::shop_join(&second, net.through(&code.scan))
        .await
        .unwrap();
    assert!(there.again && there.register_code == "R02");
    let second = two.again(second).await;
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&2));

    // Goods come back where they were sold; the message says where that is.
    let theirs = sell(&main).await;
    let e = api::sale::return_find(&second, theirs).await.unwrap_err();
    assert_eq!(e.details.unwrap().value.as_deref(), Some("R01"));
    let e = api::sale::return_find(&second, "R77-000001".into())
        .await
        .unwrap_err();
    assert_eq!(e.details, None, "there is no such till");

    api::shop::shop_leave(&second).await.unwrap();
    let second = two.again(second).await;
    assert_eq!(status(&second).await.part, ShopPart::Alone);
    assert_eq!(status(&main).await.tills.len(), 1);
    // It has the shop's goods from elsewhere, so it cannot take the main till's place.
    let e = api::shop::shop_make_main(&second).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationFailed, "{e:?}");

    // Nor can someone with products of their own join, or one with a used code.
    let own = Device::new();
    let s = own.start().await;
    shop(&s, "Another").await;
    goods(&s, "Soap").await;
    let code = api::shop::shop_invite(&main).await.unwrap();
    let e = api::shop::shop_join(&s, net.through(&code.scan))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::SyncJoinNotAllowed, "{e:?}");
    let e = api::shop::shop_join(&s, net.through(&code.scan))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthCredentialsInvalid, "{e:?}");
    assert_eq!(status(&main).await.tills.len(), 1);

    // The main till closes its door, and opens it again with everything it had.
    api::shop::shop_leave(&main).await.unwrap();
    let main = one.again(main).await;
    assert_eq!(status(&main).await.part, ShopPart::Alone);
    sell(&main).await;
    api::shop::shop_make_main(&main).await.unwrap();
    let main = one.again(main).await;
    in_step(&[&main]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&2));
    assert_eq!(counted(&main).await.get("R01"), Some(&2));
}

/// The owner goes back to older backups at odd moments. What the tills share is never mixed with what does
/// not go with it, and a till that cannot be let in says that it has to join again.
#[tokio::test(flavor = "multi_thread")]
async fn older_backups_and_what_the_tills_share_do_not_mix() {
    let (one, two) = (Device::new(), Device::new());
    let s = one.start().await;
    shop_that_sells(&s).await;
    sell(&s).await;
    let made = async |s: &AppServices| api::backup::backup_now(s).await.unwrap().id;
    let before_it_was = made(&s).await;
    api::shop::shop_make_main(&s).await.unwrap();
    let main = one.again(s).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let second = joined(&two, &main, &net).await;
    sell(&main).await;
    sell(&second).await;
    in_step(&[&main, &second]).await;
    let as_main = made(&main).await;
    let as_joined = made(&second).await;
    sell(&main).await;
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R01"), Some(&3));

    // Back to a backup while it is the main till: the later sale comes back from what the tills share.
    let main = put_back(&one, main, &as_main).await;
    net.leads_to(&main).await;
    in_step(&[&main, &second]).await;
    assert_eq!(
        (status(&main).await.part, count(&main, "sales").await),
        (ShopPart::Main, 3)
    );

    // Back to it after it was alone for a while and sold: only what is in the backup.
    api::shop::shop_leave(&main).await.unwrap();
    let main = one.again(main).await;
    sell(&main).await;
    let main = put_back(&one, main, &as_main).await;
    let now = status(&main).await;
    assert_eq!((now.part, now.problem), (ShopPart::Main, None));
    sell(&main).await;
    net.leads_to(&main).await;
    in_step(&[&main, &second]).await;
    let each = [("R01", 3), ("R02", 1)].map(|(c, n)| (c.to_owned(), n));
    assert_eq!(counted(&main).await, BTreeMap::from(each.clone()));

    // Back to one from before there were several, and the main till once more.
    api::shop::shop_leave(&main).await.unwrap();
    let main = one.again(main).await;
    let main = put_back(&one, main, &before_it_was).await;
    assert_eq!(status(&main).await.part, ShopPart::Alone);
    sell(&main).await;
    api::shop::shop_make_main(&main).await.unwrap();
    let main = one.again(main).await;
    in_step(&[&main]).await;
    assert_eq!(counted(&main).await, BTreeMap::from([("R01".to_owned(), 2)]));
    // The other one kept everything, and brings it along with a new code.
    net.leads_to(&main).await;
    let code = api::shop::shop_invite(&main).await.unwrap();
    let there = api::shop::shop_join(&second, net.through(&code.scan))
        .await
        .unwrap();
    assert!(there.again);
    let second = two.again(second).await;
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&1));

    // A till that left goes back to when it was in: it says that it has to join again, and sells.
    api::shop::shop_leave(&second).await.unwrap();
    let second = two.again(second).await;
    let second = put_back(&two, second, &as_joined).await;
    let now = status(&second).await;
    assert_eq!((now.part, now.sent_away), (ShopPart::Joined, true));
    sell(&second).await;
}

/// This till goes back to one of its backups, as its owner asks for.
async fn put_back(d: &Device, s: AppServices, backup: &str) -> AppServices {
    api::backup::backup_restore(&s, backup.to_owned(), true, None)
        .await
        .unwrap();
    d.again(s).await
}

/// The power went while the shared files were made: there is room for them and nothing in them. They are
/// made anew.
#[tokio::test(flavor = "multi_thread")]
async fn shared_files_that_were_never_written_are_made_anew() {
    let one = Device::new();
    let s = one.start().await;
    shop_that_sells(&s).await;
    let folder = one.dir.path().join("shop");
    let only_room = || {
        std::fs::create_dir_all(&folder).unwrap();
        for file in ["main-till.sqlite", "directory.sqlite"] {
            std::fs::write(folder.join(file), [0_u8; 4096]).unwrap();
        }
    };
    only_room();
    let s = one.on(s).await;
    api::shop::shop_make_main(&s).await.unwrap();
    let main = one.again(s).await;
    let now = status(&main).await;
    assert_eq!((now.part, now.problem), (ShopPart::Main, None));
}

/// A shop that was set up but never used joins as an empty device does. With a new recovery key at the
/// main till, what the tills share opens with that one, and not with the old.
#[tokio::test(flavor = "multi_thread")]
async fn an_unused_shop_joins_and_the_owners_new_key_is_for_all_of_it() {
    let (one, two) = (Device::new(), Device::new());
    let main = main_till(&one).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let s = two.start().await;
    shop(&s, "Tried it").await;
    let code = api::shop::shop_invite(&main).await.unwrap();
    api::shop::shop_join(&s, net.through(&code.scan)).await.unwrap();
    let second = two.again(s).await;
    assert_eq!(
        texts(&second, "SELECT name FROM businesses").await,
        ["Nuwan Stores"]
    );
    in_step(&[&main, &second]).await;

    let shared = one.dir.path().join("shop");
    let old = one.keys.get().await.unwrap().unwrap();
    api::backup::security_recovery_key_change(&main, PIN.into())
        .await
        .unwrap();
    let main = one.again(main).await;
    let new = one.keys.get().await.unwrap().unwrap();
    assert!(old != new);
    let mut files = 0;
    for f in std::fs::read_dir(&shared).unwrap() {
        let f = f.unwrap().path();
        if f.extension().is_some_and(|x| x == "sqlite") {
            files += 1;
            assert!(pos_local_db::crypto::key_opens(&f, &new).await, "{f:?}");
            assert!(!pos_local_db::crypto::key_opens(&f, &old).await, "{f:?}");
        }
    }
    assert_eq!(files, 3);
    net.leads_to(&main).await;
    sell(&second).await;
    in_step(&[&main, &second]).await;
    assert_eq!(counted(&main).await.get("R02"), Some(&1));
}

/// Keychains that are files: as durable as the system's, and there for the next process.
struct Files(PathBuf);

impl Files {
    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(name)).ok()
    }

    fn write(&self, name: &str, text: Option<&str>) {
        std::fs::create_dir_all(&self.0).unwrap();
        let at = self.0.join(name);
        match text {
            Some(text) => {
                let new = self.0.join(format!("{name}.new"));
                std::fs::write(&new, text).unwrap();
                std::fs::rename(&new, &at).unwrap();
            }
            None => drop(std::fs::remove_file(at)),
        }
    }
}

#[async_trait::async_trait]
impl DbKeyStore for Files {
    async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String> {
        let kept = Files::read(self, &format!("{slot:?}"));
        kept.map(|k| DbKey::from_recovery_key(&k).map_err(|e| e.to_string()))
            .transpose()
    }
    async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String> {
        let text = key.map(DbKey::stored);
        Files::write(self, &format!("{slot:?}"), text.as_deref());
        Ok(())
    }
}

#[async_trait::async_trait]
impl CredentialStore for Files {
    async fn get_refresh_token(&self) -> Result<Option<Secret<String>>, LinkError> {
        Ok(Files::read(self, "pass").map(Secret::new))
    }
    async fn set_refresh_token(&self, token: Secret<String>) -> Result<(), LinkError> {
        Files::write(self, "pass", Some(token.expose()));
        Ok(())
    }
    async fn clear(&self) -> Result<(), LinkError> {
        Files::write(self, "pass", None);
        Ok(())
    }
}

async fn start_in(dir: &Path) -> AppServices {
    let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
    let kept = Arc::new(Files(dir.join("keychain")));
    let till = dir.join("till");
    AppServices::start_in(&till, None, hasher, kept.clone(), None, kept, true).await
}

/// Killed at any moment while it joins, or while it becomes the main till, a till is afterwards what
/// it was or what it was to be, opens, and sells. The process that is killed is this test once more.
#[test]
fn a_till_that_is_killed_on_its_way_into_the_shop_is_the_one_or_the_other() {
    const ME: &str = "a_till_that_is_killed_on_its_way_into_the_shop_is_the_one_or_the_other";
    let rt = tokio::runtime::Runtime::new().unwrap();
    if let Some(dir) = std::env::var_os("GOES_INTO_THE_SHOP_IN") {
        rt.block_on(async {
            let s = start_in(Path::new(&dir)).await;
            println!("ready");
            match std::env::var("WITH_THE_CODE") {
                Ok(code) => drop(api::shop::shop_join(&s, code).await.unwrap()),
                Err(_) => {
                    sign_in(&s).await;
                    api::shop::shop_make_main(&s).await.unwrap();
                }
            }
            closed(s).await;
            // The app starts again by itself.
            let s = start_in(Path::new(&dir)).await;
            std::future::pending::<()>().await;
            drop(s);
        });
    }
    let of = |name: &str, usual: u64| std::env::var(name).map_or(usual, |n| n.parse().unwrap());
    // The shared files are made in the first tenth of a second: `SHOP_KILLED_WITHIN=100` looks there.
    let (kills, longest) = (of("SHOP_KILLS", 8), of("SHOP_KILLED_WITHIN", 900));
    // Runs this program until it is ready, and a moment more.
    let killed = |dir: &Path, code: Option<&str>, n: u64, longest: u64| {
        use std::io::BufRead;
        let mut one = std::process::Command::new(std::env::current_exe().unwrap());
        one.args([ME, "--exact", "--nocapture"])
            .env("GOES_INTO_THE_SHOP_IN", dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        if let Some(code) = code {
            one.env("WITH_THE_CODE", code);
        }
        let mut till = one.spawn().unwrap();
        let said = std::io::BufReader::new(till.stdout.take().unwrap());
        let ready = said.lines().map_while(Result::ok).any(|l| l.ends_with("ready"));
        assert!(ready);
        std::thread::sleep(Duration::from_millis(longest * n / kills));
        till.kill().unwrap();
        till.wait().unwrap();
    };
    let (mut before, mut after) = (0, 0);
    for n in 0..kills {
        let dir = tempfile::tempdir().unwrap();
        rt.block_on(async {
            let s = start_in(dir.path()).await;
            shop(&s, "Nuwan Stores").await;
            goods(&s, "Ceylon Tea").await;
            closed(s).await;
        });
        killed(dir.path(), None, n, longest);
        rt.block_on(async {
            let s = start_in(dir.path()).await;
            sign_in(&s).await;
            let now = status(&s).await;
            assert_eq!(now.problem, None);
            if now.part == ShopPart::Main {
                after += 1;
                in_step(&[&s]).await;
            } else {
                before += 1;
                assert_eq!(now.part, ShopPart::Alone);
                assert_eq!(
                    texts(&s, "SELECT link_state FROM sync_state").await,
                    Vec::<String>::new()
                );
            }
            sell(&s).await;
            closed(s).await;
        });
    }
    println!("becoming the main till: {before} before, {after} after");
    assert!(before > 0 && (after > 0 || longest < 900));

    let one = Device::new();
    let (main, net) = rt.block_on(async {
        let main = main_till(&one).await;
        let net = Network::new().await;
        net.leads_to(&main).await;
        (main, net)
    });
    let (mut before, mut after) = (0, 0);
    for n in 0..kills {
        let dir = tempfile::tempdir().unwrap();
        let code = rt.block_on(api::shop::shop_invite(&main)).unwrap();
        killed(dir.path(), Some(&net.through(&code.scan)), n, longest * 4 / 3);
        rt.block_on(async {
            let s = start_in(dir.path()).await;
            let s = if count(&s, "businesses").await == 0 {
                before += 1;
                // As if nothing had been: with a new code it joins.
                let code = api::shop::shop_invite(&main).await.unwrap();
                api::shop::shop_join(&s, net.through(&code.scan)).await.unwrap();
                closed(s).await;
                start_in(dir.path()).await
            } else {
                after += 1;
                s
            };
            sign_in(&s).await;
            assert_eq!(status(&s).await.part, ShopPart::Joined);
            sell(&s).await;
            in_step(&[&main, &s]).await;
            closed(s).await;
        });
    }
    println!("joining: {before} before, {after} after");
    assert!(before > 0 && (after > 0 || longest < 900));
}

/// Three hundred sales of four items on this till, one after another: how long an item took, and how
/// long paying did, as a rule and for 95 of 100.
async fn measured(what: &str, s: &AppServices) -> [Duration; 4] {
    let item = texts(
        s,
        "SELECT v.variant_id FROM product_variants v JOIN products p USING (product_id) WHERE p.name = 'Ceylon Tea'",
    )
    .await
    .remove(0);
    let (mut items, mut sales) = (Vec::new(), Vec::new());
    for _ in 0..300 {
        for _ in 0..4 {
            let since = Instant::now();
            api::sale::cart_add_variant(s, item.parse().unwrap(), None, AddViaDto::Search)
                .await
                .unwrap();
            items.push(since.elapsed());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let since = Instant::now();
        sell(s).await;
        sales.push(since.elapsed());
    }
    items.sort_unstable();
    sales.sort_unstable();
    let of = |all: &[Duration]| (all[all.len() / 2], all[all.len() * 95 / 100]);
    let ((a, b), (c, d)) = (of(&items), of(&sales));
    println!("{what}: an item {a:.1?}, {b:.1?} for 95 of 100; its sale {c:.1?}, {d:.1?}");
    [a, b, c, d]
}

/// How long an item and a cash sale take on a till by itself, on a main till, and there while three
/// others sell. Run with `--release -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "bench"]
async fn bench_selling_on_the_main_till_while_the_others_send() {
    let one = Device::new();
    let s = one.start().await;
    shop_that_sells(&s).await;
    measured("warm-up", &s).await;
    measured("a till by itself", &s).await;
    api::shop::shop_make_main(&s).await.unwrap();
    let main = one.again(s).await;
    let net = Network::new().await;
    net.leads_to(&main).await;
    let devices = [Device::new(), Device::new(), Device::new()];
    let mut others = Vec::new();
    for d in &devices {
        others.push(joined(d, &main, &net).await);
    }
    in_step(&[&main]).await;
    measured("the main till", &main).await;
    // Each of the others, on this same computer, sells once a second, then ten times.
    for pause in [1000, 100] {
        let (done, sold) = (AtomicBool::new(false), AtomicUsize::new(0));
        let selling = async |s: &AppServices| {
            while !done.load(Ordering::Relaxed) {
                sell(s).await;
                sold.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(pause)).await;
            }
        };
        let busy = async {
            measured(&format!("while three others sell every {pause} ms"), &main).await;
            done.store(true, Ordering::Relaxed);
        };
        tokio::join!(
            busy,
            selling(&others[0]),
            selling(&others[1]),
            selling(&others[2])
        );
        println!("{} sales came in meanwhile", sold.load(Ordering::Relaxed));
    }
}
