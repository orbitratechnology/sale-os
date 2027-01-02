//! The real shell on a real database in a temporary folder, without a window. PINs use cheap
//! hashing; everything else is what ships.
#![allow(dead_code)] // Each test file uses its own part.

use nsh_core::element::{AnyValue, Children, NoEvent, PropError, PropSpec, Props, Scope, Slot, TsTypes};
use nsh_core::platform::{Locale, Os};
use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root_with};
use pos_app::till::state::Services;
use pos_domain::Money;
use pos_domain::catalog::{BarcodeQualifier, ProductType, Unit};
use pos_local_db::main_till;
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::dto::{
    BarcodeInputDto, CreateWorkspaceInput, NewStaffInput, ProductInputDto, TaxRateInput, VariantInputDto,
};
use pos_runtime::{AppServices, FileDialog, api};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::sync::oneshot::Receiver;

pub const OWNER_PIN: &str = "1234";
pub const CASHIER_PIN: &str = "5678";

/// The search field, in each language: the till is open.
const ENTRY: &str = "label:/^(Scan, or type a name or code|ස්කෑන් කරන්න, නැත්නම් නමක් හෝ කේතයක් ටයිප් කරන්න|ஸ்கேன் செய்யவும், அல்லது பெயர் அல்லது குறியீட்டைத் தட்டச்சு செய்யவும்)$/";

/// How long a slow computer may take over one step.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

pub struct TestTill {
    pub app: Headless,
    pub services: Arc<AppServices>,
    pub runtime: &'static Runtime,
    pub dir: tempfile::TempDir,
    pub files: Files,
    /// Who holds the services while the till does nothing.
    holders: std::cell::Cell<usize>,
}

/// Stands in for the system's file dialogs: answers with `next`, or cancels.
#[derive(Clone, Default)]
pub struct Files {
    next: Arc<Mutex<Option<PathBuf>>>,
}

impl Files {
    /// The next dialog chooses this file.
    pub fn choose(&self, path: PathBuf) {
        *self.next.lock().unwrap() = Some(path);
    }

    fn answer(&self) -> Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(self.next.lock().unwrap().take()).unwrap();
        rx
    }
}

impl FileDialog for Files {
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

/// The shell's root; its services come from the test.
struct Shop;

#[derive(Clone, PartialEq)]
struct ShopProps(Option<Services>);

impl Props for ShopProps {
    fn spec(_: &mut TsTypes) -> Vec<PropSpec> {
        Vec::new()
    }
    fn initial() -> Self {
        Self(None)
    }
    fn set(&mut self, _: &str, _: Option<AnyValue>) -> Result<bool, PropError> {
        Ok(false)
    }
    fn set_slot(&mut self, _: &str, _: Option<Slot>) -> bool {
        false
    }
    fn set_children(&mut self, _: Children) -> bool {
        false
    }
}

impl nsh_core::element::Component for Shop {
    type Props = ShopProps;
    type Event = NoEvent;

