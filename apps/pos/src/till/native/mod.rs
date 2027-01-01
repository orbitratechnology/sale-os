//! What the system around the window does for the till: its menu, the tray, notifications, the
//! customer's screen, and closing without losing a backup. A platform that lacks one of them goes
//! without; nothing here is the only way to do something.

mod apart;
mod awake;
pub(super) mod customer;
mod menu;
pub mod notify;
mod tray;
pub mod updates;

use super::checkout::cart::Cart;
use super::checkout::order;
use super::state::{Services, Till};
use crate::ui;
use nsh_core::desktop::{QuitMode, QuitRequestOptions, WindowAttributes};
use nsh_core::element::desktop as system;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use pos_domain::{KitchenTicketId, ProductId};
use pos_runtime::api::device::PrinterStatusDto;
use pos_runtime::api::orders::{KitchenDto, KitchenTicketDto};
use pos_runtime::api::sale::WaitingReceiptDto;
use pos_runtime::api::sync::SyncStatusDto;
use pos_runtime::{ApiError, AppServices, api};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

const SYNC: Duration = Duration::from_secs(10);
/// A printer that reports by itself is only asked now and then.
const PRINTER: Duration = Duration::from_secs(15);
const PRINTER_THAT_TELLS: Duration = Duration::from_secs(60);
/// A cook waits for a ticket that did not print.
const KITCHEN: Duration = Duration::from_secs(15);
/// The backup on closing does not keep a till open longer than this.
const PATIENCE: Duration = Duration::from_secs(30);

/// Something this device does or leaves. Kept here, not in the shop's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Choice {
    /// Closing the window leaves the till running, in the tray or the Dock.
    KeepRunning,
    /// The cart on a second screen.
    CustomerScreen,
    /// The screen stays on while someone is signed in, or customers look at theirs.
    StayAwake,
    Tell(notify::Topic),
}

impl Choice {
    fn kept_as(self) -> &'static str {
        match self {
            Choice::KeepRunning => "keep-running",
            Choice::CustomerScreen => "customer-screen",
            Choice::StayAwake => "stay-awake",
            Choice::Tell(topic) => topic.kept_as(),
        }
    }

    pub fn on(self) -> bool {
        match Storage::get_item(self.kept_as()).as_deref() {
            Some("on") => true,
            Some("off") => false,
            _ => match self {
                // As apps do on each system.
                Choice::KeepRunning => os() == Os::MacOs,
                Choice::CustomerScreen => false,
                Choice::StayAwake => true,
                Choice::Tell(_) => true,
            },
        }
    }

    pub fn set(self, on: bool) {
        if let Err(e) = Storage::set_item(self.kept_as(), if on { "on" } else { "off" }) {
            tracing::warn!(error = %e, "a choice was not kept");
        }
    }
}

#[derive(Clone, Copy)]
pub struct Native {
    till: Till,
    services: Stored<Services>,
    /// The till's own window, on a desktop.
    front: Stored<Option<system::WindowRef>>,
    /// How the printer and the cloud are, while someone is signed in.
    pub printer: Signal<Option<PrinterStatusDto>>,
    pub sync: Signal<Option<SyncStatusDto>>,
    /// Receipts that did not reach paper, or nobody knows.
    pub waiting: Signal<Vec<WaitingReceiptDto>>,
    printing: Stored<bool>,
    /// Tickets the kitchen has not got, or nobody knows.
    pub tickets: Signal<Vec<KitchenTicketDto>>,
    /// The name of a scanner that is not answering.
    pub scanner_down: Signal<Option<String>>,
    /// A phone's or tablet's camera, to scan with.
    camera: Signal<bool>,
    /// The customer's screen is open, and what it shows.
    customer: Signal<bool>,
    /// The screen may be kept on.
    awake: Signal<bool>,
    face: Memo<customer::Face>,
    /// The cart, while someone is signed in.
    cart: Signal<Option<Cart>>,
    /// Reports are open in a window of their own.
    reports: Signal<bool>,
    beside: Stored<Option<system::WindowRef>>,
    /// Products known to be low: only a new one is worth a notification.
    low: Stored<Option<HashSet<ProductId>>>,
    /// The app closes as soon as its backup is written.
    closing: Signal<bool>,
}

