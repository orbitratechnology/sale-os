//! Orders of a restaurant or a cafe (POS-021 to POS-025, ADR-035): notes and extras on an item,
//! tables, takeaway, a bill split in two, and tickets for the printers of the kitchen and the bar.
//!
//! What the kitchen has to hear is written in the same transaction as the order it tells of, and
//! printed after it, like a receipt after its sale. A printer that is off never holds an order up:
//! the ticket waits, and prints when the printer is back.

use crate::audit::{self, AuditEntry};
use crate::cart::{CartService, CartView, Loaded, cart_err};
use crate::context::{AppError, CommandContext};
use crate::devices::{DeviceDriver, SwitchablePrinter};
use crate::printing::{columns_for, encode_for};
use crate::queries::QueryError;
use crate::records::{KitchenTicketRecord, PrintStatus};
use crate::write::WriteSetBuilder;
use crate::{LocalStore, WriteSet};
use pos_device_ports::{DeviceError, PrintFailure, PrintResult, ReceiptOutputPort};
use pos_domain::cart::{AddVia, Cart};
use pos_domain::order::{Change, Dish, changes};
use pos_domain::{
    BusinessDate, CartLineId, CategoryId, DeviceId, ErrorCode, KitchenTicketId, Money, Permission, ProductId,
    Quantity, RegisterId, Timestamp, UserId, VariantId,
};
use pos_receipts::Names;
use pos_receipts::kitchen::{KitchenTicket, ticket_lines};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

/// Where a printer's part in the kitchen stands in its configuration.
pub const ROUTE: &str = "kitchen";
/// A ticket this old is about a meal that is long over.
const REMEMBERED: Duration = Duration::from_secs(12 * 60 * 60);
/// Tickets this fresh print by themselves once their printer is back.
const FRESH: Duration = Duration::from_secs(30 * 60);

/// What a printer makes tickets for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Route {
    /// Products of these categories, and of those under them.
    #[serde(default)]
    pub categories: Vec<CategoryId>,
    /// And whatever no other printer takes.
    #[serde(default)]
    pub everything_else: bool,
    /// Which of a product's two names it prints: `first`, `both` or `second`.
    #[serde(default)]
    pub names: RouteNames,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteNames {
    #[default]
    First,
    Both,
    Second,
}

impl From<RouteNames> for Names {
    fn from(n: RouteNames) -> Self {
        match n {
            RouteNames::First => Names::First,
            RouteNames::Both => Names::Both,
            RouteNames::Second => Names::Second,
        }
    }
}

/// A printer that makes tickets.
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    pub device_id: DeviceId,
    pub name: String,
    /// The till's own receipt printer does it too.
    pub main: bool,
    pub config: Value,
    pub route: Route,
}

/// How the shop takes orders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OrderSettings {
    /// Off: a shop that sells over a counter. Nothing of all this shows.
    pub on: bool,
    /// What the kitchen has not heard yet is sent when the bill is paid.
    pub send_when_paid: bool,
}

/// What a ticket says besides the order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TicketHead {
    pub register_code: String,
    pub sent_by: String,
    pub practice: bool,
    pub timezone: String,
}

#[async_trait::async_trait]
pub trait KitchenQueries: Send + Sync {
    async fn order_settings(&self) -> Result<OrderSettings, QueryError>;
    /// The printers that make tickets and are switched on, in the order they were added.
    async fn stations(&self, register: RegisterId) -> Result<Vec<Station>, QueryError>;
    /// The category of each product and those above it, the nearest first.
    async fn categories_of(
        &self,
        products: &[ProductId],
    ) -> Result<BTreeMap<ProductId, Vec<CategoryId>>, QueryError>;
    /// The last order number given on `date`; 0 before the first.
    async fn last_order_number(&self, register: RegisterId, date: BusinessDate) -> Result<u32, QueryError>;
    async fn ticket_head(&self, register: RegisterId, user: UserId) -> Result<TicketHead, QueryError>;
    async fn kitchen_ticket(&self, id: KitchenTicketId) -> Result<Option<KitchenTicketRecord>, QueryError>;
    /// Tickets that are not on paper, or nobody knows, from `since` on, oldest first.
    async fn open_tickets(
        &self,
        register: RegisterId,
        since: Timestamp,
    ) -> Result<Vec<KitchenTicketRecord>, QueryError>;
}

