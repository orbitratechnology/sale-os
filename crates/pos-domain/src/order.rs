//! What a restaurant or a cafe keeps with a bill (POS-021 to POS-025): the table it is for, a number to
//! call out, notes and extras on an item, what the kitchen has been told, and a bill split between
//! people. All of it is on the [`Cart`]; none of it changes what anything costs.

use crate::cart::{Cart, CartError, CartLine};
use crate::catalog::Unit;
use crate::{CartLineId, IdGenerator, ProductId, Quantity};
use serde::{Deserialize, Serialize};

/// The longest name of a table and the longest note on an item, in characters.
pub const MAX_TABLE_NAME: usize = 24;
pub const MAX_NOTE: usize = 80;

/// Whether a table is called by a number: "Table 4". One with a name of its own, such as "Garden 1",
/// is called by that alone.
pub fn is_numbered(table: &str) -> bool {
    table.starts_with(|c: char| c.is_ascii_digit())
}

/// The restaurant's side of a cart. A shop without tables and a kitchen never has one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// Eaten elsewhere: packed, and without the service charge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub takeaway: bool,
    /// Called out and printed on the ticket and the receipt. It starts again at 1 every day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// What the kitchen has been told so far.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<Dish>,
    /// The total on the bill the guests were given; another total now means that it is an old one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bill: Option<crate::Money>,
}

impl Order {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// One item as the kitchen makes it: with what goes on it and what was asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dish {
    /// The line it is on. After a split it is on another cart's.
    pub line: CartLineId,
    /// Says which printer it goes to.
    pub product: ProductId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_name: Option<String>,
    /// Such as "Large".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub unit: Unit,
    pub quantity: Quantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<DishExtra>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DishExtra {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_name: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// On each one of the dish.
    pub each: Quantity,
}

impl Dish {
    /// The same thing to cook, however many.
    fn is_made_like(&self, other: &Self) -> bool {
        self.product == other.product
            && self.label == other.label
            && self.note == other.note
            && self.extras == other.extras
    }
}

/// What the kitchen has to hear.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// It is not wanted any more.
    pub cancelled: bool,
    pub dish: Dish,
}

/// What changed since the kitchen was last told, in the order of the bill; what was taken off the
/// bill comes first, before anybody starts on it. An item whose note or extras changed is cancelled
/// and ordered again: "no onion" after the pan is on the fire is another dish.
pub fn changes(sent: &[Dish], now: &[Dish]) -> Vec<Change> {
    let mut out: Vec<Change> = sent
        .iter()
        .filter(|s| !now.iter().any(|n| n.line == s.line))
        .map(|s| Change {
            cancelled: true,
            dish: s.clone(),
        })
        .collect();
    for dish in now {
        let whole = |cancelled: bool, dish: &Dish| Change {
            cancelled,
            dish: dish.clone(),
        };
        let some = |cancelled: bool, dish: &Dish, quantity: i64| Change {
            cancelled,
            dish: Dish {
                quantity: Quantity::from_milli(quantity),
                ..dish.clone()
            },
        };
        match sent.iter().find(|s| s.line == dish.line) {
            None => out.push(whole(false, dish)),
            Some(s) if s.quantity == dish.quantity && s.is_made_like(dish) => {}
            // What is weighed is one piece: another weight is another piece.
            Some(s) if s.is_made_like(dish) && !dish.unit.allows_fraction() => {
                let more = dish.quantity.milli() - s.quantity.milli();
                out.push(if more > 0 {
                    some(false, dish, more)
                } else {
                    some(true, s, -more)
                });
            }
            Some(s) => {
                out.push(whole(true, s));
                out.push(whole(false, dish));
            }
        }
    }
    out
}

fn clean(text: &str, longest: usize, what: &'static str) -> Result<Option<String>, CartError> {
    // One line on paper.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > longest {
        return Err(CartError::TooLong { what, longest });
    }
    Ok(Some(text).filter(|t| !t.is_empty()))
}