/// The system around the window, from anywhere inside it.
///
/// # Panics
/// Outside the shop.
pub fn native() -> Native {
    use_context().unwrap_or_else(|| panic!("no Native above this component"))
}

impl Native {
    /// Sets up what lasts as long as the window.
    pub fn provide(till: Till, services: Services) -> Native {
        let cart = signal(None);
        let native = Native {
            till,
            services: stored(services),
            front: stored(None),
            printer: signal(None),
            sync: signal(None),
            waiting: signal(Vec::new()),
            printing: stored(false),
            tickets: signal(Vec::new()),
            scanner_down: signal(None),
            camera: signal(false),
            customer: signal(Choice::CustomerScreen.on()),
            awake: signal(Choice::StayAwake.on()),
            face: computed(move || customer::face(till, cart.get())),
            cart,
            reports: signal(false),
            beside: stored(None),
            low: stored(None),
            closing: signal(false),
        };
        provide_context(native);
        if os().is_desktop() {
            native.live_with_the_system();
            menu::follow(native);
            tray::follow(native);
            updates::look();
        }
        native.stay_awake();
        notify::open_pressed(native);
        spawn(async move { native.camera.set(nsh_scanner::Scanner::available().await) });
        native
    }

    /// Whether there is a camera to scan with.
    pub fn has_camera(self) -> bool {
        self.camera.get()
    }

    fn live_with_the_system(self) {
        let window = system::current_window();
        let mut attributes = WindowAttributes::default();
        attributes.close_on_press = Some(false);
        window.set(attributes);
        window.on_close_press(move |_| {
            if Choice::KeepRunning.on() {
                self.hide();
            } else {
                self.quit();
            }
        });
        self.front.with(|f| *f = Some(window));
        // The window hides or the app quits; the customer's screen alone does not keep it going.
        system::set_quit_mode(QuitMode::LastWindowClosed);
        // Also when the computer shuts down, so that the backup is there first.
        system::set_quit_request_options(QuitRequestOptions::default().system(true));
        system::on_quit_request(move || self.quit());
        // The Dock's icon, or Sale OS started again.
        system::on_reopen(move || self.show());
    }

    /// Starts watching what the shop depends on; ends when the caller's component does.
    pub fn watch(self, cart: Cart) {
        self.watch_printer();
        self.watch_sync();
        self.watch_scanners();
        self.look_for_waiting();
        self.watch_kitchen();
        notify::watch(self, cart);
        spawn(async move { self.cart.set(Some(cart)) });
        cleanup(move || {
            // The next person is not shown what was for this one.
            batch(|| {
                self.printer.try_set(None);
                self.sync.try_set(None);
                self.waiting.try_set(Vec::new());
                self.tickets.try_set(Vec::new());
                self.scanner_down.try_set(None);
                self.reports.try_set(false);
                self.cart.try_set(None);
            });
            close_all_notifications();
        });
    }