/// What a change of a cart writes for the kitchen.
#[derive(Default)]
pub(crate) struct Told {
    pub tickets: Vec<KitchenTicketRecord>,
    pub number: Option<(BusinessDate, u32)>,
    pub audit: Option<AuditEntry>,
}

impl Told {
    pub fn write(self, mut b: WriteSetBuilder) -> WriteSetBuilder {
        if let Some((date, number)) = self.number {
            b = b.take_order_number(date, number);
        }
        for t in self.tickets {
            b = b.put_kitchen_ticket(t);
        }
        if let Some(a) = self.audit {
            b = b.audit(a);
        }
        b
    }
}

/// "2 Kottu (no onion)", for the audit log.
fn in_words(d: &Dish) -> String {
    let milli = d.quantity.milli();
    let many = if milli % 1000 == 0 {
        (milli / 1000).to_string()
    } else {
        format!("{}.{:03}", milli / 1000, milli % 1000)
    };
    let mut out = format!("{many} {}", d.name);
    if !d.label.is_empty() {
        out.push_str(&format!(" {}", d.label));
    }
    if let Some(note) = &d.note {
        out.push_str(&format!(" ({note})"));
    }
    out
}

impl CartService {
    /// The order's number, given now if it has none.
    async fn number_for(
        &self,
        ctx: &CommandContext,
        cart: &Cart,
    ) -> Result<Option<(BusinessDate, u32)>, AppError> {
        let Some(kitchen) = &self.kitchen else {
            return Ok(None);
        };
        if cart.order.number.is_some() {
            return Ok(None);
        }
        let date = self.today(ctx, &self.carts.timezone().await?)?;
        let last = kitchen.last_order_number(ctx.register.register_id, date).await?;
        Ok(Some((date, last + 1)))
    }

    /// The tickets for `changes`, one for each printer that has something to do. What goes to no
    /// printer is served at the counter. What is cancelled goes into the audit log: a dish that was
    /// served and then taken off the bill is money that went missing.
    async fn tell(
        &self,
        ctx: &CommandContext,
        cart: &Cart,
        number: Option<u32>,
        changes: Vec<Change>,
        again: bool,
    ) -> Result<Told, AppError> {
        let mut told = Told::default();
        let Some(kitchen) = self.kitchen.as_ref().filter(|_| !changes.is_empty()) else {
            return Ok(told);
        };
        let cancelled: Vec<String> = changes
            .iter()
            .filter(|c| c.cancelled)
            .map(|c| in_words(&c.dish))
            .collect();
        if !cancelled.is_empty() {
            told.audit = Some(
                AuditEntry::new(ctx.ids.as_ref(), audit::KITCHEN_CANCELLED, "cart", cart.id).with_metadata(
                    serde_json::json!({
                        "items": cancelled.join(", "),
                        "table": cart.order.table,
                        "order": number,
                    }),
                ),
            );
        }
        let stations = kitchen.stations(ctx.register.register_id).await?;
        if stations.is_empty() {
            return Ok(told);
        }
        let mut products: Vec<ProductId> = changes.iter().map(|c| c.dish.product).collect();
        products.sort();
        products.dedup();
        let categories = kitchen.categories_of(&products).await?;
        let mut work: Vec<Vec<Change>> = stations.iter().map(|_| Vec::new()).collect();
        for change in changes {
            let of = categories
                .get(&change.dish.product)
                .map(Vec::as_slice)
                .unwrap_or_default();
            // The nearest category that has a printer: "Drinks" to the bar, "Hot drinks" to the stove.
            let at = of
                .iter()
                .find_map(|c| stations.iter().position(|s| s.route.categories.contains(c)))
                .or_else(|| stations.iter().position(|s| s.route.everything_else));
            if let Some(at) = at {
                work[at].push(change);
            }
        }
        let user = ctx.actor()?.user_id;
        let head = kitchen.ticket_head(ctx.register.register_id, user).await?;
        let now = ctx.now();
        let local_time = pos_domain::time::local_date_time(now, &head.timezone).unwrap_or_default();
        for (station, changes) in stations.iter().zip(work) {
            if changes.is_empty() {
                continue;
            }
            told.tickets.push(KitchenTicketRecord {
                ticket_id: KitchenTicketId::generate(ctx.ids.as_ref()),
                register_id: ctx.register.register_id,
                cart_id: cart.id,
                device_id: station.device_id,
                content: KitchenTicket {
                    station: station.name.clone(),
                    number,
                    table: cart.order.table.clone(),
                    takeaway: cart.order.takeaway,
                    practice: head.practice,
                    again,
                    local_time: local_time.clone(),
                    register_code: head.register_code.clone(),
                    sent_by: head.sent_by.clone(),
                    changes,
                },
                status: PrintStatus::Queued,
                attempt_count: 0,
                last_error_code: None,
                requested_by: user,
                created_at: now,
                updated_at: now,
            });
        }
        Ok(told)
    }