impl Cart {
    /// What goes on an item: "extra cheese". It is an ordinary product with its own price, tax and
    /// stock, as many as there are of the item.
    pub fn extras_of(&self, line: CartLineId) -> impl Iterator<Item = &CartLine> {
        self.lines.iter().filter(move |l| l.extra_of == Some(line))
    }

    /// The items as the kitchen makes them.
    pub fn dishes(&self) -> Vec<Dish> {
        self.lines
            .iter()
            .filter(|l| l.extra_of.is_none())
            .map(|l| {
                let times = l.times().milli().max(1);
                Dish {
                    line: l.id,
                    product: l.variant.product_id,
                    name: l.variant.name.clone(),
                    other_name: l.variant.other_name.clone(),
                    label: l.variant.label.clone(),
                    unit: l.variant.unit,
                    quantity: l.quantity,
                    note: l.note.clone(),
                    extras: self
                        .extras_of(l.id)
                        .map(|x| DishExtra {
                            name: x.variant.name.clone(),
                            other_name: x.variant.other_name.clone(),
                            label: x.variant.label.clone(),
                            each: Quantity::from_milli(x.quantity.milli() / times * 1000),
                        })
                        .collect(),
                }
            })
            .collect()
    }

    /// What the kitchen has not heard yet.
    pub fn unsent(&self) -> Vec<Change> {
        changes(&self.order.sent, &self.dishes())
    }

    /// The kitchen knows the order as it stands. `number`: the order's, where it has none yet.
    pub fn mark_sent(&mut self, number: Option<u32>) -> Result<(), CartError> {
        self.ensure_open()?;
        self.order.sent = self.dishes();
        self.order.number = self.order.number.or(number);
        self.touch();
        Ok(())
    }

    /// Gives the order its number, such as for a cafe that calls it out.
    pub fn set_order_number(&mut self, number: u32) -> Result<(), CartError> {
        self.ensure_open()?;
        self.order.number = Some(number);
        self.touch();
        Ok(())
    }

    /// The guests were given a bill that says `total`.
    pub fn set_bill(&mut self, total: crate::Money) -> Result<(), CartError> {
        self.ensure_open()?;
        self.order.bill = Some(total);
        self.touch();
        Ok(())
    }

    /// Puts the order on a table, or takes it off (an empty name).
    pub fn set_table(&mut self, table: &str) -> Result<(), CartError> {
        self.ensure_open()?;
        self.order.table = clean(table, MAX_TABLE_NAME, "the name of a table")?;
        if self.order.table.is_some() && self.order.takeaway {
            self.order.takeaway = false;
            self.no_service_charge = false;
        }
        self.touch();
        Ok(())
    }

    /// To take away: it is on no table, and nobody serves it, so there is no service charge.
    pub fn set_takeaway(&mut self, on: bool) -> Result<(), CartError> {
        self.ensure_open()?;
        self.order.takeaway = on;
        self.no_service_charge = on;
        if on {
            self.order.table = None;
        }
        self.touch();
        Ok(())
    }

    /// "No onion", on one item. An item with a note never takes in others of its kind. Empty takes
    /// the note off.
    pub fn set_note(&mut self, line: CartLineId, note: &str) -> Result<(), CartError> {
        self.ensure_open()?;
        let note = clean(note, MAX_NOTE, "a note")?;
        let l = self.line_mut(line)?;
        if l.extra_of.is_some() {
            return Err(CartError::ExtraOfExtra);
        }
        l.note = note;
        self.touch();
        Ok(())
    }

