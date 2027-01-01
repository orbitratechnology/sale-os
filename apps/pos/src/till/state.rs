//! What the whole till shares: the services, who is signed in, which screen is open.
//! Signals are private; screens read through methods and change state through actions.

use super::errors::describe;
use super::notices::Notices;
use super::shop::{Profile, profile};
use crate::clock;
use nsh_core::prelude::*;
use pos_domain::access::Role;
use pos_domain::catalog::Unit;
use pos_domain::payment_qr::ShopCode;
use pos_domain::staff::StaffCard;
use pos_domain::{ApprovalId, ApprovalScope, ErrorCode, Money, ProductId, VariantId};
use pos_domain::{Currency, CurrencyCode};
use pos_runtime::dto::{BootstrapState, BrandDto, PreferencesDto, SessionDto, WorkspaceDto};
use pos_runtime::{ApiError, AppServices, BackupNotice, api};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// Where the product editor and the price labels go back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Return {
    Till,
    Products,
    Stock,
    Audit,
}

impl Return {
    pub fn screen(self) -> Screen {
        match self {
            Return::Till => Screen::Till,
            Return::Products => Screen::Products,
            Return::Stock => Screen::Stock,
            Return::Audit => Screen::Audit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Till,
    Products,
    Categories,
    Deals,
    Import,
    /// Price labels, for these goods to begin with: how many of each.
    Labels {
        of: Vec<(VariantId, u32)>,
        back: Return,
    },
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
    /// Where back goes from here.
    fn above(&self) -> Option<Screen> {
        match self {
            Screen::Till => None,
            Screen::Categories | Screen::Deals | Screen::Import => Some(Screen::Products),
            Screen::Conflicts => Some(Screen::Settings { group: None }),
            Screen::Editor { back, .. } | Screen::Labels { back, .. } => Some(back.screen()),
            _ => Some(Screen::Till),
        }
    }

    /// Its name, for the window's title.
    pub fn title(&self) -> String {
        match self {
            Screen::Till => t!("common.till"),
            Screen::Products => t!("common.products"),
            Screen::Categories => t!("common.categories"),
            Screen::Deals => t!("common.deals"),
            Screen::Import => t!("common.import_products"),
            Screen::Labels { .. } => t!("labels.price_labels"),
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

/// Something a manager must allow first.
#[derive(Clone)]
pub struct Waiting {
    pub scope: ApprovalScope,
    id: u64,
    answer: Rc<dyn Fn(Option<ApprovalId>)>,
}

impl PartialEq for Waiting {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

type Hook = Rc<dyn Fn()>;
type Take = Rc<dyn Fn(String)>;
type Check = Rc<dyn Fn() -> bool>;
type Turn = Rc<dyn Fn(&str)>;

#[derive(Clone, Copy)]
pub struct Till {
    services: Stored<Services>,
    /// Lives as long as the window: work that must finish does not end with the screen that
    /// started it.
    owner: Owner,
    stage: Signal<Stage>,
    fault: Signal<Option<ApiError>>,
    /// The data turned out to be damaged while the till runs.
    damaged: Signal<bool>,
    /// Days without a copy of the data outside the till, once they are worth a word.
    without_a_copy: Signal<Option<u32>>,
    workspace: Signal<Option<WorkspaceDto>>,
    leads: Signal<bool>,
    logo: Signal<Option<String>>,
    pictures: Signal<Vec<uuid::Uuid>>,
    session: Signal<Option<SessionDto>>,
    preferences: Signal<PreferencesDto>,
    screen: Signal<Screen>,
    getting_started: Signal<bool>,
    /// Whether the open screen holds changes that are not saved.
    unsaved: Stored<Option<Check>>,
    /// A step back inside the open screen; `false` when it is at its start.
    step: Stored<Option<Check>>,
    /// Turns the page of the settings while they are open.
    turn: Stored<Option<Turn>>,
    /// Where someone wanted to go while there were.
    leaving_for: Signal<Option<Screen>>,
    /// Work that needs a manager's PIN, while the approval dialog asks for it.
    waiting: Signal<Option<Waiting>>,
    asked: Stored<u64>,
    /// The open screen takes scans, and where they go.
    hears: Signal<bool>,
    scans: Stored<Option<Take>>,
    /// Who asks for a staff card now; the last that asked is over the others.
    cards: Stored<Vec<Take>>,
    /// What screens left for the next time they open.
    memory: Stored<HashMap<TypeId, Box<dyn Any>>>,
    /// What the till does when another screen opens over it, and when it is back.
    left: Stored<Option<Hook>>,
    /// When someone last used the till, for the lock.
    used: Stored<Instant>,
    returned: Stored<Option<Hook>>,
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
            damaged: signal(false),
            without_a_copy: signal(None),
            workspace: signal(None),
            leads: signal(false),
            logo: signal(None),
            pictures: signal(Vec::new()),
            session: signal(None),
            preferences: signal(PreferencesDto {
                shop_kind: "other".into(),
                scanner_suffix: "Enter".into(),
                scanner_max_key_gap_ms: 35,
                lock_timeout_secs: 0,
                error_sound: true,
                payment_qr: None,
                ask_above_quantity: 100,
                orders: false,
                kitchen: false,
                tables: Vec::new(),
                notes: Vec::new(),
                extras_category: None,
            }),
            screen: signal(Screen::Till),
            getting_started: signal(false),
            unsaved: stored(None),
            step: stored(None),
            turn: stored(None),
            leaving_for: signal(None),
            waiting: signal(None),
            asked: stored(0),
            hears: signal(false),
            scans: stored(None),
            cards: stored(Vec::new()),
            memory: stored(HashMap::new()),
            left: stored(None),
            used: stored(Instant::now()),
            returned: stored(None),
            notices: Notices::new(),
        };
        provide_context(store);
        store.refresh();
        store
    }

    // ---- between screens ----

    /// What the screen that keeps a `T` last left, or a new one.
    pub fn recall<T: Clone + Default + 'static>(self) -> T {
        self.memory
            .with(|m| {
                m.get(&TypeId::of::<T>())
                    .and_then(|v| v.downcast_ref::<T>())
                    .cloned()
            })
            .unwrap_or_default()
    }

    /// Keeps `what` for when its screen opens again, until someone else signs in.
    pub fn remember<T: 'static>(self, what: T) {
        self.memory.with(|m| m.insert(TypeId::of::<T>(), Box::new(what)));
    }

    /// Codes go to `take`, not to the cart, while the component that calls this is there.
    /// While the current owner lives, a card held to any reader goes to `take`.
    pub fn take_cards(self, take: impl Fn(String) + 'static) {
        let take: Take = Rc::new(take);
        self.cards.with(|c| c.push(take.clone()));
        cleanup(move || self.cards.with(|c| c.retain(|c| !Rc::ptr_eq(c, &take))));
    }

    /// Whether someone asked for a card, and so got this one.
    pub fn card(self, raw: &str) -> bool {
        let take = self.cards.with(|c| c.last().cloned());
        if let Some(take) = &take {
            take(raw.to_owned());
        }
        take.is_some()
    }

    /// The same for what was typed over a PIN pad: less than a card is somebody's PIN, typed fast.
    pub fn card_over_a_pad(self, raw: &str) -> bool {
        raw.chars().count() < StaffCard::LEAST || self.card(raw)
    }

    pub fn take_scans(self, take: impl Fn(String) + 'static) {
        let take: Take = Rc::new(take);
        self.scans.with(|s| *s = Some(take.clone()));
        self.hears.set(true);
        cleanup(move || {
            // The next screen may be there already.
            let mine = self.scans.with(|s| s.take_if(|s| Rc::ptr_eq(s, &take)).is_some());
            if mine {
                self.hears.set(false);
            }
        });
    }

    /// Whether the open screen takes scans.
    pub fn hears(self) -> bool {
        self.hears.get()
    }

    /// Gives a code to the screen that takes them; `false` when none does.
    pub fn heard(self, code: &str) -> bool {
        let take = self.scans.with(|s| s.clone());
        take.map(|take| take(code.to_owned())).is_some()
    }

    // ---- reading ----

    pub fn stage(self) -> Stage {
        self.stage.get()
    }

    /// Whether the data is damaged though the till still runs ([`Till::look_after_the_data`]).
    pub fn damaged(self) -> bool {
        self.damaged.get()
    }

    /// Days without a copy of the data outside the till, once they are worth a word.
    pub fn without_a_copy(self) -> Option<u32> {
        self.without_a_copy.get()
    }

    /// Looks now and then whether the check at the start, or a backup since, found damage, and how
    /// long ago a copy left the till.
    pub fn look_after_the_data(self) {
        const EVERY: Duration = Duration::from_secs(20);
        spawn(async move {
            loop {
                let now = self.with_services(AppServices::damaged);
                if now != self.damaged.get_untracked() {
                    self.damaged.set(now);
                }
                let days = match self.with_services(AppServices::backup_notice) {
                    Some(BackupNotice::Old { days }) => Some(days),
                    _ => None,
                };
                if days != self.without_a_copy.get_untracked() {
                    self.without_a_copy.set(days);
                }
                timer(EVERY).await;
            }
        });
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
            timezone: String::new(),
            country_code: String::new(),
            brand: BrandDto {
                colour: "blue".into(),
                greeting: Vec::new(),
                idle: "products".into(),
                has_logo: false,
            },
            mode: "sandbox".into(),
            shop_kind: "other".into(),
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

    /// One of them, without copying all.
    pub fn reads<T>(self, f: impl FnOnce(&PreferencesDto) -> T) -> T {
        self.preferences.with(f)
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
    pub fn money(self, amount: Money) -> String {
        super::money::amount(
            amount,
            self.workspace
                .with(|w| w.as_ref().map_or(2, |w| w.currency_exponent)),
        )
    }

    /// What stands before a price on a label: "Rs.".
    pub fn price_mark(self) -> String {
        self.workspace.with(|w| {
            w.as_ref()
                .map(|w| api::labels::price_mark(&w.currency_code).to_owned())
                .unwrap_or_default()
        })
    }

    /// How many decimals the shop's currency has. It never changes.
    pub fn exponent(self) -> u8 {
        self.workspace
            .with_untracked(|w| w.as_ref().map_or(2, |w| w.currency_exponent))
    }

    /// What a field for an amount of it holds.
    pub fn amounts(self) -> crate::ui::Holds {
        crate::ui::Holds::Amount(self.exponent())
    }

    /// A typed amount.
    pub fn typed_money(self, input: &str) -> Option<Money> {
        super::money::typed_amount(input, self.exponent())
    }

    // ---- actions ----

    /// Opens a screen; asks first when the open one has unsaved changes.
    pub fn go(self, to: Screen) {
        // Another page of the settings that are open: what was typed on this one stays.
        if let Screen::Settings { group: Some(page) } = &to
            && self
                .screen
                .with_untracked(|s| matches!(s, Screen::Settings { .. }))
            && let Some(turn) = self.turn.with(|t| t.clone())
        {
            turn(page);
            return;
        }
        let unsaved = self.unsaved.with(|u| u.clone());
        if unsaved.is_some_and(|unsaved| untracked(|| unsaved())) {
            self.leaving_for.set(Some(to));
        } else {
            self.open(to);
        }
    }

    fn open(self, to: Screen) {
        let (from_till, to_till) = (
            self.screen.with_untracked(|s| *s == Screen::Till),
            to == Screen::Till,
        );
        batch(|| {
            self.screen.set(to);
            let hook = match (from_till, to_till) {
                (true, false) => self.left.with(|h| h.clone()),
                (false, true) => self.returned.with(|h| h.clone()),
                _ => None,
            };
            if let Some(hook) = hook {
                hook();
            }
        });
    }

    /// What the checkout does when another screen opens over it, and when it is back.
    pub fn on_till(self, left: impl Fn() + 'static, returned: impl Fn() + 'static) {
        self.left.with(|h| *h = Some(Rc::new(left)));
        self.returned.with(|h| *h = Some(Rc::new(returned)));
    }

    /// Asks before leaving while `unsaved`, as long as the component that calls this is there.
    pub fn guard(self, unsaved: impl Fn() -> bool + 'static) {
        let check: Check = Rc::new(unsaved);
        self.unsaved.with(|u| *u = Some(check.clone()));
        cleanup(move || {
            self.unsaved.with(|u| {
                u.take_if(|u| Rc::ptr_eq(u, &check));
            });
        });
    }

    /// Escape and the system's back gesture ask `step` first, while the component that calls this
    /// is there. It answers whether it went back.
    pub fn on_back(self, step: impl Fn() -> bool + 'static) {
        let step: Check = Rc::new(step);
        self.step.with(|s| *s = Some(step.clone()));
        cleanup(move || {
            self.step.with(|s| {
                s.take_if(|s| Rc::ptr_eq(s, &step));
            });
        });
    }

    /// How [`Self::go`] turns the page while the component that calls this is there.
    pub fn on_page(self, turn: impl Fn(&str) + 'static) {
        let turn: Turn = Rc::new(turn);
        self.turn.with(|s| *s = Some(turn.clone()));
        cleanup(move || {
            self.turn.with(|s| {
                s.take_if(|s| Rc::ptr_eq(s, &turn));
            });
        });
    }

    /// One step back: inside the screen, then to the one above it, at last to the till.
    pub fn back(self) {
        let step = self.step.with(|s| s.clone());
        if step.is_some_and(|step| untracked(|| step())) {
            return;
        }
        let above = self.screen.with_untracked(Screen::above);
        if let Some(above) = above {
            self.go(above);
        }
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
                self.unsaved.with(|u| *u = None);
                self.open(to);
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
            tracing::error!(error = %e, "an operation stopped");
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

    /// Reads something from the services at once: only what never waits.
    pub fn with_services<T>(self, f: impl FnOnce(&AppServices) -> T) -> T {
        self.services.with(|s| f(&s.0))
    }

    /// Runs `work`, and when a manager must allow it, asks for their PIN and runs it again with
    /// the approval (E05-T06). `done` hears the outcome once; cancelling the question leaves the
    /// refusal ([`ErrorCode::ApprovalRequired`]) as the outcome.
    pub fn approved<T, F>(
        self,
        work: impl Fn(Arc<AppServices>, Option<ApprovalId>) -> F + 'static,
        done: impl Fn(Result<T, ApiError>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        self.attempt(Rc::new(work), Rc::new(done), None);
    }

    fn attempt<T, F, W, D>(self, work: Rc<W>, done: Rc<D>, token: Option<ApprovalId>)
    where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
        W: Fn(Arc<AppServices>, Option<ApprovalId>) -> F + 'static,
        D: Fn(Result<T, ApiError>) + 'static,
    {
        self.start(async move {
            let run = work.clone();
            let outcome = self.ask(move |s| run(s, token)).await;
            let scope = match &outcome {
                Err(e) if e.code == ErrorCode::ApprovalRequired => {
                    e.details.as_ref().and_then(|d| d.scope.clone())
                }
                _ => None,
            };
            let (Some(scope), Err(refusal)) = (scope, &outcome) else {
                done(outcome);
                return;
            };
            let refusal = refusal.clone();
            self.request(scope, move |token| match token {
                Some(token) => self.attempt(work.clone(), done.clone(), Some(token)),
                None => done(Err(refusal.clone())),
            });
        });
    }

    /// Asks a manager to allow `scope`; `answer` hears their approval, or `None` when nobody
    /// gave it.
    pub fn request(self, scope: ApprovalScope, answer: impl Fn(Option<ApprovalId>) + 'static) {
        let id = self.asked.with(|n| {
            *n += 1;
            *n
        });
        self.waiting.set(Some(Waiting {
            scope,
            id,
            answer: Rc::new(answer),
        }));
    }

    /// What the approval dialog asks for.
    pub fn waiting(self) -> Option<Waiting> {
        self.waiting.get()
    }

    /// The approval dialog's outcome.
    pub fn answer(self, token: Option<ApprovalId>) {
        let waiting = self.waiting.get_untracked();
        self.waiting.set(None);
        if let Some(w) = waiting {
            (w.answer)(token);
        }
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

    /// A file for support: the till's state and logs, without business records or secrets.
    pub fn save_diagnostics(self) {
        self.start(async move {
            match self
                .ask(|s| async move { api::diagnostics::diagnostics_export(&s).await })
                .await
            {
                Ok(Some(file)) => self
                    .notices
                    .done(t!("checkout.diagnostics_saved_to_path", path = file.path)),
                Ok(None) => {}
                Err(e) => self.report(&e),
            }
        });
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
            if let Some(w) = &state.workspace {
                clock::keep_to(&w.timezone);
                crate::ui::phones_of(&w.country_code);
                crate::brand::show(&w.brand.colour);
            }
            self.workspace.set(state.workspace);
            self.leads.set(self.with_services(AppServices::leads));
            if !ready {
                self.stage.set(Stage::Setup);
                return;
            }
            match state.session {
                Some(session) => self.signed_in(session),
                None => self.signed_out(),
            }
            self.read_pictures();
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
            self.unsaved.with(|u| *u = None);
            self.leaving_for.set(None);
            self.waiting.set(None);
            self.left.with(|h| *h = None);
            self.returned.with(|h| *h = None);
            self.memory.with(HashMap::clear);
            self.screen.set(Screen::Till);
            self.stage.set(Stage::SignIn);
        });
    }

    /// The shop's payment QR code, once it was read and is for the shop's currency.
    pub fn payment_code(self) -> Option<(ShopCode, Currency)> {
        let w = self.workspace();
        let currency = Currency::new(CurrencyCode::new(&w.currency_code).ok()?, w.currency_exponent).ok()?;
        let text = self.preferences.with(|p| p.payment_qr.clone())?;
        Some((ShopCode::parse(&text, currency).ok()?, currency))
    }

    /// The shop's logo, as a picture's address.
    pub fn logo(self) -> Option<String> {
        self.logo.get()
    }

    /// The shop's own pictures for its customer's screen.
    pub fn pictures(self) -> Vec<uuid::Uuid> {
        self.pictures.get()
    }

    /// How the shop presents itself was changed.
    pub fn read_brand(self) {
        self.start(async move {
            let state = self
                .ask(|s| async move { api::app::app_bootstrap_state(&s).await })
                .await;
            if let Ok(w) = state.map(|s| s.workspace)
                && let Some(w) = w
            {
                crate::brand::show(&w.brand.colour);
                self.workspace.set(Some(w));
            }
            self.read_pictures();
        });
    }

    fn read_pictures(self) {
        self.start(async move {
            let logo = self
                .ask(|s| async move { api::config::business_logo_get(&s).await })
                .await;
            self.logo.set(logo.unwrap_or_default());
            let pictures = self
                .ask(|s| async move { api::display_pictures_list(&s).await })
                .await;
            self.pictures.set(pictures.unwrap_or_default());
        });
    }

    /// "450.00 / kg": what is weighed or measured has no price of its own.
    pub fn price_of(self, price: Money, unit: Unit) -> String {
        match unit {
            Unit::Ea | Unit::Box | Unit::Pack => self.money(price),
            _ => format!("{} / {}", self.money(price), unit.code()),
        }
    }

    /// What suits this kind of shop.
    pub fn shop(self) -> Profile {
        self.reads(|p| profile(&p.shop_kind))
    }

    /// The other tills of the shop send their sales to this one.
    pub fn leads(self) -> bool {
        self.leads.get()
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

    /// Someone uses the till: the time to its lock starts again.
    pub fn used(self) {
        self.used.with(|at| *at = Instant::now());
    }

    pub fn unused_for(self) -> Duration {
        self.used.with(|at| at.elapsed())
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