    /// An order that is given up: the kitchen stops what it has of it.
    pub(crate) async fn call_off(&self, ctx: &CommandContext, cart: &mut Cart) -> Result<Told, AppError> {
        let sent = std::mem::take(&mut cart.order.sent);
        let number = cart.order.number;
        self.tell(ctx, cart, number, changes(&sent, &[]), false).await
    }

    /// Tells the kitchen what is new, what changed and what is not wanted any more (POS-024).
    /// `again`: the whole order once more, marked so, because a ticket was lost.
    pub async fn send_order(
        &self,
        ctx: &CommandContext,
        revision: u64,
        again: bool,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        cart.check_revision(revision).map_err(cart_err)?;
        let news = if again {
            let dishes = cart.dishes().into_iter();
            dishes
                .map(|dish| Change {
                    cancelled: false,
                    dish,
                })
                .collect()
        } else {
            cart.unsent()
        };
        if news.is_empty() {
            return self.view(ctx, cart, Vec::new()).await;
        }
        let taken = self.number_for(ctx, &cart).await?;
        let number = cart.order.number.or(taken.map(|t| t.1));
        let mut told = self.tell(ctx, &cart, number, news, again).await?;
        told.number = taken;
        cart.mark_sent(number).map_err(cart_err)?;
        self.save_telling(ctx, cart, base, None, None, told).await
    }

    /// What an order still needs as it is paid: its number for the receipt, and the kitchen's
    /// tickets where a cafe takes the money first. The cart that comes back is only for the sale; the
    /// stored one is closed with it.
    pub(crate) async fn order_at_payment(
        &self,
        ctx: &CommandContext,
        cart: &Cart,
    ) -> Result<(Cart, Told), AppError> {
        let mut cart = cart.clone();
        let Some(kitchen) = &self.kitchen else {
            return Ok((cart, Told::default()));
        };
        let settings = kitchen.order_settings().await?;
        if !settings.on {
            return Ok((cart, Told::default()));
        }
        let cooks = !kitchen.stations(ctx.register.register_id).await?.is_empty();
        let mut taken = None;
        if cooks || cart.order.takeaway || cart.order.table.is_some() {
            taken = self.number_for(ctx, &cart).await?;
            cart.order.number = cart.order.number.or(taken.map(|t| t.1));
        }
        let mut told = Told::default();
        // A kitchen that has part of the order hears the rest of it whatever the setting says.
        if cooks && (settings.send_when_paid || !cart.order.sent.is_empty()) {
            told = self
                .tell(ctx, &cart, cart.order.number, cart.unsent(), false)
                .await?;
        }
        told.number = taken;
        Ok((cart, told))
    }

