//! Deals: some of the same for one price, some free with some more, a set of things for one price.
//!
//! A deal is worked out as a discount on the lines it takes items from, with the deal's name.
//! Refunds, tax and reports then need no rules of their own: a line cost what it cost.
//!
//! - An item is in one deal at most, and the till takes what is best for the customer.
//! - A line whose price or discount somebody set, or whose price is on its label, is left alone.
//! - Only whole items count: of 3.2 kg, three.

use crate::pricing::PricingLine;
use crate::{ArithmeticError, BusinessDate, DealId, ErrorCode, HasErrorCode, Money, ProductId, allocate};
use serde::{Deserialize, Serialize};

pub const LONGEST_NAME: usize = 60;
pub const MOST_ITEMS: usize = 500;
/// The most items one deal takes together.
const MOST_TOGETHER: u32 = 1_000;

/// A product in a deal: any variant of it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DealItem {
    pub product_id: ProductId,
    /// How many of it a set holds. One in the other deals, where any will do.
    pub quantity: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Offer {
    /// Any `quantity` of the products for `price`: "3 for 500".
    ForPrice { quantity: u32, price: Money },
    /// With every `buy`, `free` more: "buy 2, get 1 free". The cheapest are free.
    BuyGet { buy: u32, free: u32 },
    /// All of the products together for `price`.
    Set { price: Money },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deal {
    pub id: DealId,
    pub name: String,
    pub offer: Offer,
    pub items: Vec<DealItem>,
    /// The first and the last day; none: no limit.
    pub first_day: Option<BusinessDate>,
    pub last_day: Option<BusinessDate>,
    pub active: bool,
    pub version: u64,
}

/// What someone wants a deal to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DealInput {
    pub name: String,
    pub offer: Offer,
    pub items: Vec<DealItem>,
    pub first_day: Option<BusinessDate>,
    pub last_day: Option<BusinessDate>,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DealError {
    #[error("a deal needs a name")]
    NoName,
    #[error("a deal's name is at most {LONGEST_NAME} characters")]
    NameTooLong,
    #[error("choose the products of the deal")]
    NoItems,
    #[error("a deal has at most {MOST_ITEMS} products")]
    TooManyItems,
    #[error("a product can be in a deal once")]
    ItemTwice,
    #[error("a deal takes 2 to {MOST_TOGETHER} items together")]
    HowMany,
    #[error("a deal's price cannot be negative")]
    NegativePrice,
    #[error("a deal ends on or after its first day")]
    EndsBeforeItStarts,
    #[error("that deal does not exist")]
    NotFound,
}

impl HasErrorCode for DealError {
    fn error_code(&self) -> ErrorCode {
        ErrorCode::ValidationFailed
    }
}

impl DealInput {
    pub fn checked(mut self) -> Result<Self, DealError> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || self.name.chars().all(char::is_control) {
            return Err(DealError::NoName);
        }
        if self.name.chars().count() > LONGEST_NAME {
            return Err(DealError::NameTooLong);
        }
        if self.items.is_empty() {
            return Err(DealError::NoItems);
        }
        if self.items.len() > MOST_ITEMS {
            return Err(DealError::TooManyItems);
        }
        for (i, item) in self.items.iter().enumerate() {
            if self.items[..i].iter().any(|x| x.product_id == item.product_id) {
                return Err(DealError::ItemTwice);
            }
        }
        let is_set = matches!(self.offer, Offer::Set { .. });
        if !is_set {
            for item in &mut self.items {
                item.quantity = 1;
            }
        }
        let (together, price) = match self.offer {
            Offer::ForPrice { quantity, price } => (Some(quantity), price),
            Offer::BuyGet { buy: 0, .. } | Offer::BuyGet { free: 0, .. } => (None, Money::ZERO),
            Offer::BuyGet { buy, free } => (buy.checked_add(free), Money::ZERO),
            Offer::Set { price } => (
                self.items.iter().try_fold(0u32, |a, i| {
                    (i.quantity > 0).then(|| a.checked_add(i.quantity))?
                }),
                price,
            ),
        };
        if !together.is_some_and(|n| (2..=MOST_TOGETHER).contains(&n)) {
            return Err(DealError::HowMany);
        }
        if price.is_negative() {
            return Err(DealError::NegativePrice);
        }
        if let (Some(first), Some(last)) = (self.first_day, self.last_day)
            && last < first
        {
            return Err(DealError::EndsBeforeItStarts);
        }
        Ok(self)
    }
}

