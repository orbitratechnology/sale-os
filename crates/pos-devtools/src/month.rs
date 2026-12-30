//! A shop that has been open for a month: goods received, the drawer opened and closed every
//! day, a few hundred sales. For reports, lists and the customer's screen, which say little
//! without a past.

use super::{Rng, StepClock};
use anyhow::{Context, Result};
use pos_application::auth::PinHasher;
use pos_application::cart::CartService;
use pos_application::cash::CashService;
use pos_application::checkout::{CheckoutService, CompleteSale};
use pos_application::context::{AppError, CommandContext};
use pos_application::mode::ModeService;
use pos_application::stock::StockService;
use pos_domain::cart::AddVia;
use pos_domain::catalog::{Product, Unit};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::staff::Pin;
use pos_domain::stock_docs::{DocumentDraft, DocumentLine, DocumentType};
use pos_domain::{Money, Quantity, Timestamp};
use pos_local_db::SqliteStore;
use std::sync::Arc;

pub const DAYS: i64 = 30;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// Colombo is that far ahead of UTC.
const AHEAD: i64 = 5 * HOUR + HOUR / 2;

fn failed(what: &'static str) -> impl Fn(AppError) -> anyhow::Error {
    move |e| anyhow::anyhow!("{what}: {e}")
}

/// Goes live and trades until now. Returns how many sales there were.
pub async fn trade(
    store: &SqliteStore,
    owner: &CommandContext,
    pin: &str,
    hasher: Arc<dyn PinHasher>,
    clock: &StepClock,
    goods: &[Product],
    numbers: &mut Rng,
) -> Result<usize> {
    let store = Arc::new(store.clone());
    let carts = Arc::new(CartService::new(store.clone(), store.clone(), store.clone()));
    let checkout = CheckoutService {
        carts: carts.clone(),
        store: store.clone(),
        setup: store.clone(),
        stock: store.clone(),
        receipts: store.clone(),
    };
    let drawer = CashService {
        store: store.clone(),
        cash: store.clone(),
        receipts: store.clone(),
        setup: store.clone(),
        pricing: store.clone(),
    };
    let stock = StockService {
        store: store.clone(),
        carts: store.clone(),
        stock: store.clone(),
    };
    ModeService {
        store: store.clone(),
        staff: store.clone(),
        hasher,
        setup: store.clone(),
        carts: store.clone(),
        cash: store.clone(),
    }
    .go_live(owner, Pin::parse(pin)?)
    .await
    .map_err(failed("going live"))?;
    // Enough of everything, and a few that run low by today.
    let mut lines = Vec::new();
    for (i, v) in goods.iter().flat_map(|p| &p.variants).enumerate() {
        let units = if i % 7 == 3 { 60 } else { 240 };
        lines.push(DocumentLine {
            variant_id: v.id,
            quantity: Quantity::from_milli(units * 1_000),
            unit_cost: None,
        });
    }
    stock
        .post(
            owner,
            DocumentDraft {
                doc_type: DocumentType::Opening,
                reason: None,
                supplier_name: None,
                reference: None,
                note: None,
                lines,
            },
        )
        .await
        .map_err(failed("receiving stock"))?;

    let now = now()?;
    let midnight = (now + AHEAD).div_euclid(DAY) * DAY - AHEAD;
    let mut sold = 0;
    for ago in (0..DAYS).rev() {
        let day = midnight - ago * DAY;
        // Half past eight until seven; today until now.
        let (from, until) = if ago == 0 {
            (day.max(now - 10 * HOUR), now - 60_000)
        } else {
            (day + 8 * HOUR + HOUR / 2, day + 19 * HOUR)
        };
        clock.go_to(from);
        drawer
            .open(owner, Money::from_minor(500_000))
            .await
            .map_err(failed("opening the drawer"))?;
        // Saturdays and Sundays are busy, and so is the end of the month.
        let weekday = (day + AHEAD).div_euclid(DAY).rem_euclid(7);
        let busy = if weekday == 2 || weekday == 3 { 10 } else { 0 };
        let customers = i64::try_from(12 + busy + numbers.below(9))?;
        for n in 0..customers {
            clock.go_to(from + (until - from) * (n + 1) / (customers + 1));
            serve(owner, &carts, &checkout, goods, numbers).await?;
            sold += 1;
        }
        if ago > 0 {
            clock.go_to(until + HOUR / 4);
            let expected = in_the_drawer(&drawer, owner).await?;
            drawer
                .close(owner, expected, &[], None)
                .await
                .map_err(failed("closing the drawer"))?;
        }
    }
    clock.go_to(now);
    Ok(sold)
}

/// What the count comes to: nobody is shown it before the drawer is closed.
async fn in_the_drawer(drawer: &CashService, owner: &CommandContext) -> Result<Money> {
    let session = drawer
        .cash
        .open_cash_session(owner.register.register_id)
        .await?
        .context("the drawer is open")?;
    let totals = drawer.cash.cash_session_totals(session.id).await?;
    Ok(totals.expected_cash(session.opening_float)?)
}

fn now() -> Result<i64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(i64::try_from(since.as_millis())?)
}

/// One customer: one to five things, paid in cash three times out of five.
async fn serve(
    owner: &CommandContext,
    carts: &CartService,
    checkout: &CheckoutService,
    goods: &[Product],
    numbers: &mut Rng,
) -> Result<()> {
    for _ in 0..=numbers.below(4) {
        // The first on the shelf sell best.
        let most = u64::try_from(goods.len())?;
        let at = numbers.below(most).min(numbers.below(most));
        let product = &goods[usize::try_from(at)?];
        let some = numbers.below(u64::try_from(product.variants.len())?);
        let variant = &product.variants[usize::try_from(some)?];
        let milli = if product.unit == Unit::Ea {
            1_000 * (1 + i64::try_from(numbers.below(5) / 3)?)
        } else {
            250 * (1 + i64::try_from(numbers.below(6))?)
        };
        carts
            .add_variant(
                owner,
                variant.id,
                Some(Quantity::from_milli(milli)),
                AddVia::Search,
            )
            .await
            .map_err(failed("adding an item"))?;
    }
    let view = carts.current(owner).await.map_err(failed("reading the cart"))?;
    let kind = match numbers.below(10) {
        0..=5 => TenderKind::Cash,
        6 | 7 => TenderKind::CardExternal,
        8 => TenderKind::QrExternal,
        _ => TenderKind::BankTransferExternal,
    };
    checkout
        .complete_sale(
            owner,
            CompleteSale {
                cart_id: view.cart.id,
                revision: view.cart.revision,
                tenders: vec![TenderInput {
                    kind,
                    amount: view.priced.total,
                    external_reference: None,
                }],
            },
        )
        .await
        .map_err(failed("completing a sale"))?;
    Ok(())
}

/// When a month of selling starts.
pub fn first_day() -> Result<Timestamp> {
    Ok(Timestamp::from_millis(now()? - (DAYS + 1) * DAY))
}