    /// One more of `variant` on each of an item.
    pub fn add_extra(
        &mut self,
        of: CartLineId,
        variant: crate::cart::SellableVariant,
        via: crate::cart::AddVia,
        ids: &dyn IdGenerator,
    ) -> Result<CartLineId, CartError> {
        self.ensure_open()?;
        let at = self
            .lines
            .iter()
            .position(|l| l.id == of)
            .ok_or(CartError::LineNotFound)?;
        if self.lines[at].extra_of.is_some() {
            return Err(CartError::ExtraOfExtra);
        }
        if variant.unit.allows_fraction() {
            return Err(CartError::WeighedExtra);
        }
        let times = self.lines[at].times();
        let same = self.lines.iter_mut().find(|l| {
            l.extra_of == Some(of)
                && l.variant.variant_id == variant.variant_id
                && l.price_override.is_none()
                && l.line_discount.is_none()
        });
        let id = if let Some(l) = same {
            l.quantity = crate::cart::within(l.quantity.checked_add(times)?)?;
            l.variant = variant;
            l.id
        } else {
            let id = CartLineId::generate(ids);
            // Under its item, after the extras it has.
            let after = at + self.extras_of(of).count() + 1;
            let line = CartLine {
                extra_of: Some(of),
                ..CartLine::new(id, variant, times, via)
            };
            self.lines.insert(after.min(self.lines.len()), line);
            id
        };
        self.touch();
        Ok(id)
    }

    /// Takes some of the items onto a bill of their own, for people who pay apart. Extras go with
    /// their item, and what the kitchen has been told goes with it too, so nothing is cooked twice.
    /// The new cart is open; this one keeps the rest.
    pub fn split(
        &mut self,
        picks: &[(CartLineId, Quantity)],
        ids: &dyn IdGenerator,
    ) -> Result<Cart, CartError> {
        self.ensure_open()?;
        self.ensure_unpaid()?;
        if self.order_discount.as_ref().is_some_and(|d| d.is_fixed()) {
            return Err(CartError::SplitDiscount);
        }
        // Worked out on a copy: a refusal leaves the bill as it was.
        let mut rest = self.clone();
        let mut own = Cart::new(ids);
        own.wholesale = self.wholesale;
        own.no_service_charge = self.no_service_charge;
        own.order_discount = self.order_discount.clone();
        rest.order.bill = None;
        own.order = Order {
            sent: Vec::new(),
            ..rest.order.clone()
        };
        for (id, quantity) in picks.iter().filter(|(_, q)| !q.is_zero()) {
            let line = rest
                .lines
                .iter()
                .find(|l| l.id == *id)
                .cloned()
                .ok_or(CartError::LineNotFound)?;
            if line.extra_of.is_some() {
                return Err(CartError::ExtraOfExtra);
            }
            quantity.validate_for_unit(line.variant.unit.allows_fraction())?;
            if *quantity > line.quantity {
                return Err(CartError::SplitTooMany);
            }
            let part = *quantity < line.quantity;
            if part && (line.label.is_some() || line.variant.unit.allows_fraction()) {
                return Err(CartError::SplitWeighed);
            }
            let extras: Vec<CartLine> = rest.extras_of(*id).cloned().collect();
            if part
                && std::iter::once(&line)
                    .chain(&extras)
                    .any(|l| l.line_discount.as_ref().is_some_and(|d| d.is_fixed()))
            {
                return Err(CartError::SplitDiscount);
            }
            let new_id = CartLineId::generate(ids);
            let times = line.times().milli().max(1);
            let moved = CartLine {
                id: new_id,
                quantity: *quantity,
                ..line.clone()
            };
            let new_times = moved.times().milli();
            own.lines.push(moved);
            for extra in &extras {
                own.lines.push(CartLine {
                    id: CartLineId::generate(ids),
                    extra_of: Some(new_id),
                    quantity: Quantity::from_milli(extra.quantity.milli() / times * new_times),
                    ..extra.clone()
                });
            }
            if part {
                let left = Quantity::from_milli(line.quantity.milli() - quantity.milli());
                rest.set_quantity(*id, left)?;
            } else {
                rest.lines.retain(|l| l.id != *id && l.extra_of != Some(*id));
            }
            // As much of it as the kitchen knows goes along.
            if let Some(at) = rest.order.sent.iter().position(|s| s.line == *id) {
                let known = rest.order.sent[at].quantity;
                let along = known.min(*quantity);
                own.order.sent.push(Dish {
                    line: new_id,
                    quantity: along,
                    ..rest.order.sent[at].clone()
                });
                let stays = Quantity::from_milli(known.milli() - along.milli());
                if stays.is_zero() {
                    rest.order.sent.remove(at);
                } else {
                    rest.order.sent[at].quantity = stays;
                }
            }
        }
        if own.lines.is_empty() || rest.lines.is_empty() {
            return Err(CartError::SplitNothing);
        }
        own.touch();
        rest.revision = self.revision;
        rest.touch();
        *self = rest;
        Ok(own)
    }
}