impl Deal {
    /// Whether it holds on `day`.
    pub fn holds(&self, day: BusinessDate) -> bool {
        self.active
            && self.first_day.is_none_or(|first| first <= day)
            && self.last_day.is_none_or(|last| day <= last)
    }

    fn wants(&self, product: ProductId) -> Option<u32> {
        self.items
            .iter()
            .find(|i| i.product_id == product)
            .map(|i| i.quantity)
    }
}

/// What a product in a deal sells for and costs, as far as anybody entered it: the least any of its
/// variants sells for, and the most one costs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Worth {
    pub price: Option<Money>,
    pub cost: Option<Money>,
}

impl Deal {
    /// Whether some way of using it sells for less than the goods cost.
    pub fn sells_below_cost(&self, worth: impl Fn(ProductId) -> Worth) -> bool {
        let times = |m: Option<Money>, n: u32| m.map_or(0, |m| i128::from(m.minor()) * i128::from(n));
        let price = |m: Money| i128::from(m.minor());
        match self.offer {
            Offer::ForPrice { quantity, price: p } => self
                .items
                .iter()
                .any(|i| times(worth(i.product_id).cost, quantity) > price(p)),
            Offer::BuyGet { buy, free } => self.items.iter().any(|i| {
                let w = worth(i.product_id);
                w.price.is_some() && times(w.cost, buy.saturating_add(free)) > times(w.price, buy)
            }),
            Offer::Set { price: p } => {
                let costs: i128 = self
                    .items
                    .iter()
                    .map(|i| times(worth(i.product_id).cost, i.quantity))
                    .sum();
                costs > price(p)
            }
        }
    }
}

/// What deals take off a line, and what they are called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineDeal {
    pub name: String,
    pub amount: Money,
}

/// The items of a line that can be in a deal.
#[derive(Clone, Copy, Debug)]
struct Open {
    line: usize,
    product: ProductId,
    price: i64,
    left: i64,
}

/// What one way of using the deals takes off each line.
#[derive(Clone, Debug, Default)]
struct Use {
    /// (line, deal, amount off)
    off: Vec<(usize, usize, i64)>,
    saved: i64,
}

/// Tries of fewer of a deal than fit: two deals on the same items ("2 for", "3 for") share seven
/// of them best when the larger one leaves some.
const FEWER: i64 = 4;
/// As many deals on one cart as every order is tried for; there are more on hardly any.
const EVERY_ORDER: usize = 4;