    fn view(props: ShopProps, _: Scope<NoEvent>) -> impl IntoElement {
        pos_app::till::shell::shop(props.0.expect("the test gives the services"))
    }
}

/// A cloud of its own on this computer, with one owner's account.
pub struct Cloud {
    url: String,
    pub email: &'static str,
    pub password: &'static str,
}

impl Cloud {
    async fn start() -> Self {
        let cloud = cloud_api::local::Cloud::in_memory(cloud_api::Config::for_tests()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let app = cloud
            .router()
            .into_make_service_with_connect_info::<std::net::SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let me = Self {
            url: format!("http://{at}"),
            email: "nuwan@example.com",
            password: "correct horse battery",
        };
        me.sign_up(at).await;
        me
    }

    /// The till has no way to make an account: the back office does.
    async fn sign_up(&self, at: std::net::SocketAddr) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let body = format!(r#"{{"email":"{}","password":"{}"}}"#, self.email, self.password);
        let ask = format!(
            "POST /v1/auth/signup HTTP/1.1\r\nHost: {at}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut line = tokio::net::TcpStream::connect(at).await.unwrap();
        line.write_all(ask.as_bytes()).await.unwrap();
        let mut answer = String::new();
        line.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
    }

    async fn till(&self, dir: &std::path::Path) -> AppServices {
        let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
        let credentials = Arc::new(pos_sync_http::MemoryCredentials::default());
        let at = pos_runtime::CloudAt::new(&self.url, credentials).unwrap();
        AppServices::start_on(dir, None, hasher, Arc::new(MemoryDbKey::default()), Some(at)).await
    }
}

/// What a device of a shop with several tills keeps in its keychain.
#[derive(Clone, Default)]
pub struct Keychain {
    pub keys: Arc<MemoryDbKey>,
    pub pass: Arc<pos_sync_http::MemoryCredentials>,
}

/// A till of the shop at work that nobody looks at: only one window with a camera can be open.
pub struct Behind {
    pub services: AppServices,
    runtime: Runtime,
    dir: tempfile::TempDir,
}

impl Behind {
    pub fn start(dir: tempfile::TempDir, chain: &Keychain) -> Self {
        let runtime = Runtime::new().unwrap();
        let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
        let (keys, pass) = (chain.keys.clone(), chain.pass.clone());
        let services = runtime.block_on(async {
            let s = AppServices::start_in(dir.path(), None, hasher, keys, None, pass, true).await;
            let who = api::app::auth_list_users(&s).await.unwrap();
            api::app::auth_login(&s, who[0].user_id, OWNER_PIN.into())
                .await
                .unwrap();
            s
        });
        Self {
            services,
            runtime,
            dir,
        }
    }

    pub fn run<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }

    pub fn gone(self) -> tempfile::TempDir {
        let db = self.services.db.clone().unwrap();
        self.runtime.block_on(db.close());
        self.dir
    }
}

/// The owner's Google Drive or OneDrive, on this computer.
pub struct Drive {
    pub there: drive_stand_in::StandIn,
    permissions: Arc<pos_runtime::drives::MemoryDriveKeys>,
}

impl Drive {
    pub fn new(till: &TestTill, of: drive_stand_in::Of) -> Self {
        let drive = Self {
            there: till.runtime.block_on(drive_stand_in::StandIn::start(of)),
            permissions: Arc::default(),
        };
        drive.known_to(&till.services);
        drive
    }

    /// The till was registered with this company.
    pub fn known_to(&self, till: &AppServices) {
        use pos_runtime::drives::{Addresses, Company, DriveApp};
        let (sign_in, api) = self.there.addresses();
        let (company, secret) = match self.there.of() {
            drive_stand_in::Of::Google => (Company::Google, Some(drive_stand_in::CLIENT_SECRET)),
            drive_stand_in::Of::Microsoft => (Company::Microsoft, None),
        };
        let at = Addresses { sign_in, api };
        let app = DriveApp::new(company, drive_stand_in::CLIENT_ID, secret, Some(at)).unwrap();
        till.use_drives(vec![app], self.permissions.clone());
    }
}

/// How far the shop is when the window opens.
#[derive(Clone, Copy, PartialEq)]
pub enum At {
    FirstRun,
    SignIn,
    Till,
}

impl TestTill {
    pub fn start(at: At) -> Self {
        Self::start_with(at, |_| {})
    }

    pub fn start_with(at: At, configure: impl FnOnce(&mut EngineConfig)) -> Self {
        Self::open(at, false, configure)
    }

