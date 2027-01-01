//! The cart as the runtime last reported it, what is chosen in it, and everything the checkout
//! can do with it. Totals are the runtime's; nothing is added up here.

use super::beep;
use super::layout::Layout;
use crate::scan::detector::Diagnostic;
use crate::till::money;
use crate::till::native::native;
use crate::till::state::{Till, till};
use crate::ui::{self, Tone};
use nsh_core::prelude::*;
use pos_domain::cart::MOST_ON_A_LINE;
use pos_domain::catalog::Unit;
use pos_domain::{
    ApprovalId, CartId, CartLineId, ErrorCode, IdGenerator, Money, Quantity, SaleId, ScanEventId,
    UuidV7Generator, VariantId,
};
use pos_runtime::api::device::Trouble;
use pos_runtime::api::sale::RecoveredCartDto;
use pos_runtime::dto::{
    AddViaDto, CartLineDto, CartViewDto, CashStateDto, DiscountDto, ReturnLineInputDto, ScanOutcomeDto,
    ScanSourceDto, WeighOutcomeDto, WeighViaDto,
};
use pos_runtime::{ApiError, AppServices, api};
use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

/// What the checkout says until something else happens.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    NotFound { code: String, hint: Option<String> },
    Problem(ApiError),
    Info(String),
}

impl Message {
    /// Its words, and how bad it is.
    pub fn says(&self) -> (Tone, String) {
        match self {
            Self::Info(text) => (Tone::Neutral, text.clone()),
            Self::Problem(e) => (Tone::Danger, crate::till::errors::describe(e)),
            Self::NotFound { code, hint } => {
                let first = format!("{} {code}.", t!("checkout.no_product_with_code"));
                let says = match hint {
                    Some(h) => format!("{first} {}", scan_hint(h)),
                    None => first,
                };
                (Tone::Danger, says)
            }
        }
    }
}

/// An item sold by weight to put on the scale: a new line, or `line` weighed again.
#[derive(Debug, Clone, PartialEq)]
pub struct Weigh {
    pub variant: VariantId,
    pub name: String,
    pub unit: Unit,
    pub via: WeighViaDto,
    pub scan: Option<ScanEventId>,
    pub line: Option<CartLineId>,
}

/// A return whose value pays for new items. Nothing is recorded until the cashier settles.
#[derive(Debug, Clone, PartialEq)]
pub struct Exchange {
    pub sale: SaleId,
    pub receipt_number: String,
    pub lines: Vec<ReturnLineInputDto>,
    pub reason: pos_domain::returns::ReturnReason,
    pub note: Option<String>,
    /// The returned value, as the runtime planned it.
    pub credit: Money,
    /// What comes back, in words: "Tea ×1, Mug ×2".
    pub items: String,
}

/// The dialogs of the checkout. One at a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Quick,
    Layout,
    /// The scanner, the drawer, the printer and the cloud.
    Status,
    /// A discount on a line, or on the whole sale. `ppm`: what was typed already.
    Discount {
        line: Option<CartLineId>,
        ppm: Option<u32>,
    },
    Price(CartLineId),
    /// The product a barcode nobody knows belongs to.
    Belongs(String),
    /// The order of the quick items.
    Arrange,
    /// So many of one thing that somebody should look again.
    Many {
        line: CartLineId,
        quantity: Quantity,
    },
    /// What to do when a device does not work.
    Trouble,
    Weigh(Weigh),
    /// A name for the sale that was just parked.
    NameParked(CartId),
    Parked,
    /// The tables of a restaurant.
    Tables,
    /// Extras and a note for one item.
    Dish(CartLineId),
    /// Some of the bill is paid apart.
    Split,
    Recovered(RecoveredCartDto),
    Clear,
    Void,
    NoSale,
    GettingStarted,
    GoLive,
}

/// A way to pay, as its key names it. The same keys mean other things before payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayWay {
    Cash,
    /// On the terminal where there is one, else recorded by hand.
    Card,
    CardByHand,
    Transfer,
    Qr,
    Other,
}

/// Says why nothing can be added now, if so.
type Hold = Rc<dyn Fn() -> Option<String>>;
/// Opens a way to pay.
type Choose = Rc<dyn Fn(PayWay)>;

/// The cell of a row that is a text field for the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Quantity,
    Discount,
}

/// The window has room for the items, the bill and the sidebar.
pub fn items_fit() -> bool {
    window().width.0 >= 1000.0
}

/// How long a line that was added or changed stays marked.
const FLASH: Duration = Duration::from_millis(450);

#[derive(Clone, Copy)]
struct Applied {
    cart: Option<CartId>,
    revision: u32,
    turn: u64,
}

/// A place in the line of changes to the bill. Each waits for the one asked for before it: on a slow
/// computer they could overtake each other, and "4" typed before a scan would undo the scan.
struct Place {
    before: Option<Before>,
    done: Option<oneshot::Sender<Option<Box<Before>>>>,
}

/// Hears when the change in the place before is done, or was given up: then who that one was waiting
/// for.
struct Before(oneshot::Receiver<Option<Box<Before>>>);

impl Place {
    /// Behind `last`, which is then this one.
    fn behind(last: &mut Option<Before>) -> Self {
        let (done, ends) = oneshot::channel();
        Self {
            before: last.replace(Before(ends)),
            done: Some(done),
        }
    }

    async fn then<T>(mut self, work: impl Future<Output = T>) -> T {
        while let Some(Before(ends)) = &mut self.before {
            self.before = ends.await.ok().flatten().map(|b| *b);
        }
        work.await
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            // Nobody may be behind it.
            let _ = done.send(self.before.take().map(Box::new));
        }
    }
}

/// What a completed sale came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Paid {
    pub total: Money,
    pub change: Money,
    /// The number to call out, where the order is not for a table.
    pub order: Option<u32>,
}