/// What the deals take off each line.
///
/// # Errors
/// An amount is out of range.
pub fn work_out(lines: &[PricingLine], deals: &[Deal]) -> Result<Vec<Option<LineDeal>>, ArithmeticError> {
    let mut out = vec![None; lines.len()];
    if deals.is_empty() {
        return Ok(out);
    }
    let mut open: Vec<Open> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            !l.price_overridden
                && l.line_discount.is_none()
                && l.fixed_gross.is_none()
                && l.unit_price.minor() > 0
        })
        .map(|(line, l)| Open {
            line,
            product: l.product_id,
            price: l.unit_price.minor(),
            left: l.quantity.milli() / 1000,
        })
        .filter(|o| o.left > 0)
        .collect();
    // The dearest first, and of the same price the line that came first.
    open.sort_by_key(|o| (std::cmp::Reverse(o.price), o.line));

    // The deals that give something here, the best first.
    let mut fit = Vec::new();
    for (i, deal) in deals.iter().enumerate() {
        let mut used = Use::default();
        apply(&mut open.clone(), deal, i, i64::MAX, &mut used)?;
        if used.saved > 0 {
            fit.push((i, used.saved));
        }
    }
    fit.sort_by_key(|(i, saved)| (std::cmp::Reverse(*saved), *i));
    let fit: Vec<usize> = fit.into_iter().map(|(i, _)| i).collect();

    let mut best = Use::default();
    for order in orders(&fit) {
        for fewer in 0..=if order.len() > 1 { FEWER } else { 0 } {
            let mut left = open.clone();
            let mut used = Use::default();
            for (n, &i) in order.iter().enumerate() {
                let most = if n == 0 && fewer > 0 {
                    let mut all = Use::default();
                    let times = apply(&mut open.clone(), &deals[i], i, i64::MAX, &mut all)?;
                    times - fewer
                } else {
                    i64::MAX
                };
                if most > 0 {
                    apply(&mut left, &deals[i], i, most, &mut used)?;
                }
            }
            if used.saved > best.saved {
                best = used;
            }
        }
    }
    // Named in the order the shop has them.
    best.off.sort_by_key(|(line, deal, _)| (*line, *deal));
    let mut last = None;
    for (line, deal, amount) in best.off {
        let amount = Money::from_minor(amount);
        let name = &deals[deal].name;
        match &mut out[line] {
            None => {
                out[line] = Some(LineDeal {
                    name: name.clone(),
                    amount,
                });
            }
            Some(had) => {
                had.amount = had.amount.checked_add(amount)?;
                if last != Some((line, deal)) {
                    had.name = format!("{} + {name}", had.name);
                }
            }
        }
        last = Some((line, deal));
    }
    Ok(out)
}