    fn open(at: At, goods: bool, configure: impl FnOnce(&mut EngineConfig)) -> Self {
        // Lives as long as the test process: the services keep tasks on it.
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let files = Files::default();
        let services = runtime.block_on(async {
            let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
            let s = AppServices::start_with_hasher(dir.path(), None, hasher)
                .await
                .with_file_dialog(Arc::new(files.clone()));
            if at != At::FirstRun {
                let made = api::app::setup_create_workspace(&s, shop()).await.unwrap();
                api::app::auth_login(&s, made.owner_user_id, OWNER_PIN.into())
                    .await
                    .unwrap();
                if goods {
                    stock(&s).await;
                }
                if at == At::SignIn {
                    let cashier = NewStaffInput {
                        display_name: "Kamala".into(),
                        role: pos_domain::access::Role::Cashier,
                        pin: CASHIER_PIN.into(),
                    };
                    api::app::staff_create(&s, cashier).await.unwrap();
                    api::app::auth_logout(&s).await.unwrap();
                }
            }
            Arc::new(s)
        });
        let mut till = Self::window(runtime, dir, files, services, configure);
        if at == At::Till {
            till.see(ENTRY);
            till.settle();
        }
        till
    }

    /// The same shop after a restart of the window, still signed in.
    pub fn reopened(self) -> Self {
        let mut till = Self::window(self.runtime, self.dir, self.files, self.services, |_| {});
        till.see(ENTRY);
        till.settle();
        till
    }

    /// A till whose encrypted data came to a computer without its key, and the recovery key the
    /// owner wrote down.
    pub fn locked() -> (Self, String) {
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let start = |keys: Arc<MemoryDbKey>| {
            let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
            AppServices::start_with(dir.path(), None, hasher, keys)
        };
        let recovery = runtime.block_on(async {
            let s = start(Arc::new(MemoryDbKey::default())).await;
            let made = api::app::setup_create_workspace(&s, shop()).await.unwrap();
            api::app::auth_login(&s, made.owner_user_id, OWNER_PIN.into())
                .await
                .unwrap();
            api::backup::security_recovery_key(&s).await.unwrap().text
        });
        let services = Arc::new(runtime.block_on(start(Arc::new(MemoryDbKey::default()))));
        let mut till = Self::window(runtime, dir, Files::default(), services, |_| {});
        till.settle();
        (till, recovery)
    }

    /// A till with encrypted data, and what a second start of it needs: the same folder and keychain.
    pub fn keyed(dir: tempfile::TempDir, keys: Arc<MemoryDbKey>) -> Self {
        Self::keyed_with(dir, keys, |_| {})
    }

    pub fn keyed_with(
        dir: tempfile::TempDir,
        keys: Arc<MemoryDbKey>,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        Self::keyed_at(dir, keys, At::SignIn, None, configure)
    }

    /// The same, with its owner signed in already.
    pub fn keyed_owner(
        dir: tempfile::TempDir,
        keys: Arc<MemoryDbKey>,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        Self::keyed_at(dir, keys, At::Till, None, configure)
    }

    /// One that was registered with this drive's company from the start.
    pub fn keyed_beside(
        drive: &Drive,
        dir: tempfile::TempDir,
        keys: Arc<MemoryDbKey>,
        at: At,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        Self::keyed_at(dir, keys, at, Some(drive), configure)
    }

    /// One of several tills, that find each other on this computer alone.
    pub fn of_a_shop(
        dir: tempfile::TempDir,
        chain: &Keychain,
        at: At,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
        let (keys, pass) = (chain.keys.clone(), chain.pass.clone());
        Self::with_services(dir, at, configure, async |dir| {
            AppServices::start_in(dir, None, hasher, keys, None, pass, true).await
        })
    }

    fn keyed_at(
        dir: tempfile::TempDir,
        keys: Arc<MemoryDbKey>,
        at: At,
        drive: Option<&Drive>,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
        Self::with_services(dir, at, configure, async |dir| {
            let s = AppServices::start_with(dir, None, hasher, keys).await;
            if let Some(drive) = drive {
                drive.known_to(&s);
            }
            s
        })
    }

