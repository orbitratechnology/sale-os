//! What the whole till shares: the services, who is signed in, which screen is open.
//! Signals are private; screens read through methods and change state through actions.

use super::errors::describe;
use super::notices::Notices;
use nsh_core::prelude::*;
use pos_domain::access::Role;
use pos_domain::{ApprovalId, ErrorCode, ProductId};
use pos_runtime::dto::{BootstrapState, PreferencesDto, SessionDto, WorkspaceDto};
use pos_runtime::{ApiError, AppServices, api};
use std::future::Future;
use std::sync::Arc;

/// The services as a component's prop: equal when they are the same ones.
#[derive(Clone)]
pub struct Services(pub Arc<AppServices>);

impl PartialEq for Services {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Services")
    }
}

/// What a person sees before the till is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Starting,
    /// The database cannot be used; [`Till::fault`] says why.
    Broken,
    Setup,
    SignIn,
    Open,
}

/// Where the product editor goes back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Return {
    Till,
    Products,
    Audit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Till,
    Products,
    Categories,
    Import,
    Editor {
        /// `None`: a new product.
        product: Option<ProductId>,
        barcode: Option<String>,
        /// A manager let a cashier create this product.
        approval: Option<ApprovalId>,
        back: Return,
    },
    Returns {
        receipt: Option<String>,
    },
    Sales,
    Drawer,
    Stock,
    Reports,
    Audit,
    Settings {
        group: Option<String>,
    },
    Conflicts,
}