/// The orders to use the deals in: each of them, or with many, each deal first in turn.
fn orders(fit: &[usize]) -> Vec<Vec<usize>> {
    if fit.len() > EVERY_ORDER {
        return (0..fit.len().min(2 * EVERY_ORDER))
            .map(|first| {
                let mut order = vec![fit[first]];
                order.extend(fit.iter().filter(|i| **i != fit[first]));
                order
            })
            .collect();
    }
    let mut all = vec![Vec::new()];
    for _ in 0..fit.len() {
        all = all
            .into_iter()
            .flat_map(|order: Vec<usize>| {
                fit.iter()
                    .filter(|i| !order.contains(i))
                    .map(|i| {
                        let mut next = order.clone();
                        next.push(*i);
                        next
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    all
}

/// Uses `deal` up to `most` times on what is left, while it saves something. Returns how often.
fn apply(
    open: &mut [Open],
    deal: &Deal,
    i: usize,
    most: i64,
    used: &mut Use,
) -> Result<i64, ArithmeticError> {
    let mut times = 0;
    while times < most {
        // The items of the next use, the dearest first: (place in `open`, how many).
        let Some(taken) = next(open, deal) else { break };
        // While one line gives everything, all of its uses at once.
        let alike = taken
            .iter()
            .map(|(at, n)| open[*at].left / n)
            .min()
            .unwrap_or(1)
            .min(most - times)
            .max(1);
        let alike = if spans_lines(open, deal, &taken) { 1 } else { alike };
        let off = saving(open, deal, &taken)?;
        let once: i64 = off.iter().sum();
        if once <= 0 {
            break;
        }
        for ((at, n), off) in taken.iter().zip(off) {
            let all = off.checked_mul(alike).ok_or(ArithmeticError::Overflow)?;
            if all > 0 {
                used.off.push((open[*at].line, i, all));
            }
            used.saved = used.saved.checked_add(all).ok_or(ArithmeticError::Overflow)?;
            open[*at].left -= n * alike;
        }
        times += alike;
    }
    Ok(times)
}

/// Whether what a use takes of some kind comes from several lines, so that the next one differs.
fn spans_lines(open: &[Open], deal: &Deal, taken: &[(usize, i64)]) -> bool {
    match deal.offer {
        Offer::Set { .. } => taken.iter().enumerate().any(|(k, (at, _))| {
            taken[..k]
                .iter()
                .any(|(b, _)| open[*b].product == open[*at].product)
        }),
        _ => taken.len() > 1,
    }
}

fn next(open: &[Open], deal: &Deal) -> Option<Vec<(usize, i64)>> {
    let pick = |mut need: i64, of: &dyn Fn(&Open) -> bool| {
        let mut taken = Vec::new();
        for (at, o) in open.iter().enumerate().filter(|(_, o)| o.left > 0 && of(o)) {
            let n = o.left.min(need);
            taken.push((at, n));
            need -= n;
            if need == 0 {
                return Some(taken);
            }
        }
        None
    };
    let any = |o: &Open| deal.wants(o.product).is_some();
    match deal.offer {
        Offer::ForPrice { quantity, .. } => pick(i64::from(quantity), &any),
        Offer::BuyGet { buy, free } => pick(i64::from(buy) + i64::from(free), &any),
        Offer::Set { .. } => {
            let mut all = Vec::new();
            for item in &deal.items {
                all.extend(pick(i64::from(item.quantity), &|o| o.product == item.product_id)?);
            }
            Some(all)
        }
    }
}

/// What one use takes off each of the lines it takes from.
fn saving(open: &[Open], deal: &Deal, taken: &[(usize, i64)]) -> Result<Vec<i64>, ArithmeticError> {
    let cost = |(at, n): &(usize, i64)| {
        open[*at]
            .price
            .checked_mul(*n)
            .map(Money::from_minor)
            .ok_or(ArithmeticError::Overflow)
    };
    match deal.offer {
        Offer::ForPrice { price, .. } | Offer::Set { price } => {
            let costs = taken.iter().map(cost).collect::<Result<Vec<_>, _>>()?;
            let off = Money::checked_sum(costs.iter().copied())?.checked_sub(price)?;
            if off.minor() <= 0 {
                return Ok(vec![0; taken.len()]);
            }
            Ok(allocate(off, &costs)?.into_iter().map(Money::minor).collect())
        }
        Offer::BuyGet { free, .. } => {
            // The cheapest come last.
            let mut free = i64::from(free);
            let mut off = vec![0; taken.len()];
            for (k, (at, n)) in taken.iter().enumerate().rev() {
                let here = free.min(*n);
                off[k] = open[*at]
                    .price
                    .checked_mul(here)
                    .ok_or(ArithmeticError::Overflow)?;
                free -= here;
            }
            Ok(off)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::{Discount, PricingPolicy, TaxMode, price_cart};
    use crate::{CartLineId, Quantity, RatePpm, UuidV7Generator};
    use proptest::prelude::*;

    fn product() -> ProductId {
        ProductId::generate(&UuidV7Generator)
    }

    fn line(product_id: ProductId, price: i64, quantity: i64) -> PricingLine {
        PricingLine {
            line_id: CartLineId::generate(&UuidV7Generator),
            product_id,
            quantity: Quantity::from_milli(quantity * 1000),
            unit_price: Money::from_minor(price),
            price_overridden: false,
            line_discount: None,
            taxes: vec![],
            fixed_gross: None,
        }
    }

    fn deal(name: &str, offer: Offer, items: &[(ProductId, u32)]) -> Deal {
        Deal {
            id: DealId::generate(&UuidV7Generator),
            name: name.into(),
            offer,
            items: items
                .iter()
                .map(|(product_id, quantity)| DealItem {
                    product_id: *product_id,
                    quantity: *quantity,
                })
                .collect(),
            first_day: None,
            last_day: None,
            active: true,
            version: 1,
        }
    }

    fn for_price(quantity: u32, price: i64) -> Offer {
        Offer::ForPrice {
            quantity,
            price: Money::from_minor(price),
        }
    }

    fn off(lines: &[PricingLine], deals: &[Deal]) -> Vec<i64> {
        work_out(lines, deals)
            .unwrap()
            .iter()
            .map(|d| d.as_ref().map_or(0, |d| d.amount.minor()))
            .collect()
    }

    #[test]
    fn a_deal_that_loses_money_is_known() {
        let (tea, mug, unknown) = (product(), product(), product());
        let worth = |p: ProductId| {
            let m = |minor| Some(Money::from_minor(minor));
            match p {
                p if p == tea => Worth {
                    price: m(100),
                    cost: m(60),
                },
                p if p == mug => Worth {
                    price: m(500),
                    cost: m(300),
                },
                _ => Worth::default(),
            }
        };
        let loses = |offer, items: &[(ProductId, u32)]| deal("x", offer, items).sells_below_cost(worth);
        assert!(!loses(for_price(3, 180), &[(tea, 1)]));
        assert!(loses(for_price(3, 179), &[(tea, 1)]));
        // One of its products is enough.
        assert!(loses(for_price(2, 200), &[(tea, 1), (mug, 1)]));
        let free = |buy, free| Offer::BuyGet { buy, free };
        assert!(!loses(free(2, 1), &[(tea, 1)]));
        assert!(loses(free(1, 1), &[(tea, 1)]));
        let set = |minor| Offer::Set {
            price: Money::from_minor(minor),
        };
        assert!(!loses(set(420), &[(tea, 2), (mug, 1)]));
        assert!(loses(set(419), &[(tea, 2), (mug, 1)]));
        // Nobody entered what it costs.
        assert!(!loses(for_price(3, 1), &[(unknown, 1)]));
        assert!(!loses(free(1, 1), &[(unknown, 1)]));
    }

    #[test]
    fn three_for_a_price_as_often_as_it_fits() {
        let soap = product();
        let d = [deal("3 for 5.00", for_price(3, 500), &[(soap, 1)])];
        for (n, expected) in [(2, 0), (3, 100), (5, 100), (6, 200), (7, 200)] {
            assert_eq!(off(&[line(soap, 200, n)], &d), [expected], "{n}");
        }
        // Dearer than the items themselves: no deal.
        assert_eq!(off(&[line(soap, 150, 3)], &d), [0]);
        assert_eq!(off(&[line(product(), 200, 9)], &d), [0]);
    }

    #[test]
    fn any_of_the_products_together_and_the_saving_is_shared() {
        let (a, b) = (product(), product());
        let d = [deal("Any 3 for 5.00", for_price(3, 500), &[(a, 1), (b, 1)])];
        // 3.00 + 3.00 + 1.00 = 7.00: 2.00 off, by what they cost.
        assert_eq!(off(&[line(a, 300, 2), line(b, 100, 1)], &d), [171, 29]);
    }

    #[test]
    fn the_cheapest_is_free() {
        let (a, b) = (product(), product());
        let d = [deal(
            "Buy 2, get 1 free",
            Offer::BuyGet { buy: 2, free: 1 },
            &[(a, 1), (b, 1)],
        )];
        assert_eq!(off(&[line(a, 300, 2), line(b, 100, 1)], &d), [0, 100]);
        assert_eq!(off(&[line(a, 300, 1), line(b, 100, 1)], &d), [0, 0]);
        // Six: the third dearest and the sixth.
        assert_eq!(off(&[line(a, 300, 3), line(b, 100, 3)], &d), [300, 100]);
        assert_eq!(off(&[line(a, 300, 3_000)], &d), [300_000]);
    }

    #[test]
    fn a_set_needs_all_of_it() {
        let (tea, cup) = (product(), product());
        let d = [deal(
            "Tea for two",
            Offer::Set {
                price: Money::from_minor(1_000),
            },
            &[(tea, 1), (cup, 2)],
        )];
        assert_eq!(off(&[line(tea, 600, 1), line(cup, 300, 1)], &d), [0, 0]);
        assert_eq!(off(&[line(tea, 600, 1), line(cup, 300, 2)], &d), [100, 100]);
        assert_eq!(off(&[line(tea, 600, 5), line(cup, 300, 5)], &d), [200, 200]);
    }

    #[test]
    fn what_somebody_priced_is_left_alone() {
        let soap = product();
        let d = [deal("3 for 5.00", for_price(3, 500), &[(soap, 1)])];
        let mut mine = line(soap, 200, 3);
        mine.price_overridden = true;
        assert_eq!(off(&[mine], &d), [0]);
        let mut mine = line(soap, 200, 3);
        mine.line_discount = Some(Discount::percent(RatePpm::new(1).unwrap()));
        assert_eq!(off(&[mine], &d), [0]);
        let mut label = line(soap, 200, 3);
        label.fixed_gross = Some(Money::from_minor(600));
        assert_eq!(off(&[label], &d), [0]);
        // Of 3.2 kg, three.
        let mut kilos = line(soap, 200, 3);
        kilos.quantity = Quantity::from_milli(3_200);
        assert_eq!(off(&[kilos], &d), [100]);
    }

    #[test]
    fn an_item_is_in_one_deal_and_the_best_is_taken() {
        let soap = product();
        let two = deal("2 for 3.50", for_price(2, 350), &[(soap, 1)]);
        let three = deal("3 for 4.80", for_price(3, 480), &[(soap, 1)]);
        let d = [two, three];
        // 2.00 each: 0.50 off two, 1.20 off three.
        for (n, best) in [
            (2, 50),
            (3, 120),
            (4, 120),
            (5, 170),
            (6, 240),
            (7, 240),
            (8, 290),
        ] {
            assert_eq!(off(&[line(soap, 200, n)], &d), [best], "{n}");
        }
        let said = work_out(&[line(soap, 200, 5)], &d).unwrap();
        assert_eq!(said[0].as_ref().unwrap().name, "2 for 3.50 + 3 for 4.80");
    }

    #[test]
    fn days_and_what_a_deal_must_be() {
        let mut d = deal("x", for_price(3, 500), &[(product(), 1)]);
        let day = |s: &str| -> BusinessDate { s.parse().unwrap() };
        d.first_day = Some(day("2026-04-01"));
        d.last_day = Some(day("2026-04-30"));
        for (on, holds) in [
            ("2026-03-31", false),
            ("2026-04-01", true),
            ("2026-04-30", true),
            ("2026-05-01", false),
        ] {
            assert_eq!(d.holds(day(on)), holds, "{on}");
        }
        d.active = false;
        assert!(!d.holds(day("2026-04-10")));

        let input = |name: &str, offer, items: Vec<(ProductId, u32)>| {
            DealInput {
                name: name.into(),
                offer,
                items: deal("", offer, &items).items,
                first_day: None,
                last_day: None,
                active: true,
            }
            .checked()
        };
        let p = product();
        let set = Offer::Set { price: Money::ZERO };
        assert_eq!(
            input(" 3 for 5 ", for_price(3, 5), vec![(p, 7)]).unwrap().items[0].quantity,
            1
        );
        for (got, why) in [
            (input(" ", for_price(3, 5), vec![(p, 1)]), DealError::NoName),
            (input("x", for_price(3, 5), vec![]), DealError::NoItems),
            (
                input("x", for_price(3, 5), vec![(p, 1), (p, 1)]),
                DealError::ItemTwice,
            ),
            (input("x", for_price(1, 5), vec![(p, 1)]), DealError::HowMany),
            (
                input("x", for_price(3, -5), vec![(p, 1)]),
                DealError::NegativePrice,
            ),
            (
                input("x", Offer::BuyGet { buy: 2, free: 0 }, vec![(p, 1)]),
                DealError::HowMany,
            ),
            (input("x", set, vec![(p, 1)]), DealError::HowMany),
            (input("x", set, vec![(p, 0), (product(), 2)]), DealError::HowMany),
        ] {
            assert_eq!(got.unwrap_err(), why);
        }
    }

    /// The best of every way there is to use the deals, one use at a time.
    fn exhaustive(open: &[Open], deals: &[Deal]) -> i64 {
        let mut best = 0;
        for (i, d) in deals.iter().enumerate() {
            let mut left = open.to_vec();
            let mut used = Use::default();
            if apply(&mut left, d, i, 1, &mut used).unwrap() > 0 {
                best = best.max(used.saved + exhaustive(&left, deals));
            }
        }
        best
    }

    fn arb_offer() -> impl Strategy<Value = Offer> {
        prop_oneof![
            (2u32..5, 50i64..900).prop_map(|(quantity, price)| Offer::ForPrice {
                quantity,
                price: Money::from_minor(price)
            }),
            (1u32..4, 1u32..3).prop_map(|(buy, free)| Offer::BuyGet { buy, free }),
            (50i64..900).prop_map(|price| Offer::Set {
                price: Money::from_minor(price)
            }),
        ]
    }

    proptest! {
        /// Two deals that compete for the same items: as good as trying everything.
        #[test]
        fn two_deals_are_used_as_well_as_can_be(
            offers in proptest::collection::vec(arb_offer(), 1..3),
            prices in proptest::collection::vec((50i64..400, 1i64..5), 2..4),
        ) {
            let products: Vec<ProductId> = prices.iter().map(|_| product()).collect();
            let items: Vec<_> = products.iter().map(|p| (*p, 1)).collect();
            let deals: Vec<Deal> = offers.iter().map(|o| deal("d", *o, &items)).collect();
            let lines: Vec<PricingLine> =
                prices.iter().zip(&products).map(|((price, n), p)| line(*p, *price, *n)).collect();
            let mut open: Vec<Open> = lines.iter().enumerate().map(|(i, l)| Open {
                line: i, product: l.product_id, price: l.unit_price.minor(), left: l.quantity.milli() / 1000,
            }).collect();
            open.sort_by_key(|o| (std::cmp::Reverse(o.price), o.line));
            let got: i64 = off(&lines, &deals).iter().sum();
            let best = exhaustive(&open, &deals);
            // Within a hundredth of the best there is, and never more.
            prop_assert!(got <= best && got * 100 >= best * 99, "{got} of {best}");
        }

        /// A deal never takes more off a line than it costs, and adds up in the bill.
        #[test]
        fn deals_add_up_in_the_bill(
            offers in proptest::collection::vec(arb_offer(), 1..7),
            prices in proptest::collection::vec((0i64..400, 1i64..60), 1..9),
        ) {
            let products: Vec<ProductId> = prices.iter().map(|_| product()).collect();
            let items: Vec<_> = products.iter().map(|p| (*p, 1)).collect();
            let mut policy = PricingPolicy::new(TaxMode::Inclusive);
            policy.deals = offers
                .iter()
                .map(|o| deal("d", *o, &items))
                .filter(|d| DealInput {
                    name: d.name.clone(), offer: d.offer, items: d.items.clone(),
                    first_day: None, last_day: None, active: true,
                }.checked().is_ok())
                .collect();
            let lines: Vec<PricingLine> =
                prices.iter().zip(&products).map(|((price, n), p)| line(*p, *price, *n)).collect();
            let bill = price_cart(&lines, None, &policy).unwrap();
            for l in &bill.lines {
                prop_assert!(!l.line_discount.is_negative() && l.line_discount <= l.gross);
                prop_assert_eq!(l.deal.is_some(), l.line_discount.minor() > 0);
            }
            prop_assert_eq!(
                bill.total.minor(),
                bill.subtotal.minor() - bill.line_discount_total.minor()
            );
        }
    }
}