#[derive(Clone, Copy)]
pub struct Cart {
    pub till: Till,
    view: Signal<Option<CartViewDto>>,
    applied: Stored<Applied>,
    turn: Stored<u64>,
    /// Ends when the change that was asked for last is done.
    line: Stored<Option<Before>>,
    chosen: Signal<Option<CartLineId>>,
    flash: Signal<Option<CartLineId>>,
    message: Signal<Option<Message>>,
    asking: Signal<Option<Ask>>,
    editing: Signal<Option<(CartLineId, Field)>>,
    /// What is typed in the cell being edited, and what it began with.
    draft: Signal<String>,
    draft_was: Stored<String>,
    paying: Signal<bool>,
    /// Why nothing can be added while money is taken, if so.
    held_by: Stored<Option<Hold>>,
    /// A sale is done and its change is still on screen.
    paid: Signal<Option<Paid>>,
    exchange: Signal<Option<Exchange>>,
    /// The payment code on screen, and what it is for: the customer's screen shows it too.
    pay_code: Signal<Option<(String, Money)>>,
    parked: Signal<usize>,
    scale: Signal<bool>,
    drawer: Signal<Option<CashStateDto>>,
    /// What was chosen for this device; nothing: what suits the shop.
    layout: Signal<Option<Layout>>,
    /// Counts the times the catalogue may have changed.
    shelf: Signal<u32>,
    /// Counts the times someone asked for the search field.
    find: Signal<u32>,
    found_text: Signal<String>,
    /// Hears the scanner; has the keyboard when nothing else does.
    home: ElementRef,
    /// Chooses a way to pay, while the payment is open.
    pay_with: Stored<Option<Choose>>,
    /// Counts the times someone asked for the completed sale on paper.
    print: Signal<u32>,
    /// One step back inside payment.
    step_back: Stored<Option<Rc<dyn Fn()>>>,
}

impl std::fmt::Debug for Cart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cart")
    }
}

/// The checkout's store, from anywhere in the open till.
///
/// # Panics
/// Outside the component that provides it.
pub fn cart() -> Cart {
    use_context().unwrap_or_else(|| panic!("no Cart above this component"))
}

/// The same cart, not one that holds the same.
impl PartialEq for Cart {
    fn eq(&self, other: &Self) -> bool {
        self.view == other.view
    }
}

impl Cart {
    /// Provides the store to the open till, and loads what the last person left.
    pub fn provide() -> Cart {
        let cart = Cart {
            till: till(),
            view: signal(None),
            applied: stored(Applied {
                cart: None,
                revision: 0,
                turn: 0,
            }),
            turn: stored(0),
            line: stored(None),
            chosen: signal(None),
            flash: signal(None),
            message: signal(None),
            asking: signal(None),
            editing: signal(None),
            draft: signal(String::new()),
            draft_was: stored(String::new()),
            paying: signal(false),
            held_by: stored(None),
            paid: signal(None),
            exchange: signal(None),
            pay_code: signal(None),
            parked: signal(0),
            scale: signal(false),
            drawer: signal(None),
            layout: signal(Layout::kept()),
            shelf: signal(0),
            find: signal(0),
            found_text: signal(String::new()),
            home: element_ref(),
            pay_with: stored(None),
            print: signal(0),
            step_back: stored(None),
        };
        provide_context(cart);
        if untracked(|| cart.till.getting_started() && cart.till.owns()) {
            cart.asking.set(Some(Ask::GettingStarted));
        }
        cart.reload();
        cart.recover();
        // What was open on the till closes with it; what another screen changed is read again.
        cart.till.on_till(
            move || {
                cart.asking.set(None);
                cart.editing.set(None);
                cart.message.set(None);
                cart.paying.set(false);
                cart.paid.set(None);
            },
            move || {
                cart.reload();
                cart.till.load_preferences();
                cart.shelf.update(|n| *n += 1);
            },
        );
        cart
    }

    // ---- reading ----

    pub fn view(self) -> Option<CartViewDto> {
        self.view.get()
    }

    /// Reads a part of the cart without copying all of it. `None` while it loads.
    pub fn read<T>(self, f: impl FnOnce(&CartViewDto) -> T) -> Option<T> {
        self.view.with(|v| v.as_ref().map(f))
    }

    pub fn loaded(self) -> bool {
        self.view.with(Option::is_some)
    }

    pub fn lines(self) -> Vec<CartLineDto> {
        self.read(|c| c.lines.clone()).unwrap_or_default()
    }

    pub fn empty(self) -> bool {
        self.read(|c| c.lines.is_empty()).unwrap_or(true)
    }

    pub fn line(self, id: CartLineId) -> Option<CartLineDto> {
        self.read(|c| c.lines.iter().find(|l| l.line_id == id).cloned())
            .flatten()
    }

    pub fn chosen(self) -> Option<CartLineId> {
        self.chosen.get()
    }

    pub fn chosen_line(self) -> Option<CartLineDto> {
        self.chosen.get().and_then(|id| self.line(id))
    }

    /// The line that changed a moment ago.
    pub fn flashes(self, id: CartLineId) -> bool {
        self.flash.get() == Some(id)
    }

    pub fn message(self) -> Option<Message> {
        self.message.get()
    }

    pub fn asking(self) -> Option<Ask> {
        self.asking.get()
    }

    pub fn editing(self) -> Option<(CartLineId, Field)> {
        self.editing.get()
    }

    pub fn paying(self) -> bool {
        self.paying.get()
    }

    /// A completed sale is on screen; the next scan starts the next sale.
    pub fn done(self) -> bool {
        self.paid.with(Option::is_some)
    }

    fn done_untracked(self) -> bool {
        self.paid.with_untracked(Option::is_some)
    }

    /// What the completed sale on screen came to.
    pub fn paid(self) -> Option<Paid> {
        self.paid.get()
    }

    pub fn exchange(self) -> Option<Exchange> {
        self.exchange.get()
    }

    pub fn parked(self) -> usize {
        self.parked.get()
    }

    pub fn weighs(self) -> bool {
        self.scale.get()
    }

    pub fn drawer(self) -> Option<CashStateDto> {
        self.drawer.get()
    }

    /// Selling needs an open drawer and there is none.
    pub fn needs_drawer(self) -> bool {
        self.drawer
            .with(|d| d.as_ref().is_some_and(|d| d.required && d.session.is_none()))
    }

    /// Changes each time the items beside the bill should be read again.
    pub fn shelf_asked(self) -> u32 {
        self.shelf.get()
    }