impl Screen {
    /// Its name, for the window's title.
    pub fn title(&self) -> String {
        match self {
            Screen::Till => t!("common.till"),
            Screen::Products => t!("common.products"),
            Screen::Categories => t!("common.categories"),
            Screen::Import => t!("common.import_products"),
            Screen::Editor { .. } => t!("common.product"),
            Screen::Returns { .. } => t!("common.returns"),
            Screen::Sales => t!("common.sales"),
            Screen::Drawer => t!("common.cash_drawer"),
            Screen::Stock => t!("common.stock"),
            Screen::Reports => t!("common.reports"),
            Screen::Audit => t!("common.audit_log"),
            Screen::Settings { .. } => t!("common.settings"),
            Screen::Conflicts => t!("app.sync_conflicts"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Till {
    services: Stored<Services>,
    /// Lives as long as the window: work that must finish does not end with the screen that
    /// started it.
    owner: Owner,
    stage: Signal<Stage>,
    fault: Signal<Option<ApiError>>,
    workspace: Signal<Option<WorkspaceDto>>,
    session: Signal<Option<SessionDto>>,
    preferences: Signal<PreferencesDto>,
    screen: Signal<Screen>,
    getting_started: Signal<bool>,
    /// The open screen holds changes that are not saved.
    unsaved: Signal<bool>,
    /// Where someone wanted to go while there were.
    leaving_for: Signal<Option<Screen>>,
    pub notices: Notices,
}

impl std::fmt::Debug for Till {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Till")
    }
}

/// The till's store, from anywhere inside the window.
///
/// # Panics
/// Outside the component that provides it.
pub fn till() -> Till {
    use_context().unwrap_or_else(|| panic!("no Till above this component"))
}

impl Till {
    /// Provides the store to everything below, and asks where the shop is up to.
    pub fn provide(services: Services) -> Till {
        let store = Till {
            services: stored(services),
            owner: Owner::current(),
            stage: signal(Stage::Starting),
            fault: signal(None),
            workspace: signal(None),
            session: signal(None),
            preferences: signal(PreferencesDto {
                scanner_suffix: "Enter".into(),
                scanner_max_key_gap_ms: 35,
                lock_timeout_secs: 0,
                error_sound: true,
            }),
            screen: signal(Screen::Till),
            getting_started: signal(false),
            unsaved: signal(false),
            leaving_for: signal(None),
            notices: Notices::new(),
        };
        provide_context(store);
        store.refresh();
        store
    }

    // ---- reading ----

    pub fn stage(self) -> Stage {
        self.stage.get()
    }

    pub fn fault(self) -> Option<ApiError> {
        self.fault.get()
    }

    /// The shop. Empty before setup.
    pub fn workspace(self) -> WorkspaceDto {
        self.workspace.get().unwrap_or_else(|| WorkspaceDto {
            business_name: String::new(),
            register_name: String::new(),
            register_code: String::new(),
            currency_code: String::new(),
            currency_exponent: 2,
            mode: "sandbox".into(),
        })
    }

    /// Practice: nothing sold counts.
    pub fn sandbox(self) -> bool {
        self.workspace
            .with(|w| w.as_ref().is_some_and(|w| w.mode == "sandbox"))
    }

    pub fn session(self) -> Option<SessionDto> {
        self.session.get()
    }

    pub fn user_name(self) -> String {
        self.session
            .with(|s| s.as_ref().map(|s| s.display_name.clone()).unwrap_or_default())
    }

    pub fn role(self) -> Role {
        self.session
            .with(|s| s.as_ref().map_or(Role::Cashier, |s| s.role))
    }

    /// Managers and owners. This only hides what the runtime would refuse anyway.
    pub fn manages(self) -> bool {
        self.role() != Role::Cashier
    }

    pub fn owns(self) -> bool {
        self.role() == Role::Owner
    }

    pub fn preferences(self) -> PreferencesDto {
        self.preferences.get()
    }

    pub fn screen(self) -> Screen {
        self.screen.get()
    }

    pub fn at_till(self) -> bool {
        self.screen.with(|s| *s == Screen::Till)
    }

    /// Setup has just finished: the till offers "Getting started" once.
    pub fn getting_started(self) -> bool {
        self.getting_started.get()
    }

    /// An amount in the shop's currency, without its code.
    pub fn money(self, minor: &str) -> String {
        super::money::amount(
            minor,
            self.workspace
                .with(|w| w.as_ref().map_or(2, |w| w.currency_exponent)),
        )
    }

    /// A typed amount in minor units.
    pub fn typed_money(self, input: &str) -> Option<String> {
        let scale = self
            .workspace
            .with_untracked(|w| w.as_ref().map_or(2, |w| w.currency_exponent));
        super::money::scaled(input, usize::from(scale))
    }

    // ---- actions ----

    /// Opens a screen; asks first when the open one has unsaved changes.
    pub fn go(self, to: Screen) {
        if self.unsaved.get_untracked() {
            self.leaving_for.set(Some(to));
        } else {
            self.screen.set(to);
        }
    }

    /// A form says whether it holds changes.
    pub fn set_unsaved(self, unsaved: bool) {
        self.unsaved.set(unsaved);
    }

    pub fn asks_to_leave(self) -> bool {
        self.leaving_for.with(Option::is_some)
    }

    /// The answer to "Leave without saving?".
    pub fn leave(self, yes: bool) {
        batch(|| {
            let to = self.leaving_for.get_untracked();
            self.leaving_for.set(None);
            if let (true, Some(to)) = (yes, to) {
                self.unsaved.set(false);
                self.screen.set(to);
            }
        });
    }

    pub fn seen_getting_started(self) {
        self.getting_started.set(false);
    }

    /// Runs one operation of the runtime off the engine thread. When it says that nobody is
    /// signed in, the till goes back to sign-in.
    pub async fn ask<T, F>(self, work: impl FnOnce(Arc<AppServices>) -> F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        let services = self.services.with(|s| s.0.clone());
        let done = background(work(services)).await.unwrap_or_else(|e| {
            log::error!("an operation stopped: {e}");
            Err(ApiError {
                code: ErrorCode::Internal,
                message: "the operation stopped".into(),
                retryable: true,
                correlation_id: String::new(),
                details: None,
            })
        });
        if let Err(e) = &done
            && e.code == ErrorCode::SessionLocked
        {
            self.signed_out();
        }
        done
    }

    /// Runs `future` until it is done, also when the screen that started it closes.
    pub fn start(self, future: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(future);
        });
    }

    /// Says what went wrong in passing. A form shows its error next to the field instead.
    pub fn report(self, e: &ApiError) {
        if e.code != ErrorCode::SessionLocked {
            self.notices.problem(describe(e));
        }
    }

    /// Reads again where the shop is up to.
    pub fn refresh(self) {
        self.start(async move {
            match self
                .ask(|s| async move { api::app::app_bootstrap_state(&s).await })
                .await
            {
                Ok(state) => self.apply(state),
                Err(e) => batch(|| {
                    self.fault.set(Some(e));
                    self.stage.set(Stage::Broken);
                }),
            }
        });
    }

    fn apply(self, state: BootstrapState) {
        batch(|| {
            let ready = state.setup_complete && state.workspace.is_some();
            self.fault.set(None);
            self.workspace.set(state.workspace);
            if !ready {
                self.stage.set(Stage::Setup);
                return;
            }
            match state.session {
                Some(session) => self.signed_in(session),
                None => self.signed_out(),
            }
        });
    }

    pub fn setup_done(self) {
        self.getting_started.set(true);
        self.refresh();
    }

    /// Someone signed in, or chose the new PIN they were asked for.
    pub fn signed_in(self, session: SessionDto) {
        batch(|| {
            self.stage.set(if session.must_change_pin {
                Stage::SignIn
            } else {
                Stage::Open
            });
            self.session.set(Some(session));
        });
        self.load_preferences();
    }

    /// Back to sign-in. The cart stays in the database for the next person.
    pub fn signed_out(self) {
        batch(|| {
            self.session.set(None);
            self.unsaved.set(false);
            self.leaving_for.set(None);
            self.screen.set(Screen::Till);
            self.stage.set(Stage::SignIn);
        });
    }

    pub fn load_preferences(self) {
        self.start(async move {
            if let Ok(p) = self
                .ask(|s| async move { api::app::app_preferences(&s).await })
                .await
            {
                self.preferences.set(p);
            }
        });
    }

    /// Someone chose to lock the till.
    pub fn sign_out(self) {
        self.start(async move {
            match self.ask(|s| async move { api::app::auth_logout(&s).await }).await {
                Ok(()) => self.signed_out(),
                Err(e) => self.report(&e),
            }
        });
    }

    /// Nobody touched the till for the shop's chosen time.
    pub fn idle(self) {
        self.start(async move {
            match self.ask(|s| async move { api::app::auth_lock(&s).await }).await {
                Ok(()) => self.signed_out(),
                Err(e) => self.report(&e),
            }
        });
    }
}

/// A staff role in the till's language.
pub fn role_name(role: Role) -> String {
    match role {
        Role::Owner => t!("common.owner_2"),
        Role::Manager => t!("common.manager"),
        Role::Cashier => t!("common.cashier_2"),
    }
}