    /// The main till has another address now, as this one would find by itself.
    pub fn moved_to(&self, main: &AppServices) {
        self.run(async {
            let there = main_till::get(main.db.as_ref().unwrap()).await.unwrap().unwrap();
            let here = self.services.db.as_ref().unwrap();
            main_till::moved(here, "127.0.0.1", there.port).await.unwrap();
        });
    }

    fn with_services(
        dir: tempfile::TempDir,
        at: At,
        configure: impl FnOnce(&mut EngineConfig),
        start: impl AsyncFnOnce(&std::path::Path) -> AppServices,
    ) -> Self {
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
        let files = Files::default();
        let services = runtime.block_on(async {
            let s = start(dir.path()).await.with_file_dialog(Arc::new(files.clone()));
            if at == At::Till {
                let who = api::app::auth_list_users(&s).await.unwrap();
                api::app::auth_login(&s, who[0].user_id, OWNER_PIN.into())
                    .await
                    .unwrap();
            }
            s
        });
        let mut till = Self::window(runtime, dir, files, Arc::new(services), configure);
        if at == At::Till {
            // Its keys are heard once it is there.
            till.see(ENTRY);
        }
        till.settle();
        till
    }

    /// Sets the shop up behind the screen, with goods, and signs its owner in.
    pub fn set_up(&self) {
        self.run(async {
            let made = api::app::setup_create_workspace(&self.services, shop())
                .await
                .unwrap();
            api::app::auth_login(&self.services, made.owner_user_id, OWNER_PIN.into())
                .await
                .unwrap();
            stock(&self.services).await;
        });
    }

    /// Ends it as a crash would, and gives its folder.
    pub fn gone(self) -> tempfile::TempDir {
        if let Ok(db) = self.services.db.clone() {
            self.runtime.block_on(db.close());
        }
        self.dir
    }

    /// A till that is linked to a cloud of its own.
    pub fn linked() -> (Self, Cloud) {
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let cloud = runtime.block_on(Cloud::start());
        let services = runtime.block_on(async {
            let s = cloud.till(dir.path()).await;
            let made = api::app::setup_create_workspace(&s, shop()).await.unwrap();
            api::app::auth_login(&s, made.owner_user_id, OWNER_PIN.into())
                .await
                .unwrap();
            stock(&s).await;
            api::sync::sync_link_start(&s, cloud.email.into(), cloud.password.into())
                .await
                .unwrap();
            api::sync::sync_link_complete(&s, api::sync::LinkMode::Create, None, false)
                .await
                .unwrap();
            Arc::new(s)
        });
        let mut till = Self::window(runtime, dir, Files::default(), services, |_| {});
        till.settle();
        (till, cloud)
    }

    /// A new device that has never been set up, with the same cloud to reach.
    pub fn new_device(&self, cloud: &Cloud) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let services = Arc::new(self.run(cloud.till(dir.path())));
        let mut till = Self::window(self.runtime, dir, Files::default(), services, |_| {});
        till.settle();
        till
    }

    fn window(
        runtime: &'static Runtime,
        dir: tempfile::TempDir,
        files: Files,
        services: Arc<AppServices>,
        configure: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        let given = Services(services.clone());
        let root = pos_app::dress(windowed_root_with::<Shop>(move || ShopProps(Some(given.clone()))));
        let mut config = EngineConfig::new(root);
        config.environment.os = Os::Linux;
        config.environment.locale = Locale::parse("en-LK").unwrap();
        config.viewport = Size {
            width: px(1366.0),
            height: px(768.0),
        };
        configure(&mut config);
        let mut app = Headless::start(config).unwrap();
        app.first_render().unwrap();
        Self {
            app,
            services,
            runtime,
            dir,
            files,
            holders: std::cell::Cell::new(usize::MAX),
        }
    }

    /// A till with a small range of goods: tea 4791234567891 at 250.00, mugs (SKU MUG) at
    /// 1,200.00, loose rice (SKU RICE) at 320.00 a kilogram, and rice cakes on the quick grid.
    pub fn stocked(at: At) -> Self {
        Self::stocked_with(at, |_| {})
    }