    /// Something on the shelf changed, or its order.
    pub fn shelf_changed(self) {
        self.shelf.update(|n| *n += 1);
    }

    /// How the checkout is laid out here.
    pub fn layout(self) -> Layout {
        self.layout
            .get()
            .unwrap_or_else(|| Layout::of_shop(&self.till.preferences().shop_kind))
    }

    /// This device has a layout of its own.
    pub fn own_layout(self) -> bool {
        self.layout.with(Option::is_some)
    }

    /// Nothing: back to what suits the shop.
    pub fn set_layout(self, layout: Option<Layout>) {
        self.layout.set(layout);
        Layout::keep(layout);
    }

    /// The items stand beside the bill now.
    pub fn items_beside(self) -> bool {
        self.layout().items && items_fit()
    }

    /// Shift+F2: shows the items or hides them; in a narrow window it opens them.
    pub fn toggle_items(self) {
        if !untracked(items_fit) {
            self.ask(Ask::Quick);
            return;
        }
        let now = untracked(|| self.layout());
        self.set_layout(Some(Layout {
            items: !now.items,
            ..now
        }));
    }

    /// Changes each time the search field should take the keyboard.
    pub fn find_asked(self) -> u32 {
        self.find.get()
    }

    /// What the search field should hold when it does.
    pub fn take_find_text(self) -> String {
        let text = self.found_text.get_untracked();
        self.found_text.set(String::new());
        text
    }

    /// Whether a discount is above what a cashier gives without a reason.
    pub fn needs_reason(self, ppm: u32) -> bool {
        self.read(|c| ppm > c.discount_limit_ppm).unwrap_or(false)
    }

    // ---- small state ----

    pub fn choose(self, id: CartLineId) {
        self.chosen.set(Some(id));
        if self.editing.get_untracked().is_some_and(|(line, _)| line != id) {
            self.editing.set(None);
        }
        self.say_chosen();
    }

    /// The line above or below the chosen one.
    pub fn move_choice(self, down: bool) {
        let next = untracked(|| {
            self.read(|c| {
                let at = c
                    .lines
                    .iter()
                    .position(|l| Some(l.line_id) == self.chosen.get())?;
                let to = if down { at + 1 } else { at.checked_sub(1)? };
                c.lines.get(to).map(|l| l.line_id)
            })
            .flatten()
        });
        if let Some(id) = next {
            self.choose(id);
        }
    }

    /// The keyboard stays with the till when the choice moves, so a screen reader is told.
    fn say_chosen(self) {
        if let Some(l) = untracked(|| self.chosen_line()) {
            announce_for_accessibility(t!(
                "checkout.selected_name_quantity_qty_total",
                name = l.name,
                qty = money::quantity(l.quantity),
                total = untracked(|| self.till.money(l.total))
            ));
        }
    }

    pub fn ask(self, what: Ask) {
        self.editing.set(None);
        self.asking.set(Some(what));
    }

    pub fn close(self) {
        self.asking.set(None);
        self.rest();
    }

    pub fn say(self, message: Message) {
        let wrong = !matches!(message, Message::Info(_));
        self.message.set(Some(message));
        if wrong && untracked(|| self.till.preferences().error_sound) {
            beep::play();
        }
    }

    pub fn inform(self, text: String) {
        self.say(Message::Info(text));
    }

    pub fn hush(self) {
        self.message.set(None);
    }

    pub fn stop_editing(self) {
        self.editing.set(None);
    }

    pub fn find(self, text: String) {
        self.found_text.set(text);
        self.find.update(|n| *n += 1);
    }

    /// The view that hears the scanner.
    pub fn home(self) -> ElementRef {
        self.home
    }

    /// Gives the keyboard back to the till, so the next scan is heard.
    pub fn rest(self) {
        ui::focus_as_it_appears(self.home);
    }

    /// Escape: one step back, whatever is open.
    pub fn escape(self) {
        if self.paid.with_untracked(Option::is_some) {
            self.next_sale();
        } else if self.paying.get_untracked() {
            if let Some(back) = self.step_back.with(|b| b.clone()) {
                back();
            }
        } else {
            batch(|| {
                self.editing.set(None);
                self.message.set(None);
            });
            self.rest();
        }
    }

    pub fn on_pay_with(self, choose: impl Fn(PayWay) + 'static) {
        self.pay_with.with(|p| *p = Some(Rc::new(choose)));
    }

    /// A key for a way to pay.
    pub fn pay_with(self, way: PayWay) {
        if let Some(choose) = self.pay_with.with(|p| p.clone()) {
            choose(way);
        }
    }

    pub fn print_asked(self) -> u32 {
        self.print.get()
    }

    /// Prints the sale on screen, or while selling the last one.
    pub fn print(self) {
        if self.done_untracked() {
            self.print.update(|n| *n += 1);
        } else if self.paying.get_untracked() {
        } else if untracked(|| self.at_table() && !self.empty()) {
            self.give_bill();
        } else {
            crate::till::receipts::print_last(self.till);
        }
    }

    /// Shows the payment code on the customer's screen, for as long as the caller is there.
    pub fn show_pay_code(self, code: impl Fn() -> Option<(String, Money)> + 'static) {
        effect(move || self.pay_code.set(code()));
        cleanup(move || {
            self.pay_code.try_set(None);
        });
    }

    pub fn pay_code(self) -> Option<(String, Money)> {
        self.pay_code.get()
    }

    pub fn on_step_back(self, back: impl Fn() + 'static) {
        self.step_back.with(|b| *b = Some(Rc::new(back)));
    }

    pub fn pay(self) {
        if untracked(|| !self.empty()) && !self.paying.get_untracked() {
            batch(|| {
                self.editing.set(None);
                self.message.set(None);
                self.paid.set(None);
                self.paying.set(true);
            });
        }
    }

    pub fn back_to_cart(self) {
        self.paying.set(false);
        self.rest();
    }

    /// The sale is recorded: the next cart opens behind its receipt.
    pub fn sold(self, paid: Paid) {
        batch(|| {
            self.exchange.set(None);
            self.paid.set(Some(paid));
        });
        self.reload();
        self.tell_kitchen();
    }