impl CartLine {
    /// How many of its item a line holds: an extra comes on each. What is weighed is one piece.
    pub fn times(&self) -> Quantity {
        if self.variant.unit.allows_fraction() {
            Quantity::ONE
        } else {
            self.quantity
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cart::{AddVia, SellableVariant};
    use crate::catalog::{Look, ProductType};
    use crate::pricing::{Discount, PricedCart, PricingPolicy, TaxMode, TaxRateSnapshot, price_cart};
    use crate::{Money, RatePpm, TaxRateId, UuidV7Generator, VariantId};
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    const IDS: UuidV7Generator = UuidV7Generator;

    /// The same few things again and again, so that lines merge.
    struct Menu(Vec<SellableVariant>);

    impl Menu {
        fn new() -> Self {
            let vat = TaxRateSnapshot {
                id: TaxRateId::generate(&IDS),
                name: "VAT".into(),
                rate: RatePpm::new(180_000).unwrap(),
            };
            Self(
                [
                    ("Kottu", 85_000, Unit::Ea),
                    ("Burger", 125_050, Unit::Ea),
                    ("Lime juice", 35_000, Unit::Ea),
                    ("Prawns", 420_000, Unit::Kg),
                    ("Extra cheese", 10_000, Unit::Ea),
                    ("Fried egg", 8_050, Unit::Ea),
                ]
                .map(|(name, price, unit)| SellableVariant {
                    look: Look::from_name(name),
                    variant_id: VariantId::generate(&IDS),
                    product_id: ProductId::generate(&IDS),
                    name: name.into(),
                    label: String::new(),
                    sku: None,
                    unit,
                    price: Money::from_minor(price),
                    wholesale_price: None,
                    other_name: None,
                    taxes: vec![vat.clone()],
                    track_stock: true,
                    product_type: ProductType::Stock,
                    cost: None,
                })
                .into(),
            )
        }
        fn add(&self, cart: &mut Cart, what: usize, milli: i64) -> CartLineId {
            let before = cart.lines.len();
            let q = Quantity::from_milli(milli);
            cart.add(self.0[what].clone(), q, AddVia::QuickSelect, &IDS)
                .unwrap();
            if cart.lines.len() > before {
                return cart.lines[before].id;
            }
            let of = self.0[what].variant_id;
            cart.lines
                .iter()
                .rfind(|l| l.variant.variant_id == of)
                .unwrap()
                .id
        }
        fn extra(&self, cart: &mut Cart, of: CartLineId, what: usize) -> CartLineId {
            cart.add_extra(of, self.0[what].clone(), AddVia::QuickSelect, &IDS)
                .unwrap()
        }
    }

    fn told(changes: &[Change]) -> Vec<String> {
        changes
            .iter()
            .map(|c| {
                let d = &c.dish;
                let mut out = format!(
                    "{}{} {}",
                    if c.cancelled { "-" } else { "+" },
                    d.quantity.milli() / 1000,
                    d.name
                );
                for x in &d.extras {
                    out.push_str(&format!(" +{}", x.name));
                }
                if let Some(n) = &d.note {
                    out.push_str(&format!(" ({n})"));
                }
                out
            })
            .collect()
    }

    #[test]
    fn only_what_is_new_goes_to_the_kitchen() {
        let menu = Menu::new();
        let mut cart = Cart::new(&IDS);
        let kottu = menu.add(&mut cart, 0, 2_000);
        let juice = menu.add(&mut cart, 2, 1_000);
        assert_eq!(told(&cart.unsent()), ["+2 Kottu", "+1 Lime juice"]);
        cart.mark_sent(Some(27)).unwrap();
        assert!(cart.unsent().is_empty());
        assert_eq!(cart.order.number, Some(27));

        // One more, one fewer, one gone.
        cart.set_quantity(kottu, Quantity::from_milli(3_000)).unwrap();
        assert_eq!(told(&cart.unsent()), ["+1 Kottu"]);
        cart.set_quantity(kottu, Quantity::from_milli(1_000)).unwrap();
        cart.remove_line(juice).unwrap();
        assert_eq!(told(&cart.unsent()), ["-1 Lime juice", "-1 Kottu"]);
        cart.mark_sent(Some(99)).unwrap();
        assert_eq!(cart.order.number, Some(27), "an order keeps its number");

        // "No onion" after it was ordered: that is another dish.
        cart.set_note(kottu, "  no   onion ").unwrap();
        assert_eq!(told(&cart.unsent()), ["-1 Kottu", "+1 Kottu (no onion)"]);
        // The bill was cleared: all of it is cancelled.
        cart.clear(cart.revision).unwrap();
        assert_eq!(told(&cart.unsent()), ["-1 Kottu"]);
    }

    #[test]
    fn extras_stay_with_their_item() {
        let menu = Menu::new();
        let mut cart = Cart::new(&IDS);
        let burger = menu.add(&mut cart, 1, 2_000);
        let juice = menu.add(&mut cart, 2, 1_000);
        let cheese = menu.extra(&mut cart, burger, 4);
        menu.extra(&mut cart, burger, 5);
        let names = |c: &Cart| -> Vec<(String, i64)> {
            c.lines
                .iter()
                .map(|l| (l.variant.name.clone(), l.quantity.milli() / 1000))
                .collect()
        };
        let is = |all: &[(&str, i64)]| -> Vec<(String, i64)> {
            all.iter().map(|(n, q)| ((*n).to_owned(), *q)).collect()
        };
        assert_eq!(
            names(&cart),
            is(&[
                ("Burger", 2),
                ("Extra cheese", 2),
                ("Fried egg", 2),
                ("Lime juice", 1)
            ])
        );
        // Twice the cheese on each; three burgers.
        menu.extra(&mut cart, burger, 4);
        cart.set_quantity(burger, Quantity::from_milli(3_000)).unwrap();
        assert_eq!(names(&cart)[1], ("Extra cheese".to_owned(), 6));
        assert_eq!(cart.dishes()[0].extras[0].each, Quantity::from_milli(2_000));
        // Cheese on one of three: the kitchen could not tell which.
        assert_eq!(
            cart.set_quantity(cheese, Quantity::from_milli(4_000)),
            Err(CartError::ExtraQuantity)
        );
        // Another plain burger does not get the cheese, and a drink is no extra of an extra.
        menu.add(&mut cart, 1, 1_000);
        assert_eq!(names(&cart).last().unwrap(), &("Burger".to_owned(), 1));
        assert_eq!(cart.set_note(cheese, "x"), Err(CartError::ExtraOfExtra));
        assert_eq!(
            cart.add_extra(cheese, menu.0[2].clone(), AddVia::Search, &IDS),
            Err(CartError::ExtraOfExtra)
        );
        assert_eq!(
            cart.add_extra(juice, menu.0[3].clone(), AddVia::Search, &IDS),
            Err(CartError::WeighedExtra)
        );
        // Cheese bought by itself is no extra.
        menu.add(&mut cart, 4, 1_000);
        assert_eq!(cart.lines.last().unwrap().extra_of, None);
        cart.remove_line(burger).unwrap();
        assert_eq!(
            names(&cart),
            is(&[("Lime juice", 1), ("Burger", 1), ("Extra cheese", 1)])
        );
    }

    #[test]
    fn a_table_and_takeaway_exclude_each_other() {
        let mut cart = Cart::new(&IDS);
        cart.set_table(" Garden  4 ").unwrap();
        assert_eq!(cart.order.table.as_deref(), Some("Garden 4"));
        cart.set_takeaway(true).unwrap();
        assert_eq!(
            (cart.order.table.as_deref(), cart.no_service_charge),
            (None, true)
        );
        cart.set_table("7").unwrap();
        assert_eq!((cart.order.takeaway, cart.no_service_charge), (false, false));
        assert!(matches!(
            cart.set_table(&"x".repeat(25)),
            Err(CartError::TooLong { .. })
        ));
    }

    #[test]
    fn what_cannot_be_split_says_so_and_changes_nothing() {
        let menu = Menu::new();
        let mut cart = Cart::new(&IDS);
        let kottu = menu.add(&mut cart, 0, 2_000);
        let prawns = menu.add(&mut cart, 3, 1_250);
        let before = cart.clone();
        let q = Quantity::from_milli;
        for (picks, why) in [
            (vec![], CartError::SplitNothing),
            (
                vec![(kottu, q(2_000)), (prawns, q(1_250))],
                CartError::SplitNothing,
            ),
            (vec![(kottu, q(3_000))], CartError::SplitTooMany),
            (vec![(prawns, q(500))], CartError::SplitWeighed),
        ] {
            assert_eq!(cart.split(&picks, &IDS), Err(why));
        }
        cart.set_order_discount(Some(Discount::fixed(Money::from_minor(100))))
            .unwrap();
        assert_eq!(
            cart.split(&[(kottu, q(1_000))], &IDS),
            Err(CartError::SplitDiscount)
        );
        cart.set_order_discount(None).unwrap();
        assert_eq!(cart.lines, before.lines);
        // As a whole it can go.
        let own = cart.split(&[(prawns, q(1_250))], &IDS).unwrap();
        assert_eq!((own.lines.len(), cart.lines.len()), (1, 1));
    }

    fn priced(cart: &Cart) -> PricedCart {
        let policy = PricingPolicy::new(TaxMode::Inclusive);
        price_cart(&cart.pricing_lines(), cart.order_discount.as_ref(), &policy).unwrap()
    }

    /// How many of each thing, and of each dish as it is made.
    fn stock(carts: &[&Cart]) -> BTreeMap<VariantId, i64> {
        let mut out = BTreeMap::new();
        for l in carts.iter().flat_map(|c| &c.lines) {
            *out.entry(l.variant.variant_id).or_default() += l.quantity.milli();
        }
        out
    }
    fn heard(all: &[Change]) -> BTreeMap<String, i64> {
        let mut out: BTreeMap<String, i64> = BTreeMap::new();
        for c in all {
            let d = &c.dish;
            let sign = if c.cancelled { -1 } else { 1 };
            *out.entry(format!("{} {:?} {:?}", d.name, d.note, d.extras))
                .or_default() += sign * d.quantity.milli();
        }
        out.retain(|_, n| *n != 0);
        out
    }
    fn dishes(all: &[Dish]) -> BTreeMap<String, i64> {
        heard(
            &all.iter()
                .map(|d| Change {
                    cancelled: false,
                    dish: d.clone(),
                })
                .collect::<Vec<_>>(),
        )
    }

    #[derive(Clone, Debug)]
    enum Step {
        Add(usize, i64),
        Extra(usize, usize),
        Set(usize, i64),
        Remove(usize),
        Note(usize, bool),
        Send,
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            4 => (0usize..4, 1i64..4).prop_map(|(w, n)| Step::Add(w, n * 1_000)),
            2 => (0usize..9, 4usize..6).prop_map(|(l, w)| Step::Extra(l, w)),
            2 => (0usize..9, 1i64..6).prop_map(|(l, n)| Step::Set(l, n * 1_000)),
            1 => (0usize..9).prop_map(Step::Remove),
            1 => (0usize..9, any::<bool>()).prop_map(|(l, on)| Step::Note(l, on)),
            2 => Just(Step::Send),
        ]
    }

    /// Plays an evening on one bill. Refused steps change nothing; `kitchen` is told what is new.
    fn play(menu: &Menu, steps: &[Step], kitchen: &mut BTreeMap<String, i64>) -> Cart {
        let mut cart = Cart::new(&IDS);
        for s in steps {
            let line = |at: usize, c: &Cart| c.lines.get(at % c.lines.len().max(1)).map(|l| l.id);
            match *s {
                Step::Add(what, milli) => {
                    menu.add(&mut cart, what, milli);
                }
                Step::Extra(at, what) => {
                    if let Some(id) = line(at, &cart) {
                        let _ = cart.add_extra(id, menu.0[what].clone(), AddVia::Search, &IDS);
                    }
                }
                Step::Set(at, milli) => {
                    if let Some(id) = line(at, &cart) {
                        let _ = cart.set_quantity(id, Quantity::from_milli(milli));
                    }
                }
                Step::Remove(at) => {
                    if let Some(id) = line(at, &cart) {
                        cart.remove_line(id).unwrap();
                    }
                }
                Step::Note(at, on) => {
                    if let Some(id) = line(at, &cart) {
                        let _ = cart.set_note(id, if on { "no onion" } else { "" });
                    }
                }
                Step::Send => {
                    for (dish, n) in heard(&cart.unsent()) {
                        *kitchen.entry(dish).or_default() += n;
                    }
                    cart.mark_sent(Some(1)).unwrap();
                }
            }
        }
        kitchen.retain(|_, n| *n != 0);
        cart
    }

    proptest! {
        /// Whatever happens to a bill, the tickets add up to it once the last one is sent, and
        /// every extra is on an item, so many on each.
        #[test]
        fn the_tickets_add_up_to_the_bill(steps in prop::collection::vec(step(), 1..40)) {
            let menu = Menu::new();
            let mut kitchen = BTreeMap::new();
            let cart = play(&menu, &[steps, vec![Step::Send]].concat(), &mut kitchen);
            prop_assert_eq!(&kitchen, &dishes(&cart.dishes()));
            prop_assert!(cart.unsent().is_empty());
            for (at, l) in cart.lines.iter().enumerate() {
                if let Some(of) = l.extra_of {
                    let item = cart.lines[..at].iter().rfind(|l| l.extra_of.is_none()).unwrap();
                    prop_assert_eq!(item.id, of, "an extra stands under its item");
                    prop_assert_eq!(l.quantity.milli() % item.times().milli(), 0);
                }
            }
        }

        /// A split bill costs what the whole one did, takes the same from stock, and cooks nothing
        /// twice.
        #[test]
        fn split_bills_add_up(
            steps in prop::collection::vec(step(), 1..30),
            picks in prop::collection::vec((0usize..9, 1i64..4), 1..5),
        ) {
            let menu = Menu::new();
            let mut cart = play(&menu, &steps, &mut BTreeMap::new());
            let whole = cart.clone();
            let mut chosen: BTreeMap<CartLineId, Quantity> = BTreeMap::new();
            for (at, n) in picks {
                if let Some(l) = whole.lines.get(at % whole.lines.len().max(1)) {
                    chosen.insert(l.id, Quantity::from_milli(n * 1_000).min(l.quantity));
                }
            }
            let chosen: Vec<_> = chosen.into_iter().collect();
            match cart.split(&chosen, &IDS) {
                Err(_) => prop_assert_eq!(&cart, &whole),
                Ok(own) => {
                    prop_assert_eq!(stock(&[&cart, &own]), stock(&[&whole]));
                    let both = priced(&cart).total.checked_add(priced(&own).total).unwrap();
                    prop_assert_eq!(both, priced(&whole).total);
                    let mut left = heard(&cart.unsent());
                    for (dish, n) in heard(&own.unsent()) {
                        *left.entry(dish).or_default() += n;
                    }
                    left.retain(|_, n| *n != 0);
                    prop_assert_eq!(left, heard(&whole.unsent()));
                    prop_assert!(own.id != cart.id && !own.lines.is_empty() && !cart.lines.is_empty());
                }
            }
        }
    }
}