    fn watch_printer(self) {
        spawn(async move {
            loop {
                if let Ok(now) = self
                    .till
                    .ask(|s| async move { api::device::printer_status(&s).await })
                    .await
                {
                    self.printer.set(Some(now));
                    self.print_fresh();
                }
                let tells = self
                    .printer
                    .with_untracked(|p| p.as_ref().is_some_and(|p| p.push));
                timer(if tells { PRINTER_THAT_TELLS } else { PRINTER }).await;
            }
        });
        let Some(mut events) = self.till.with_services(AppServices::printer_events) else {
            return;
        };
        spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match events.recv().await {
                    Ok(now) => {
                        self.printer.set(Some(now));
                        self.print_fresh();
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    // ---- receipts that wait ----

    /// Reads which receipts wait.
    pub fn look_for_waiting(self) {
        self.till.start(async move {
            if let Ok(all) = self
                .till
                .ask(|s| async move { api::sale::receipts_waiting(&s).await })
                .await
            {
                self.waiting.set(all);
            }
        });
    }

    /// The printer was asked for a receipt: with `worked`, those before it can follow.
    pub fn printed(self, worked: bool) {
        self.look_for_waiting();
        if worked {
            self.print_fresh();
        }
    }

    /// Prints what waits since a moment ago, unless the printer says it cannot.
    fn print_fresh(self) {
        let can = untracked(|| {
            self.printer
                .with(|p| p.as_ref().is_some_and(|p| p.state != "offline"))
        });
        let any = self.waiting.with_untracked(|w| w.iter().any(|w| w.never_printed));
        if can && any {
            self.print_waiting(true);
        }
    }

    /// Prints what waits, one after another; `fresh`: only what the customer may still wait for.
    pub fn print_waiting(self, fresh: bool) {
        if self.printing.with(|p| std::mem::replace(p, true)) {
            return;
        }
        self.till.start(async move {
            let answer = self
                .till
                .ask(move |s| async move { api::sale::receipts_print_waiting(&s, fresh).await })
                .await;
            self.printing.with(|p| *p = false);
            match answer {
                Ok(0) if fresh => {}
                Ok(0) => self
                    .till
                    .notices
                    .problem(t!("receipts.the_printer_refused_the_receipt_check")),
                Ok(1) => self
                    .till
                    .notices
                    .done(t!("receipts.a_waiting_receipt_was_printed")),
                Ok(n) => self
                    .till
                    .notices
                    .done(t!("receipts.n_waiting_receipts_were_printed", n = n)),
                Err(e) => self.till.report(&e),
            }
            self.look_for_waiting();
        });
    }

    // ---- the kitchen ----

    /// Tickets that wait are tried again until the kitchen has them.
    fn watch_kitchen(self) {
        spawn(async move {
            if let Ok(now) = self
                .till
                .ask(|s| async move { api::orders::kitchen_waiting(&s).await })
                .await
            {
                self.tickets.set(now.waiting);
            }
            loop {
                timer(KITCHEN).await;
                let any = self
                    .tickets
                    .with_untracked(|t| t.iter().any(|t| t.status != "unknown"));
                if !any {
                    continue;
                }
                if let Ok(now) = self
                    .till
                    .ask(|s| async move { api::orders::kitchen_print(&s, true).await })
                    .await
                {
                    if now.printed > 0 {
                        self.till.notices.done(t!("orders.the_kitchen_has_its_tickets"));
                    }
                    self.tickets.set(now.waiting);
                }
            }
        });
    }

    /// Prints what was just written for the kitchen. What does not print is said at once: a cook who
    /// hears nothing does not know that something is missing.
    pub fn tell_kitchen(self) {
        self.till.start(async move {
            let answer = self
                .till
                .ask(|s| async move { api::orders::kitchen_print(&s, true).await })
                .await;
            self.kitchen_answered(answer);
        });
    }

    /// Prints a ticket now, or with `done` says that it is on paper or not needed.
    pub fn settle_ticket(self, id: KitchenTicketId, done: bool) {
        self.till.start(async move {
            let answer = self
                .till
                .ask(move |s| async move { api::orders::kitchen_ticket_settle(&s, id, done).await })
                .await;
            self.kitchen_answered(answer);
        });
    }

    fn kitchen_answered(self, answer: Result<KitchenDto, ApiError>) {
        match answer {
            Ok(now) => {
                if let Some(t) = now.trouble.first() {
                    self.till.notices.problem(t!(
                        "orders.station_did_not_print_why",
                        station = t.station.clone(),
                        why = order::failure(&t.why)
                    ));
                }
                self.tickets.set(now.waiting);
            }
            Err(e) => self.till.report(&e),
        }
    }

    /// Scanners on a port or as a USB device; one that types cannot be asked.
    fn watch_scanners(self) {
        let Some((_, mut health)) = self.till.with_services(AppServices::scanner_events) else {
            return;
        };
        spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                if let Ok(all) = self
                    .till
                    .ask(|s| async move { api::device::scanner_status(&s).await })
                    .await
                {
                    let down = all.into_iter().find(|s| s.state == "offline");
                    self.scanner_down.set(down.map(|s| s.name));
                }
                if matches!(health.recv().await, Err(RecvError::Closed)) {
                    break;
                }
            }
        });
    }