    /// The cashier is done with the receipt.
    pub fn next_sale(self) {
        batch(|| {
            self.paid.set(None);
            self.paying.set(false);
        });
        self.rest();
    }

    pub fn begin_exchange(self, exchange: Exchange) {
        self.exchange.set(Some(exchange));
    }

    pub fn cancel_exchange(self) {
        self.exchange.set(None);
        self.paying.set(false);
    }

    // ---- what the runtime does ----

    fn next_turn(self) -> u64 {
        self.turn.with(|t| {
            *t += 1;
            *t
        })
    }

    /// The place behind whatever was asked for last. Taken when a thing is asked for, not when the
    /// till gets to it.
    fn place(self) -> Place {
        self.line.with(Place::behind)
    }

    /// Answers can come out of order: one counts only when it is newer.
    fn apply(self, view: CartViewDto, turn: u64, touched: Option<CartLineId>) {
        let newer = self.applied.with(|a| {
            let newer = if a.cart == Some(view.cart_id) {
                view.revision >= a.revision
            } else {
                turn > a.turn
            };
            if newer {
                *a = Applied {
                    cart: Some(view.cart_id),
                    revision: view.revision,
                    turn,
                };
            }
            newer
        });
        if !newer {
            return;
        }
        let touched = touched.or_else(|| untracked(|| self.read(|old| changed(old, &view)).flatten()));
        batch(|| {
            let still = |id: &CartLineId| view.lines.iter().any(|l| l.line_id == *id);
            let chosen = touched
                .filter(still)
                .or_else(|| self.chosen.get_untracked().filter(still))
                .or_else(|| view.lines.last().map(|l| l.line_id));
            self.chosen.set(chosen);
            if self
                .editing
                .get_untracked()
                .is_some_and(|(line, _)| !still(&line))
            {
                self.editing.set(None);
            }
            if touched.is_some() {
                self.flash.set(touched);
            }
            self.view.set(Some(view));
        });
        if touched.is_some() {
            set_timeout(FLASH, move || {
                if self.flash.try_get() == Some(touched) {
                    self.flash.try_set(None);
                }
            });
        }
    }

    pub fn failed(self, e: ApiError) {
        match e.code {
            // The till is at sign-in already, or nobody gave the approval.
            ErrorCode::SessionLocked | ErrorCode::ApprovalRequired => return,
            // What is on screen is behind.
            ErrorCode::CartRevisionMismatch => self.refresh(),
            _ => {}
        }
        self.say(Message::Problem(e));
    }

    /// Runs an operation that answers with the cart. `then` hears whether it worked.
    fn change<F>(
        self,
        touched: Option<CartLineId>,
        work: impl Fn(Arc<AppServices>, Option<ApprovalId>) -> F + 'static,
        then: impl Fn(bool) + 'static,
    ) where
        F: Future<Output = Result<CartViewDto, ApiError>> + Send + 'static,
    {
        // Not a signal: the dialog or cell that asked for this is often gone before it is done.
        let turn = Rc::new(Cell::new(0));
        let began = turn.clone();
        let place = Cell::new(Some(self.place()));
        self.till.approved(
            move |s, token| {
                began.set(self.next_turn());
                // With an approval it is asked for anew: others were not kept waiting for a manager.
                let place = place.take().unwrap_or_else(|| self.place());
                place.then(work(s, token))
            },
            move |outcome| match outcome {
                Ok(view) => {
                    self.apply(view, turn.get(), touched);
                    self.hush();
                    then(true);
                }
                Err(e) => {
                    self.failed(e);
                    then(false);
                }
            },
        );
    }

    fn refresh(self) {
        self.change(
            None,
            |s, _| async move { api::sale::cart_current(&s).await },
            |_| (),
        );
    }

    /// Reads everything the checkout shows.
    pub fn reload(self) {
        let turn = self.next_turn();
        self.till.start(async move {
            match self
                .till
                .ask(|s| async move { api::sale::cart_current(&s).await })
                .await
            {
                Ok(view) => self.apply(view, turn, None),
                Err(e) => self.failed(e),
            }
        });
        self.count_parked();
        self.till.start(async move {
            if let Ok(scale) = self
                .till
                .ask(|s| async move { api::device::scale_status(&s).await })
                .await
            {
                self.scale.set(scale.configured);
            }
        });
        self.till.start(async move {
            if let Ok(drawer) = self
                .till
                .ask(|s| async move { api::cash::cash_session_current(&s).await })
                .await
            {
                self.drawer.set(Some(drawer));
            }
        });
    }

    pub fn count_parked(self) {
        self.till.start(async move {
            if let Ok(list) = self
                .till
                .ask(|s| async move { api::sale::cart_parked_list(&s).await })
                .await
            {
                self.parked.set(list.len());
            }
        });
    }

    pub fn set_parked(self, n: usize) {
        self.parked.set(n);
    }

    /// A sale left open when the till was closed is offered back once, after sign-in.
    fn recover(self) {
        self.till.start(async move {
            if let Ok(Some(left)) = self
                .till
                .ask(|s| async move { api::sale::cart_recovery(&s).await })
                .await
            {
                self.ask(Ask::Recovered(left));
            }
        });
    }

    /// The sale as it was: with money recorded for it, back at the payment.
    pub fn resume_recovered(self) {
        self.close();
        self.change(
            None,
            |s, _| async move { api::sale::cart_recovery_resume(&s).await },
            move |worked| {
                if worked && untracked(|| !self.paid_so_far().is_zero()) {
                    self.pay();
                }
            },
        );
    }

    /// Money that is recorded for this cart already.
    pub fn paid_so_far(self) -> Money {
        self.read(|c| Money::checked_sum(c.payments.iter().map(|p| p.amount)).unwrap_or_default())
            .unwrap_or_default()
    }

    /// Takes the cart as the runtime answered it outside [`Self::change`].
    pub fn took(self, view: CartViewDto) {
        let turn = self.next_turn();
        self.apply(view, turn, None);
    }

    pub fn discard_recovered(self, revision: u32) {
        self.close();
        self.change(
            None,
            move |s, _| async move { api::sale::cart_recovery_discard(&s, revision).await },
            move |worked| {
                if worked {
                    self.tell_kitchen();
                }
            },
        );
    }