    /// "No onion", on one item of the bill (POS-022).
    pub async fn set_note(
        &self,
        ctx: &CommandContext,
        line: CartLineId,
        note: &str,
    ) -> Result<CartView, AppError> {
        self.change(ctx, |cart| cart.set_note(line, note)).await
    }

    /// Puts the open order on a table, moves it there, or takes it off with an empty name (POS-021).
    pub async fn set_table(&self, ctx: &CommandContext, table: &str) -> Result<CartView, AppError> {
        self.change(ctx, |cart| cart.set_table(table)).await
    }

    pub async fn set_takeaway(&self, ctx: &CommandContext, on: bool) -> Result<CartView, AppError> {
        self.change(ctx, |cart| cart.set_takeaway(on)).await
    }

    /// The guests were given a bill that says `total` (POS-025).
    pub(crate) async fn bill_given(&self, ctx: &CommandContext, total: Money) -> Result<CartView, AppError> {
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        cart.set_bill(total).map_err(cart_err)?;
        let entry = crate::cart::Audited::new(
            audit::CART_BILL_PRINTED,
            serde_json::json!({
                "totalMinor": total.minor().to_string(),
                "lines": cart.lines.len(),
                "table": cart.order.table,
            }),
            None,
        );
        self.save(ctx, cart, base, Some(entry), None).await
    }

    async fn change(
        &self,
        ctx: &CommandContext,
        f: impl FnOnce(&mut Cart) -> Result<(), pos_domain::cart::CartError>,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        f(&mut cart).map_err(cart_err)?;
        self.save(ctx, cart, base, None, None).await
    }

    /// One more of a product on each of an item: "extra cheese" (POS-023).
    pub async fn add_extra(
        &self,
        ctx: &CommandContext,
        line: CartLineId,
        variant: VariantId,
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        let extra = self.sellable(ctx, variant).await?;
        cart.add_extra(line, extra, AddVia::QuickSelect, ctx.ids.as_ref())
            .map_err(cart_err)?;
        self.save(ctx, cart, base, None, None).await
    }

    /// Starts an order on a table (POS-021). What was open is parked first, or closed if it was empty.
    pub async fn open_table(&self, ctx: &CommandContext, table: &str) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let loaded = self.load(ctx).await?;
        let b = self
            .set_aside(ctx, loaded, WriteSet::builder(ctx.write_context()), None)
            .await?;
        let mut cart = Cart::new(ctx.ids.as_ref());
        cart.set_table(table).map_err(cart_err)?;
        let view = self.view(ctx, cart.clone(), Vec::new()).await?;
        let set = b.put_cart(cart, ctx.actor()?.user_id, None).build()?;
        self.store().apply(set).await?;
        Ok(view)
    }

    /// Makes room for another cart: the open one is parked, or closed if nothing is on it.
    pub(crate) async fn set_aside(
        &self,
        ctx: &CommandContext,
        open: Loaded,
        mut b: WriteSetBuilder,
        makes_way_for: Option<pos_domain::CartId>,
    ) -> Result<WriteSetBuilder, AppError> {
        let actor = ctx.actor()?.user_id;
        let Loaded { mut cart, base, .. } = open;
        let Some(base) = base else { return Ok(b) };
        if cart.lines.is_empty() {
            // Nothing is on it, but the kitchen may still have what was taken off.
            b = self.call_off(ctx, &mut cart).await?.write(b);
            cart.void(cart.revision, "").map_err(cart_err)?;
            return Ok(b.put_cart(cart, actor, Some(base)));
        }
        cart.park(cart.revision).map_err(cart_err)?;
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_PARKED, "cart", cart.id).with_metadata(
            serde_json::json!({
                "lines": cart.lines.len(),
                "for": makes_way_for,
                "table": cart.order.table,
            }),
        );
        Ok(b.park_cart(cart.id, base, None, actor).audit(entry))
    }

    /// Takes some items onto a bill of their own, for people who pay apart (POS-025). The new bill is
    /// open and ready to be paid; the rest is parked where it was.
    pub async fn split(
        &self,
        ctx: &CommandContext,
        revision: u64,
        picks: &[(CartLineId, Quantity)],
    ) -> Result<CartView, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _guard = self.exclusive().await;
        let Loaded { mut cart, base, .. } = self.load(ctx).await?;
        cart.check_revision(revision).map_err(cart_err)?;
        let own = cart.split(picks, ctx.ids.as_ref()).map_err(cart_err)?;
        self.room_to_park(ctx, &cart).await?;
        // Both have to be priced as they stand, before either is written.
        self.view(ctx, cart.clone(), Vec::new()).await?;
        let view = self.view(ctx, own.clone(), Vec::new()).await?;
        let actor = ctx.actor()?.user_id;
        let entry = AuditEntry::new(ctx.ids.as_ref(), audit::CART_SPLIT, "cart", cart.id).with_metadata(
            serde_json::json!({
                "lines": own.lines.len(),
                "into": own.id,
                "table": cart.order.table,
            }),
        );
        let set = WriteSet::builder(ctx.write_context())
            .put_cart(cart.clone(), actor, base)
            .park_cart(cart.id, cart.revision, None, actor)
            .put_cart(own, actor, None)
            .audit(entry)
            .build()?;
        self.store().apply(set).await?;
        Ok(view)
    }
}

