//! The real shell on a real database in a temporary folder, without a window. PINs use cheap
//! hashing; everything else is what ships.
#![allow(dead_code)] // Each test file uses its own part.

use nsh_core::element::{AnyValue, Children, NoEvent, PropError, PropSpec, Props, Scope, Slot, TsTypes};
use nsh_core::platform::{Locale, Os};
use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root_with};
use pos_app::till::state::Services;
use pos_runtime::dto::{CreateWorkspaceInput, NewStaffInput, TaxRateInput};
use pos_runtime::{AppServices, api};
use std::sync::Arc;
use tokio::runtime::Runtime;

pub const OWNER_PIN: &str = "1234";
pub const CASHIER_PIN: &str = "5678";

pub struct TestTill {
    pub app: Headless,
    pub services: Arc<AppServices>,
    pub runtime: &'static Runtime,
    pub dir: tempfile::TempDir,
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
        // Lives as long as the test process: the services keep tasks on it.
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let services = runtime.block_on(async {
            let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
            let s = AppServices::start_with_hasher(dir.path(), None, hasher).await;
            if at != At::FirstRun {
                let made = api::app::setup_create_workspace(&s, shop()).await.unwrap();
                api::app::auth_login(&s, made.owner_user_id, OWNER_PIN.into())
                    .await
                    .unwrap();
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
        }
    }

    /// Runs one operation of the runtime, as another part of the shop would.
    pub fn run<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }

    /// Presses keys one after another.
    pub fn keys(&mut self, keys: &[&str]) {
        for key in keys {
            self.app.press_key(key).unwrap();
        }
    }

    /// Lets what was started finish: focus moves, short loads.
    pub fn settle(&mut self) {
        self.app.wait(std::time::Duration::from_millis(100)).unwrap();
    }

    /// Presses the key of each character, as fingers and scanners do.
    pub fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.app.press_key(&c.to_string()).unwrap();
        }
    }

    pub fn see(&mut self, what: &str) {
        if let Err(e) = self.app.wait_for(what) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    pub fn press(&mut self, what: &str) {
        if let Err(e) = self.app.press(what) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    pub fn fill(&mut self, field: &str, text: &str) {
        self.app.clear(field).unwrap();
        self.app.type_text(field, text).unwrap();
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

fn shop() -> CreateWorkspaceInput {
    CreateWorkspaceInput {
        business_name: "Nuwan Stores".into(),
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