    /// A code from a scanner, whatever is open over the bill: it goes on the bill, and what was
    /// open makes way. Where it cannot, the till says why: no scan is lost without a word.
    pub fn scanned(self, raw: String, scan: ScanEventId) {
        let asking = self.asking.get_untracked();
        let held = if self.paying.get_untracked() && !self.done_untracked() {
            self.held_by
                .with(|h| h.clone())
                .and_then(|why| untracked(|| why()))
        } else if matches!(asking, Some(Ask::Weigh(_))) {
            Some(t!("checkout.finish_weighing_then_scan"))
        } else {
            None
        };
        if let Some(why) = held {
            self.refuse_scan(why);
            return;
        }
        if self.paying.get_untracked() && !self.done_untracked() {
            self.back_to_cart();
        }
        match asking {
            // It stays open until its Done.
            None | Some(Ask::Quick) => {}
            Some(Ask::Recovered(_)) => self.resume_recovered(),
            Some(_) => self.close(),
        }
        if self.editing.get_untracked().is_some() {
            // What was typed before the scan is meant for the line.
            let typed = self.draft.get_untracked();
            if self.draft_was.with(|was| *was == typed) {
                self.stop_editing();
            } else {
                self.finish_editing(&typed);
            }
            self.rest();
        }
        self.submit(raw, scan, ScanSourceDto::Scanner);
    }

    /// Over whatever is open, where the person looks, and with the tone of a code that failed.
    pub fn refuse_scan(self, why: String) {
        self.till.notices.problem(why);
        if untracked(|| self.till.preferences().error_sound) {
            beep::play();
        }
    }

    /// While money is taken: `why` nothing can be added, or `None` where the way back is open.
    pub fn hold_scans(self, why: impl Fn() -> Option<String> + 'static) {
        self.held_by.with(|h| *h = Some(Rc::new(why)));
    }

    /// The text of the cell being edited.
    pub fn draft(self) -> Signal<String> {
        self.draft
    }

    pub fn begin_draft(self, text: String) {
        self.draft_was.with(|was| was.clone_from(&text));
        self.draft.set(text);
    }

    pub fn diagnosed(self, what: Diagnostic) {
        match what {
            Diagnostic::MissingSuffix => self.inform(t!("checkout.that_looked_like_a_scan_but")),
            Diagnostic::Interrupted => self.inform(t!("checkout.a_scan_was_interrupted_part_way")),
        }
    }

    /// One code, scanned or typed: its product goes into the cart.
    pub fn submit(self, raw: String, scan: ScanEventId, source: ScanSourceDto) {
        if self.done_untracked() {
            self.next_sale();
        }
        let turn = self.next_turn();
        let place = self.place();
        self.till.start(async move {
            let outcome = self
                .till
                .ask(move |s| place.then(async move { api::sale::scan_submit(&s, scan, raw, source).await }))
                .await;
            match outcome {
                Err(e) => self.failed(e),
                Ok(ScanOutcomeDto::NotFound { code, hint }) => self.say(Message::NotFound { code, hint }),
                Ok(ScanOutcomeDto::Weigh {
                    variant_id,
                    name,
                    unit,
                }) => {
                    self.hush();
                    self.ask(Ask::Weigh(Weigh {
                        variant: variant_id,
                        name,
                        unit,
                        via: if matches!(source, ScanSourceDto::Manual) {
                            WeighViaDto::Manual
                        } else {
                            WeighViaDto::Scanner
                        },
                        scan: Some(scan),
                        line: None,
                    }));
                }
                Ok(ScanOutcomeDto::Duplicate { cart }) => self.apply(cart, turn, None),
                Ok(
                    ScanOutcomeDto::Added { cart, line_id, hint }
                    | ScanOutcomeDto::Incremented { cart, line_id, hint },
                ) => {
                    // Found, but only by working around the scanner's set-up: say how to fix it.
                    match hint {
                        Some(hint) => self.inform(scan_hint(&hint)),
                        None => self.hush(),
                    }
                    self.apply(cart, turn, Some(line_id));
                }
            }
        });
    }

    /// Adds one of a product found by name or on the quick grid; weighs it when it is sold by
    /// weight and there is a scale.
    pub fn add(self, variant: VariantId, name: String, unit: Unit, via: AddViaDto) {
        if self.done_untracked() {
            self.next_sale();
        }
        if by_weight(unit) && self.scale.get_untracked() {
            self.ask(Ask::Weigh(Weigh {
                variant,
                name,
                unit,
                via: match via {
                    AddViaDto::Search => WeighViaDto::Search,
                    AddViaDto::QuickSelect => WeighViaDto::QuickSelect,
                },
                scan: None,
                line: None,
            }));
            return;
        }
        self.change(
            None,
            move |s, _| async move { api::sale::cart_add_variant(&s, variant, None, via).await },
            move |worked| {
                // The runtime says which line it was only for scans; the product tells here.
                let line = untracked(|| {
                    self.read(|c| {
                        c.lines
                            .iter()
                            .rfind(|l| l.variant_id == variant)
                            .map(|l| l.line_id)
                    })
                    .flatten()
                });
                if let (true, Some(line)) = (worked, line) {
                    self.choose(line);
                }
            },
        );
    }

    /// Weighs. `Ok(None)`: it is in the cart. `Ok(Some(..))`: why there is no weight. `typed`:
    /// the weight by hand, in thousandths of the unit.
    pub async fn weigh(
        self,
        what: &Weigh,
        typed: Option<Quantity>,
    ) -> Result<Option<(String, Option<Trouble>)>, ApiError> {
        let turn = self.next_turn();
        let Weigh {
            variant,
            via,
            scan,
            line,
            ..
        } = what.clone();
        if let (Some(line), Some(weight)) = (line, typed) {
            self.set_quantity(line, weight);
            return Ok(None);
        }
        let place = self.place();
        let outcome = self
            .till
            .ask(move |s| {
                place.then(async move {
                    match line {
                        Some(line) => api::sale::cart_weigh_line(&s, line).await,
                        None => api::sale::cart_add_weighed(&s, variant, via, scan, typed).await,
                    }
                })
            })
            .await?;
        Ok(match outcome {
            WeighOutcomeDto::Weighed { cart, line_id, .. } => {
                self.apply(*cart, turn, Some(line_id));
                self.hush();
                None
            }
            WeighOutcomeDto::Refused { reason, trouble } => Some((reason, trouble)),
        })
    }