    pub fn stocked_with(at: At, configure: impl FnOnce(&mut EngineConfig)) -> Self {
        let mut till = Self::open(at, true, configure);
        till.settle();
        till
    }

    /// `n` more goods, with the codes `ITEM0001` and on.
    pub fn more_goods(&self, n: usize) {
        self.run(async {
            for i in 1..=n {
                let (name, code) = (format!("Shelf item {i:04}"), format!("ITEM{i:04}"));
                let goods = product(&self.services, &name, &code, 10_000, Unit::Ea, Some(&code), false);
                let goods = goods.await;
                api::sale::product_create(&self.services, goods).await.unwrap();
            }
        });
    }

    /// [`Self::more_goods`], each with a photo of its own.
    #[allow(dead_code)]
    pub fn more_goods_with_photos(&self, n: usize) {
        self.run(async {
            for i in 1..=n {
                let (name, code) = (format!("Shelf item {i:04}"), format!("ITEM{i:04}"));
                let goods = product(&self.services, &name, &code, 10_000, Unit::Ea, Some(&code), false);
                let made = api::sale::product_create(&self.services, goods.await)
                    .await
                    .unwrap();
                // As busy as a real photo, so that it is as large as one.
                let picture = image::RgbImage::from_fn(320, 320, |x, y| {
                    let grain = (x * 31 + y * 17 + i as u32 * 7) % 23;
                    let shade = (x / 3 + y / 5 + i as u32) % 200 + grain;
                    image::Rgb([shade as u8, (y / 2 + grain) as u8, (220 - shade) as u8])
                });
                let mut bytes = std::io::Cursor::new(Vec::new());
                picture.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
                api::photo::product_photo_set(&self.services, made.product_id, bytes.into_inner())
                    .await
                    .unwrap();
            }
        });
    }

    /// The same goods in a window the size of a phone.
    pub fn on_a_phone() -> Self {
        let mut till = Self::open(At::Till, true, |config| {
            config.viewport = Size {
                width: px(390.0),
                height: px(844.0),
            };
        });
        till.settle();
        till
    }

    /// A scanner that types, which ends a code with Enter.
    ///
    /// The keys come as one burst, faster than the till takes them. Their times are read when the
    /// till gets to them, so what it is still drawing or reading is let finish first.
    pub fn scan(&mut self, code: &str) {
        self.app.wait(std::time::Duration::from_millis(400)).unwrap();
        self.finish();
        let mut keys: Vec<String> = code.chars().map(String::from).collect();
        keys.push("enter".into());
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.app.press_keys(&keys).unwrap();
    }

    /// Lets notices go.
    pub fn calm(&mut self) {
        self.app.wait(std::time::Duration::from_secs(8)).unwrap();
    }

    pub fn sign_in(&mut self, name: &str, pin: &str) {
        self.press(name);
        self.see(&format!("role:group[PIN for {name}]"));
        self.pin(pin);
        self.see(ENTRY);
        self.settle();
    }

    /// Types a PIN and Enter. The pad has the keyboard a moment after it is there: like a person,
    /// this goes on once the first digit shows.
    #[track_caller]
    pub fn pin(&mut self, pin: &str) {
        self.settle();
        let (first, rest) = pin.split_at(1);
        self.typed(first);
        let began = std::time::Instant::now();
        let has = |till: &Self, n: usize| {
            let dots = format!("label:{n} digits entered");
            till.app.screen().count(&dots).unwrap() > 0
        };
        while !has(self, 1) {
            assert!(began.elapsed() < PATIENCE, "the pad takes no digit");
            self.settle();
            if has(self, 0) {
                self.typed(first);
            }
        }
        self.typed(rest);
        self.keys(&["enter"]);
    }

    pub fn cart(&self) -> pos_runtime::dto::CartViewDto {
        self.run(api::sale::cart_current(&self.services)).unwrap()
    }