/// How a round of printing went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TicketsPrinted {
    pub printed: usize,
    /// The printers that did not, and why (`paper_out`, `offline`, …; empty: nobody knows).
    pub trouble: Vec<(String, String)>,
}

/// The printers that are open, each with the configuration it was opened by.
pub type Open = HashMap<DeviceId, (Value, Arc<dyn ReceiptOutputPort>)>;

/// Puts tickets on paper.
pub struct KitchenService {
    pub store: Arc<dyn LocalStore>,
    pub kitchen: Arc<dyn KitchenQueries>,
    pub driver: Arc<dyn DeviceDriver>,
    /// The till's receipt printer, where it makes tickets too.
    pub main: Arc<SwitchablePrinter>,
    pub timeout: Duration,
    /// Printers that are open, by their configuration: a serial port can be opened once.
    pub open: Mutex<Open>,
    /// One round at a time, or a ticket would print twice.
    pub printing: tokio::sync::Mutex<()>,
}

fn before(now: Timestamp, ago: Duration) -> Timestamp {
    Timestamp::from_millis(now.as_millis() - i64::try_from(ago.as_millis()).unwrap_or(i64::MAX))
}

fn invalid(msg: &str) -> AppError {
    AppError::Validation(msg.into(), ErrorCode::ValidationFailed)
}

/// A printer's configuration without its part in the kitchen, which its driver knows nothing of.
pub fn connection_of(config: &Value) -> Value {
    let mut config = config.clone();
    if let Some(all) = config.as_object_mut() {
        all.remove(ROUTE);
    }
    config
}

/// Runs them all at once and waits for the last.
async fn side_by_side<F: Future>(work: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    let mut work: Vec<_> = work.into_iter().map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(move |cx| {
        let mut busy = false;
        for (f, out) in &mut work {
            if out.is_none() {
                match f.as_mut().poll(cx) {
                    Poll::Ready(x) => *out = Some(x),
                    Poll::Pending => busy = true,
                }
            }
        }
        if busy {
            return Poll::Pending;
        }
        Poll::Ready(work.iter_mut().filter_map(|(_, out)| out.take()).collect())
    })
    .await
}

impl KitchenService {
    /// Whether anything makes tickets at this till.
    pub async fn has_printers(&self, ctx: &CommandContext) -> Result<bool, AppError> {
        Ok(!self.kitchen.stations(ctx.register.register_id).await?.is_empty())
    }