    /// Begins changing the quantity where it stands.
    pub fn edit_quantity(self, id: CartLineId) {
        let Some(line) = untracked(|| self.line(id)) else {
            return;
        };
        self.choose(id);
        if line.scale_label.is_some() {
            self.inform(t!("checkout.this_items_weight_or_price_comes"));
        } else {
            self.editing.set(Some((id, Field::Quantity)));
        }
    }

    pub fn edit_discount(self, id: CartLineId) {
        self.choose(id);
        self.editing.set(Some((id, Field::Discount)));
    }

    /// What was typed into the cell being edited.
    pub fn finish_editing(self, typed: &str) {
        let Some((id, field)) = self.editing.get_untracked() else {
            return;
        };
        self.editing.set(None);
        match field {
            Field::Quantity => match money::typed_quantity(typed).filter(|q| q.is_positive()) {
                Some(quantity) if quantity > MOST_ON_A_LINE => {
                    self.inform(t!("checkout.that_is_too_many_check"));
                }
                Some(quantity) if self.many(quantity) => self.ask(Ask::Many { line: id, quantity }),
                Some(quantity) => self.set_quantity(id, quantity),
                None => self.inform(t!("checkout.enter_a_quantity_above_zero_to")),
            },
            Field::Discount => {
                let typed = typed.trim().trim_end_matches('%').trim();
                if typed.is_empty() {
                    return self.discount(Some(id), None);
                }
                match money::percent_to_ppm(typed) {
                    None => self.inform(t!("checkout.enter_the_discount_as_a_percentage")),
                    Some(ppm) if untracked(|| self.needs_reason(ppm)) => self.ask(Ask::Discount {
                        line: Some(id),
                        ppm: Some(ppm),
                    }),
                    Some(ppm) => self.discount(Some(id), Some((ppm, None))),
                }
            }
        }
    }

    /// More than the shop wants asked about.
    fn many(self, quantity: Quantity) -> bool {
        let above = i64::from(untracked(|| self.till.preferences().ask_above_quantity));
        above > 0 && quantity.milli() > above * 1000
    }

    pub fn set_quantity(self, line: CartLineId, quantity: Quantity) {
        self.change(
            Some(line),
            move |s, _| async move { api::sale::cart_set_quantity(&s, line, quantity).await },
            |_| (),
        );
    }

    /// One more or one fewer of something sold by the piece.
    pub fn step(self, line: CartLineId, delta: i64) {
        let next = untracked(|| self.line(line)).filter(steps).and_then(|l| {
            // One more extra is one on each of its item.
            let times = l
                .extra_of
                .and_then(|of| untracked(|| self.line(of)))
                .filter(|on| on.unit == Unit::Ea)
                .map_or(1, |on| on.quantity.milli() / 1000);
            if times > 1 {
                let next = l.quantity.milli() + delta * times * 1000;
                return (next > 0).then(|| Quantity::from_milli(next));
            }
            money::step(l.quantity, delta).filter(|n| *n != l.quantity)
        });
        if let Some(quantity) = next {
            self.set_quantity(line, quantity);
        }
    }

    /// Takes a line off, with the way back.
    pub fn remove(self, id: CartLineId) {
        let Some(line) = untracked(|| self.line(id)) else {
            return;
        };
        let dressed =
            untracked(|| self.read(|c| c.lines.iter().any(|l| l.extra_of == Some(id)))).unwrap_or_default();
        self.change(
            None,
            move |s, _| async move { api::sale::cart_remove_line(&s, id).await },
            move |worked| {
                // A label's weight, a changed price or an approved discount cannot be put back
                // without what allowed it.
                let plain = line.scale_label.is_none()
                    && !line.price_overridden
                    && line.extra_of.is_none()
                    && line.note.is_none()
                    && !dressed
                    && match &line.line_discount {
                        None => true,
                        Some(DiscountDto::Percent { rate_ppm, reason }) => {
                            reason.is_none() && untracked(|| !self.needs_reason(*rate_ppm))
                        }
                        Some(DiscountDto::Fixed { .. }) => false,
                    };
                if worked && plain {
                    let back = line.clone();
                    self.till
                        .notices
                        .undo(t!("checkout.name_removed", name = line.name.clone()), move || {
                            self.put_back(&back)
                        });
                }
            },
        );
    }

    fn put_back(self, line: &CartLineDto) {
        let (variant, qty, discount) = (line.variant_id, line.quantity, line.line_discount.clone());
        self.change(
            None,
            move |s, _| {
                let discount = discount.clone();
                async move {
                    let view = api::sale::cart_add_variant(&s, variant, Some(qty), AddViaDto::Search).await?;
                    let line = view
                        .lines
                        .iter()
                        .rfind(|l| l.variant_id == variant)
                        .map(|l| l.line_id);
                    match (line, discount) {
                        (Some(line), Some(discount)) => {
                            api::sale::cart_set_line_discount(&s, line, Some(discount), None).await
                        }
                        _ => Ok(view),
                    }
                }
            },
            |_| (),
        );
    }

    /// A percentage off a line, or off the whole sale; `None` takes it away.
    pub fn discount(self, line: Option<CartLineId>, off: Option<(u32, Option<String>)>) {
        let off = off
            .filter(|(ppm, _)| *ppm > 0)
            .map(|(rate_ppm, reason)| DiscountDto::Percent { rate_ppm, reason });
        self.change(
            line,
            move |s, token| {
                let off = off.clone();
                async move {
                    match line {
                        Some(line) => api::sale::cart_set_line_discount(&s, line, off, token).await,
                        None => api::sale::cart_set_order_discount(&s, off, token).await,
                    }
                }
            },
            |_| (),
        );
    }