    fn watch_sync(self) {
        spawn(async move {
            loop {
                if let Ok(now) = self
                    .till
                    .ask(|s| async move { api::sync::sync_status(&s).await })
                    .await
                {
                    self.sync.set(Some(now));
                }
                timer(SYNC).await;
            }
        });
    }

    // ---- the window ----

    /// Brings the till in front of the other apps.
    pub fn show(self) {
        if let Some(window) = self.front.with(|f| f.clone()) {
            window.show();
            window.focus();
        }
    }

    /// Gives the till the keyboard, unless it is hidden or minimized.
    fn take_the_keys(self) {
        if let Some(window) = self.front.with(|f| f.clone())
            && untracked(|| window.state()).is_some_and(|s| s.visible)
        {
            window.focus();
        }
    }

    fn hide(self) {
        if let Some(window) = self.front.with(|f| f.clone()) {
            window.hide();
        }
    }

    pub fn customer_screen(self) -> bool {
        self.customer.get()
    }

    pub fn stays_awake(self) -> bool {
        self.awake.get()
    }

    pub fn set_awake(self, on: bool) {
        self.awake.set(on);
        Choice::StayAwake.set(on);
    }

    /// Asks the system for what is needed now, each time that changes.
    fn stay_awake(self) {
        let needed = computed(move || {
            let watched = self.till.session().is_some() || (os().is_desktop() && self.customer.get());
            if self.awake.get() && watched {
                awake::Awake::Screen
            } else if os().is_desktop() && self.till.leads() {
                awake::Awake::Computer
            } else {
                awake::Awake::Nothing
            }
        });
        let asked = stored(awake::Awake::Nothing);
        effect(move || {
            let now = needed.get();
            if asked.with(|a| std::mem::replace(a, now)) != now {
                awake::keep(now);
            }
        });
    }

    pub fn show_customer_screen(self, on: bool) {
        self.customer.set(on);
        Choice::CustomerScreen.set(on);
    }

    /// Opens reports beside the till, or brings them to the front.
    pub fn show_reports(self) {
        if self.reports.get_untracked() {
            if let Some(window) = self.beside.with(|b| b.clone()) {
                window.focus();
            }
        } else {
            self.reports.set(true);
        }
        self.till.go(super::state::Screen::Till);
    }

    // ---- closing ----

    /// Writes the backup, then quits (E19-T03). The system gives an app that quits only a moment,
    /// too little for the backup of a large shop.
    pub fn quit(self) {
        if self.closing.get_untracked() {
            return;
        }
        self.closing.set(true);
        // It may be hidden: show why it is still there.
        self.show();
        let services: Arc<AppServices> = self.services.with(|s| s.0.clone());
        self.till.start(async move {
            let backup = async move { tokio::time::timeout(PATIENCE, services.shutdown_backup()).await };
            match background(backup).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => tracing::warn!("closed before the backup was written"),
                Err(e) => tracing::error!(error = %e, "the backup on closing stopped"),
            }
            system::quit();
        });
    }

    /// Says why the app is still there while it writes its backup.
    pub fn farewell(self) -> impl IntoElement {
        when(self.closing, || {
            ui::cover()
                .child(ui::loading().flex_none())
                .child(ui::muted(|| t!("native.backing_up_before_closing")))
        })
    }

    pub fn reports_window(self, touched: impl Fn() + Copy + 'static) -> Option<AnyElement> {
        os().is_desktop()
            .then(|| apart::reports_window(self, touched).into_element())
    }

    pub fn customer_window(self) -> Option<View> {
        os().is_desktop().then(|| customer::window(self))
    }
}

/// A backup because someone asked for one. The runtime allows it to the owner.
pub fn back_up(till: Till) {
    till.start(async move {
        match till
            .ask(|s| async move { api::backup::backup_now(&s).await })
            .await
        {
            Ok(_) => till.notices.done(t!("native.backed_up")),
            Err(e) => till.report(&e),
        }
    });
}