    /// Runs one operation of the runtime, as another part of the shop would.
    pub fn run<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }

    /// Presses keys one after another, each once the last one's work is done. A person's hand needs
    /// a moment to get to Enter; only a scanner has it at once.
    pub fn keys(&mut self, keys: &[&str]) {
        for key in keys {
            self.finish();
            if *key == "enter" {
                self.app.wait(std::time::Duration::from_millis(160)).unwrap();
            }
            self.app.press_key(key).unwrap();
        }
    }

    /// Lets what was started finish: focus moves, loads, what is being saved.
    pub fn settle(&mut self) {
        self.app.wait(std::time::Duration::from_millis(100)).unwrap();
        self.finish();
    }

    /// Waits for the operations that run: each holds the services until it is done. One that waits
    /// for a person or a terminal is not waited for long.
    fn finish(&mut self) {
        let began = std::time::Instant::now();
        loop {
            let now = Arc::strong_count(&self.services);
            if now <= self.holders.get() {
                return self.holders.set(now);
            }
            if began.elapsed() > std::time::Duration::from_secs(1) {
                return;
            }
            self.app.wait(std::time::Duration::from_millis(20)).unwrap();
        }
    }

    /// Presses the key of each character, as fingers and scanners do.
    pub fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.app.press_key(&c.to_string()).unwrap();
        }
    }

    #[track_caller]
    pub fn see(&mut self, what: &str) {
        if let Err(e) = self.app.wait_for(what) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    /// What comes once the shop's data was replaced. On Windows the till waits up to half a minute for a
    /// virus scanner that holds a file (`pos-local-db`), and the person sees that it goes on.
    #[track_caller]
    pub fn see_restored(&mut self, what: &str) {
        let until = std::time::Duration::from_secs(if cfg!(windows) { 40 } else { 10 });
        if let Err(e) = self.app.wait_for_within(what, until) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    /// Presses `what` as soon as it is there and can be pressed, as a person does.
    #[track_caller]
    pub fn press(&mut self, what: &str) {
        self.when_ready(|app| app.press(what));
    }

    #[track_caller]
    pub fn fill(&mut self, field: &str, text: &str) {
        self.when_ready(|app| app.clear(field));
        self.app.type_text(field, text).unwrap();
    }

    /// Does `act`, again until it can be done: what refused did nothing.
    #[track_caller]
    fn when_ready<T, E: std::fmt::Display>(&mut self, act: impl Fn(&mut Headless) -> Result<T, E>) {
        let began = std::time::Instant::now();
        while let Err(e) = act(&mut self.app) {
            if began.elapsed() > PATIENCE {
                panic!("{e}\non screen: {:#?}", self.app.screen().texts());
            }
            self.settle();
        }
    }

    /// Waits until the shop's data is as `holds` says: what was pressed is saved a moment later.
    #[track_caller]
    pub fn until(&mut self, what: &str, holds: impl Fn(&Self) -> bool) {
        let began = std::time::Instant::now();
        while !holds(self) {
            assert!(
                began.elapsed() < PATIENCE,
                "{what} never happened; on screen: {:#?}",
                self.app.screen().texts()
            );
            self.settle();
        }
    }

    pub fn texts(&self) -> Vec<String> {
        self.app
            .screen()
            .texts()
            .into_iter()
            .map(|t| t.to_string())
            .collect()
    }
}

/// The shop is registered for VAT and has said its number.
pub async fn with_tax_number(s: &AppServices) {
    let shop = api::config::business_profile_get(s).await.unwrap();
    let input = pos_runtime::dto::BusinessProfileInputDto {
        name: shop.name,
        legal_name: shop.legal_name,
        tax_registration_no: Some("104567890".into()),
        address_lines: shop.address_lines,
        phone: shop.phone,
        email: shop.email,
        register_name: shop.register_name,
    };
    api::config::business_profile_update(s, input, shop.business_version, shop.register_version)
        .await
        .unwrap();
}

/// What a product is now, ready to be changed and sent back.
pub fn edited(p: &pos_runtime::dto::ProductDto) -> ProductInputDto {
    ProductInputDto {
        name: p.name.clone(),
        other_name: p.other_name.clone(),
        description: p.description.clone(),
        category_id: p.category_id,
        product_type: p.product_type,
        unit: p.unit,
        tax_category_id: p.tax_category_id,
        quick_select: p.quick_select,
        icon: p.icon,
        colour: p.colour,
        variants: p
            .variants
            .iter()
            .map(|v| VariantInputDto {
                variant_id: Some(v.variant_id),
                sku: v.sku.clone(),
                options: v.options.clone(),
                price: v.price,
                wholesale_price: v.wholesale_price,
                cost: v.cost,
                track_stock: v.track_stock,
                low_stock_threshold: v.low_stock_threshold,
                scan_qty: Some(v.scan_qty),
                shelf: v.shelf.clone(),
                barcodes: v
                    .barcodes
                    .iter()
                    .map(|b| BarcodeInputDto {
                        raw: b.raw.clone(),
                        symbology: Some(b.symbology),
                        qualifier: b.qualifier,
                        pack_qty: Some(b.pack_qty),
                    })
                    .collect(),
            })
            .collect(),
    }
}

async fn stock(s: &AppServices) {
    for (name, sku, price, unit, barcode, quick) in [
        (
            "Ceylon tea 100 g",
            "TEA",
            25_000,
            Unit::Ea,
            Some("4791234567891"),
            false,
        ),
        ("Mug", "MUG", 120_000, Unit::Ea, None, false),
        ("Loose rice", "RICE", 32_000, Unit::Kg, None, false),
        ("Rice cake", "CAKE", 1_500, Unit::Ea, None, true),
    ] {
        let goods = product(s, name, sku, price, unit, barcode, quick).await;
        api::sale::product_create(s, goods).await.unwrap();
    }
}

async fn product(
    s: &AppServices,
    name: &str,
    sku: &str,
    price: i64,
    unit: Unit,
    barcode: Option<&str>,
    quick: bool,
) -> ProductInputDto {
    let taxes = api::sale::tax_list(s).await.unwrap();
    ProductInputDto {
        name: name.into(),
        other_name: None,
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit,
        tax_category_id: taxes[0].tax_category_id,
        quick_select: quick,
        icon: None,
        colour: None,
        variants: vec![VariantInputDto {
            variant_id: None,
            sku: Some(sku.into()),
            options: std::collections::BTreeMap::new(),
            price: Money::from_minor(price),
            wholesale_price: None,
            cost: None,
            track_stock: true,
            low_stock_threshold: None,
            scan_qty: None,
            shelf: None,
            barcodes: barcode
                .map(|raw| BarcodeInputDto {
                    raw: raw.into(),
                    symbology: None,
                    qualifier: BarcodeQualifier::Primary,
                    pack_qty: None,
                })
                .into_iter()
                .collect(),
        }],
    }
}

fn shop() -> CreateWorkspaceInput {
    CreateWorkspaceInput {
        from_setup_file: false,
        business_name: "Nuwan Stores".into(),
        shop_kind: None,
        colour: None,
        legal_name: None,
        address_lines: vec!["12 Galle Road".into(), "Colombo 3".into()],
        phone: Some("011 234 5678".into()),
        email: None,
        country_code: "LK".into(),
        timezone: "Asia/Colombo".into(),
        currency_code: "LKR".into(),
        prices_include_tax: true,
        location_name: "Main".into(),
        register_name: "Till 1".into(),
        owner_name: "Nuwan".into(),
        owner_pin: OWNER_PIN.into(),
        tax_rates: vec![TaxRateInput {
            name: "VAT".into(),
            rate_ppm: 180_000,
        }],
    }
}