    /// Wholesale prices for the whole sale, or retail again. A manager may have to allow it.
    pub fn toggle_wholesale(self) {
        let on = !untracked(|| self.read(|c| c.wholesale)).unwrap_or_default();
        self.change(
            None,
            move |s, token| async move { api::sale::cart_set_wholesale(&s, on, token).await },
            |_| (),
        );
    }

    /// Takes the service charge off this sale, or puts it back.
    pub fn toggle_service_charge(self) {
        let on = !untracked(|| self.read(|c| c.service_charge_on)).unwrap_or(true);
        self.change(
            None,
            move |s, _| async move { api::sale::cart_set_service_charge(&s, on).await },
            |_| (),
        );
    }

    pub fn override_price(self, line: CartLineId, price: Money, reason: String) {
        self.change(
            Some(line),
            move |s, token| {
                let reason = reason.clone();
                async move { api::sale::cart_override_price(&s, line, price, reason, token).await }
            },
            |_| (),
        );
    }

    // ---- orders of a restaurant or a cafe ----

    pub fn at_table(self) -> bool {
        self.read(|c| c.order.table.is_some()).unwrap_or(false)
    }

    /// How many things the kitchen has not heard; none where nothing prints there.
    pub fn unsent(self) -> u32 {
        if self.till.reads(|p| p.kitchen) {
            self.read(|c| c.order.unsent).unwrap_or_default()
        } else {
            0
        }
    }

    /// Tickets were written: they go to their printers.
    pub fn tell_kitchen(self) {
        if untracked(|| self.till.reads(|p| p.kitchen)) {
            native().tell_kitchen();
        }
    }

    pub fn toggle_takeaway(self) {
        let on = !untracked(|| self.read(|c| c.order.takeaway)).unwrap_or_default();
        self.change(
            None,
            move |s, _| async move { api::orders::order_set_takeaway(&s, on).await },
            |_| (),
        );
    }

    pub fn note(self, line: CartLineId, note: String) {
        self.change(
            Some(line),
            move |s, _| {
                let note = note.clone();
                async move { api::orders::order_set_note(&s, line, note).await }
            },
            |_| (),
        );
    }

    /// Opens what goes on an item, and what is asked for with it. An extra has none of its own.
    pub fn dish(self, line: CartLineId) {
        let on = untracked(|| self.line(line)).and_then(|l| l.extra_of);
        self.ask(Ask::Dish(on.unwrap_or(line)));
    }

    /// One more of it on each of an item.
    pub fn extra(self, line: CartLineId, variant: VariantId) {
        self.change(
            Some(line),
            move |s, _| async move { api::orders::order_add_extra(&s, line, variant).await },
            |_| (),
        );
    }

    /// Puts the open order on a table, moves it there, or with no name takes it off.
    pub fn put_on(self, table: String) {
        self.close();
        self.change(
            None,
            move |s, _| {
                let table = table.clone();
                async move { api::orders::order_set_table(&s, table).await }
            },
            |_| (),
        );
    }

    /// Starts an order on a table. What was open is parked.
    pub fn open_table(self, table: String) {
        self.close();
        self.change(
            None,
            move |s, _| {
                let table = table.clone();
                async move { api::orders::order_open_table(&s, table).await }
            },
            move |worked| {
                if worked {
                    self.count_parked();
                    self.tell_kitchen();
                }
            },
        );
    }

    /// Tells the kitchen what is new. An order for a table is done with for now: it goes back there,
    /// so that the next customer's items do not end up on it.
    pub fn send(self) {
        if untracked(|| self.unsent()) == 0 {
            return;
        }
        let revision = self.revision();
        self.change(
            None,
            move |s, _| async move { api::orders::order_send(&s, revision, false).await },
            move |worked| {
                if worked {
                    self.tell_kitchen();
                    if untracked(|| self.at_table()) {
                        self.back_to_its_table(|name| t!("orders.table_name_is_sent", table = name));
                    } else {
                        self.till.notices.done(t!("orders.sent_to_the_kitchen"));
                    }
                }
            },
        );
    }

    /// The whole order once more: a ticket was lost.
    pub fn send_again(self) {
        let revision = self.revision();
        self.change(
            None,
            move |s, _| async move { api::orders::order_send(&s, revision, true).await },
            move |worked| {
                if worked {
                    self.tell_kitchen();
                    self.till.notices.done(t!("orders.sent_to_the_kitchen"));
                }
            },
        );
    }

    /// Parks the order with its table's name, and offers it back.
    fn back_to_its_table(self, says: fn(String) -> String) {
        let at = untracked(|| self.read(|c| Some((c.cart_id, c.order.table.clone()?))).flatten());
        let Some((parked, table)) = at else { return };
        let revision = self.revision();
        self.change(
            None,
            move |s, _| async move { api::sale::cart_park(&s, revision, None).await },
            move |worked| {
                if worked {
                    self.count_parked();
                    self.till.notices.offer(
                        says(super::order::table(&table)),
                        vec![(
                            t!("orders.open_again"),
                            Rc::new(move || self.resume(parked)) as Rc<dyn Fn()>,
                        )],
                    );
                }
            },
        );
    }

    /// Prints what the table owes. The guests look at it first, so the order goes back.
    pub fn give_bill(self) {
        let Some((cart, revision)) = untracked(|| self.read(|c| (c.cart_id, c.revision))) else {
            return;
        };
        if untracked(|| self.empty()) {
            return;
        }
        let turn = self.next_turn();
        self.till.start(async move {
            let answer = self
                .till
                .ask(move |s| async move { api::orders::order_bill_print(&s, cart, revision).await })
                .await;
            match answer {
                Ok(done) => {
                    self.apply(done.cart, turn, None);
                    if done.printed == api::device::PrintedDto::Printed {
                        self.back_to_its_table(|name| t!("orders.the_bill_of_table_name", table = name));
                    } else {
                        super::order::told(self, &done.printed, String::new());
                    }
                }
                Err(e) => self.failed(e),
            }
        });
    }

    /// Takes these onto a bill of their own and to its payment. The rest waits at its table.
    pub fn split(self, picks: Vec<api::orders::PickDto>) {
        let revision = self.revision();
        self.close();
        self.change(
            None,
            move |s, _| {
                let picks = picks.clone();
                async move { api::orders::order_split(&s, revision, picks).await }
            },
            move |worked| {
                if worked {
                    self.count_parked();
                    self.pay();
                }
            },
        );
    }