    async fn printer(&self, station: &Station) -> Result<Arc<dyn ReceiptOutputPort>, DeviceError> {
        if station.main {
            return Ok(self.main.current().printer);
        }
        let config = connection_of(&station.config);
        let known = |open: &Open| {
            open.get(&station.device_id)
                .filter(|(c, _)| *c == config)
                .map(|(_, p)| p.clone())
        };
        let lock = || {
            self.open
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some(p) = known(&lock()) {
            return Ok(p);
        }
        // Another configuration of the same printer: the old one lets its port go first.
        lock().remove(&station.device_id);
        let printer = self.driver.open_printer(&config).await?.printer;
        lock().insert(station.device_id, (config, printer.clone()));
        Ok(printer)
    }

    async fn save(&self, ctx: &CommandContext, ticket: &KitchenTicketRecord) -> Result<(), AppError> {
        let set = WriteSet::builder(ctx.write_context())
            .put_kitchen_ticket(ticket.clone())
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    async fn submit(&self, station: &Station, name: &str, ticket: &KitchenTicket) -> PrintResult {
        // One that does not open, such as a port that is gone, is not connected.
        let Ok(printer) = self.printer(station).await else {
            return PrintResult::Failed(PrintFailure::Disconnected);
        };
        let caps = printer.capabilities();
        let columns = columns_for(&caps, 80);
        let bytes = encode_for(
            &caps,
            &ticket_lines(ticket, station.route.names.into(), columns),
            columns,
        );
        tokio::time::timeout(self.timeout, printer.submit(name, &bytes))
            .await
            .unwrap_or_else(|_| PrintResult::Uncertain("the printer did not answer".into()))
    }

    /// Submits once and records the outcome.
    async fn run(
        &self,
        ctx: &CommandContext,
        stations: &[Station],
        mut ticket: KitchenTicketRecord,
    ) -> Result<KitchenTicketRecord, AppError> {
        ticket.updated_at = ctx.now();
        let Some(station) = stations.iter().find(|s| s.device_id == ticket.device_id) else {
            // Its printer was removed. Somebody has to say what becomes of it.
            ticket.status = PrintStatus::Failed;
            ticket.last_error_code = Some("no_printer".into());
            self.save(ctx, &ticket).await?;
            return Ok(ticket);
        };
        ticket.status = PrintStatus::Submitted;
        ticket.attempt_count += 1;
        self.save(ctx, &ticket).await?;
        let name = format!("ticket-{}", ticket.ticket_id);
        match self.submit(station, &name, &ticket.content).await {
            PrintResult::Printed => {
                ticket.status = PrintStatus::Completed;
                ticket.last_error_code = None;
            }
            PrintResult::Failed(f) => {
                ticket.status = PrintStatus::Failed;
                ticket.last_error_code = Some(f.code().into());
            }
            PrintResult::Uncertain(_) => {
                ticket.status = PrintStatus::Unknown;
                ticket.last_error_code = None;
            }
        }
        ticket.updated_at = ctx.now();
        self.save(ctx, &ticket).await?;
        Ok(ticket)
    }

    /// The tickets that wait, oldest first. One a printer is busy with is not among them.
    pub async fn waiting(&self, ctx: &CommandContext) -> Result<Vec<KitchenTicketRecord>, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let busy = before(ctx.now(), self.timeout * 2);
        let all = self
            .kitchen
            .open_tickets(ctx.register.register_id, before(ctx.now(), REMEMBERED))
            .await?;
        Ok(all
            .into_iter()
            .filter(|t| t.status != PrintStatus::Submitted || t.updated_at < busy)
            .collect())
    }

    /// Prints what waits and cannot be on paper yet, oldest first. A printer that refuses one is
    /// left alone for this round; the others go on. `fresh`: only what a cook still waits for.
    pub async fn print_waiting(&self, ctx: &CommandContext, fresh: bool) -> Result<TicketsPrinted, AppError> {
        let _one = self.printing.lock().await;
        let since = before(ctx.now(), FRESH);
        let mut out = TicketsPrinted::default();
        let waiting = self.waiting(ctx).await?;
        if waiting.is_empty() {
            return Ok(out);
        }
        let stations = self.kitchen.stations(ctx.register.register_id).await?;
        // Each printer in its own time: the bar does not wait for a kitchen printer that is off.
        let mut printers: Vec<(DeviceId, Vec<KitchenTicketRecord>)> = Vec::new();
        for t in waiting {
            let sure = matches!(t.status, PrintStatus::Queued | PrintStatus::Failed);
            if !sure || fresh && t.created_at < since {
                continue;
            }
            match printers.iter_mut().find(|(at, _)| *at == t.device_id) {
                Some((_, all)) => all.push(t),
                None => printers.push((t.device_id, vec![t])),
            }
        }
        let rounds = printers
            .into_iter()
            .map(|(_, tickets)| self.one_after_another(ctx, &stations, tickets));
        for done in side_by_side(rounds).await {
            let (printed, trouble) = done?;
            out.printed += printed;
            out.trouble.extend(trouble);
        }
        Ok(out)
    }

    /// The tickets of one printer, until it refuses one: how many printed, and which printer
    /// refused, and why.
    async fn one_after_another(
        &self,
        ctx: &CommandContext,
        stations: &[Station],
        tickets: Vec<KitchenTicketRecord>,
    ) -> Result<(usize, Option<(String, String)>), AppError> {
        let mut printed = 0;
        for t in tickets {
            let done = self.run(ctx, stations, t).await?;
            if done.status != PrintStatus::Completed {
                let why = done.last_error_code.unwrap_or_default();
                return Ok((printed, Some((done.content.station, why))));
            }
            printed += 1;
        }
        Ok((printed, None))
    }

    async fn ticket(&self, id: KitchenTicketId) -> Result<KitchenTicketRecord, AppError> {
        self.kitchen
            .kitchen_ticket(id)
            .await?
            .ok_or_else(|| invalid("that ticket does not exist"))
    }

    /// Somebody says what became of a ticket: it is on paper, or nobody needs it any more
    /// (`done`), or it has to print (again).
    pub async fn settle(
        &self,
        ctx: &CommandContext,
        id: KitchenTicketId,
        done: bool,
    ) -> Result<KitchenTicketRecord, AppError> {
        ctx.authorize(Permission::SaleComplete)?;
        let _one = self.printing.lock().await;
        let mut ticket = self.ticket(id).await?;
        if matches!(ticket.status, PrintStatus::Completed | PrintStatus::Cancelled) {
            return Ok(ticket);
        }
        if done {
            ticket.status = if ticket.status == PrintStatus::Unknown {
                PrintStatus::Completed
            } else {
                PrintStatus::Cancelled
            };
            ticket.updated_at = ctx.now();
            self.save(ctx, &ticket).await?;
            return Ok(ticket);
        }
        let stations = self.kitchen.stations(ctx.register.register_id).await?;
        self.run(ctx, &stations, ticket).await
    }

    /// A ticket that says what it is, to see that a printer is where it should be.
    pub async fn test(&self, ctx: &CommandContext, device: DeviceId) -> Result<PrintResult, AppError> {
        ctx.authorize(Permission::DeviceConfigure)?;
        let stations = self.kitchen.stations(ctx.register.register_id).await?;
        let station = stations
            .iter()
            .find(|s| s.device_id == device)
            .ok_or_else(|| invalid("that printer makes no kitchen tickets"))?;
        let user = ctx.actor()?.user_id;
        let head = self.kitchen.ticket_head(ctx.register.register_id, user).await?;
        let ticket = KitchenTicket {
            station: station.name.clone(),
            number: None,
            table: None,
            takeaway: false,
            practice: true,
            again: false,
            local_time: pos_domain::time::local_date_time(ctx.now(), &head.timezone).unwrap_or_default(),
            register_code: head.register_code,
            sent_by: head.sent_by,
            changes: Vec::new(),
        };
        let _one = self.printing.lock().await;
        Ok(self.submit(station, "ticket-test", &ticket).await)
    }
}