    pub fn revision(self) -> u32 {
        untracked(|| self.read(|c| c.revision)).unwrap_or_default()
    }

    pub fn clear(self) {
        let revision = self.revision();
        self.change(
            None,
            move |s, _| async move { api::sale::cart_clear(&s, revision).await },
            move |worked| {
                if worked {
                    self.tell_kitchen();
                }
            },
        );
    }

    pub fn void(self, reason: String) {
        let revision = self.revision();
        self.change(
            None,
            move |s, token| {
                let reason = reason.clone();
                async move { api::sale::cart_void(&s, revision, reason, token).await }
            },
            move |worked| {
                if worked {
                    self.tell_kitchen();
                }
            },
        );
    }

    /// Sets the sale aside at once; a name for it, or the way back, comes with the message.
    pub fn park(self) {
        if untracked(|| self.empty()) {
            return;
        }
        if untracked(|| self.at_table()) {
            self.back_to_its_table(|name| t!("orders.table_name_waits", table = name));
            return;
        }
        let revision = self.revision();
        let Some(parked) = untracked(|| self.read(|c| c.cart_id)) else {
            return;
        };
        self.change(
            None,
            move |s, _| async move { api::sale::cart_park(&s, revision, None).await },
            move |worked| {
                if worked {
                    self.count_parked();
                    self.till.notices.offer(
                        t!("checkout.the_sale_is_parked"),
                        vec![
                            (
                                t!("checkout.name_it"),
                                Rc::new(move || self.ask(Ask::NameParked(parked))) as Rc<dyn Fn()>,
                            ),
                            (t!("common.undo"), Rc::new(move || self.resume(parked))),
                        ],
                    );
                }
            },
        );
    }

    /// A name for a parked sale, to find it by.
    pub fn name_parked(self, parked: CartId, name: String) {
        self.close();
        self.till.start(async move {
            let answer = self
                .till
                .ask(move |s| async move { api::sale::cart_label_parked(&s, parked, name).await })
                .await;
            match answer {
                Ok(all) => self.parked.set(all.len()),
                Err(e) => self.failed(e),
            }
        });
    }

    pub fn resume(self, parked: CartId) {
        self.close();
        // Its notice is still there after somebody opened it another way.
        if untracked(|| self.read(|c| c.cart_id == parked)).unwrap_or(false) {
            return;
        }
        self.change(
            None,
            move |s, _| async move { api::sale::cart_resume(&s, parked).await },
            move |worked| {
                if worked {
                    self.count_parked();
                    self.tell_kitchen();
                }
            },
        );
    }

    /// Weighs the chosen line again.
    pub fn weigh_again(self, id: CartLineId) {
        let Some(line) = untracked(|| self.line(id)) else {
            return;
        };
        if !self.scale.get_untracked() {
            self.inform(t!("checkout.no_scale_is_set_up_on_this_till"));
        } else if !by_weight(line.unit) || line.scale_label.is_some() {
            self.inform(t!("checkout.only_items_sold_by_weight_kg"));
        } else {
            self.ask(Ask::Weigh(Weigh {
                variant: line.variant_id,
                name: line.name,
                unit: line.unit,
                via: WeighViaDto::Search,
                scan: None,
                line: Some(id),
            }));
        }
    }

    /// Opens the cash drawer without a sale; a cashier needs a manager.
    pub fn no_sale(self, reason: String) {
        self.till.approved(
            move |s, token| {
                let reason = reason.clone();
                async move { api::device::drawer_open(&s, reason, token).await }
            },
            move |outcome| match outcome {
                Ok(()) => self.inform(t!("checkout.cash_drawer_opened")),
                Err(e) => self.failed(e),
            },
        );
    }
}

/// The line that is new, or holds another quantity than before.
fn changed(old: &CartViewDto, new: &CartViewDto) -> Option<CartLineId> {
    if old.cart_id != new.cart_id {
        return None;
    }
    new.lines
        .iter()
        .find(|l| {
            !old.lines
                .iter()
                .any(|o| o.line_id == l.line_id && o.quantity == l.quantity)
        })
        .map(|l| l.line_id)
}

/// A new scan's identity: the same delivery twice counts once (BAR-007).
pub fn new_scan() -> ScanEventId {
    ScanEventId::generate(&UuidV7Generator as &dyn IdGenerator)
}

/// Sold by weight: a scale can weigh it.
pub fn by_weight(unit: Unit) -> bool {
    matches!(unit, Unit::Kg | Unit::G)
}

/// Sold by the piece, so one more or fewer makes sense.
pub fn steps(line: &CartLineDto) -> bool {
    line.unit == Unit::Ea && line.scale_label.is_none()
}

/// What a scanner hint means for the cashier (E21-T01, E21-T03).
pub fn scan_hint(hint: &str) -> String {
    if let Some(layout) = hint.strip_prefix("keyboard_layout:") {
        let layout = match layout {
            "azerty_fr" => "French AZERTY",
            "azerty_be" => "Belgian AZERTY",
            "qwertz_de" => "German QWERTZ",
            other => other,
        };
        return t!("checkout.the_scanner_types_as_if_the", layout = layout);
    }
    if hint == "check_digit" {
        return t!("checkout.that_barcodes_check_digit_is_wrong");
    }
    hint.to_owned()
}

#[cfg(test)]
mod tests {
    use super::Place;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn changes_are_made_in_the_order_they_were_asked_for() {
        let made = Arc::new(Mutex::new(Vec::new()));
        let mut last = None;
        let mut all = Vec::new();
        for n in 0..5_u64 {
            let place = Place::behind(&mut last);
            // One of them is given up before its turn.
            if n == 2 {
                continue;
            }
            let made = made.clone();
            all.push(tokio::spawn(place.then(async move {
                // The earlier ones take longer.
                tokio::time::sleep(Duration::from_millis(20 * (5 - n))).await;
                made.lock().unwrap().push(n);
            })));
        }
        for one in all {
            one.await.unwrap();
        }
        assert_eq!(*made.lock().unwrap(), [0, 1, 3, 4]);
    }
}
