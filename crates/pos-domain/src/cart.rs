//! The draft cart (E09-T01, POS-001..003, BAR-005). Local only, mutable, never synced
//! (ADR-009). Every mutation bumps `revision`; the UI sends the revision back with
//! destructive commands and completion so a stale screen cannot act on a changed cart.

use crate::catalog::Unit;
use crate::order::Order;
use crate::pricing::{Discount, PricingLine, TaxRateSnapshot};
use crate::quantity::QuantityError;
use crate::settlement::{SettlementError, TenderKind, clean_reference};
use crate::{
    ArithmeticError, CartId, CartLineId, ErrorCode, HasErrorCode, IdGenerator, Money, ProductId, Quantity,
    ScanEventId, VariantId,
};
use serde::{Deserialize, Serialize};

/// The most of one item a line can hold. Beyond what any counter sells, and below any barcode:
/// one that was scanned where a quantity was typed is refused.
pub const MOST_ON_A_LINE: Quantity = Quantity::from_milli(1_000_000 * 1000);

/// Everything needed to price and show a line without another lookup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SellableVariant {
    pub variant_id: VariantId,
    pub product_id: ProductId,
    pub name: String,
    pub label: String,
    pub sku: Option<String>,
    pub unit: Unit,
    pub price: Money,
    /// What it costs in a wholesale sale; `None`: the same.
    #[serde(default)]
    pub wholesale_price: Option<Money>,
    /// Its name in the shop's second language.
    #[serde(default)]
    pub other_name: Option<String>,
    pub taxes: Vec<TaxRateSnapshot>,
    pub track_stock: bool,
    /// Copied onto the sale line (POS-010).
    pub product_type: crate::catalog::ProductType,
    /// Cost at the time of sale, for margin reports later (REP-007).
    pub cost: Option<Money>,
    pub look: crate::catalog::Look,
}

impl SellableVariant {
    /// The catalogue's price for this kind of sale.
    pub fn catalogue_price(&self, wholesale: bool) -> Money {
        match self.wholesale_price {
            Some(price) if wholesale => price,
            _ => self.price,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AddVia {
    Scan { event_id: ScanEventId },
    Search,
    QuickSelect,
    ManualCode,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CartStatus {
    Open,
    Parked,
    Voided,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartLine {
    pub id: CartLineId,
    pub variant: SellableVariant,
    pub quantity: Quantity,
    pub price_override: Option<Money>,
    pub line_discount: Option<Discount>,
    pub added_via: AddVia,
    /// Scanned from a scale label (BAR-009): its weight or price came from the label, so the
    /// quantity cannot be changed and the line never merges with another.
    #[serde(default)]
    pub label: Option<CartLabel>,
    /// What was asked for with this item: "no onion" (POS-022).
    #[serde(default)]
    pub note: Option<String>,
    /// It goes on this item of the bill (POS-023).
    #[serde(default)]
    pub extra_of: Option<CartLineId>,
}

impl CartLine {
    pub fn new(id: CartLineId, variant: SellableVariant, quantity: Quantity, added_via: AddVia) -> Self {
        Self {
            id,
            variant,
            quantity,
            price_override: None,
            line_discount: None,
            added_via,
            label: None,
            note: None,
            extra_of: None,
        }
    }
}

/// What a scale label set on a line.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CartLabel {
    /// The quantity is the label's weight; the price is the shelf price per unit.
    Weight,
    /// The line costs exactly the label's price.
    Price { price: Money },
}

/// Money taken for a cart before its sale is complete: a card on another terminal, a part in
/// cash. Kept with the cart until the sale takes it over as a tender, or someone removes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedPayment {
    pub kind: TenderKind,
    /// Cash: what was handed over. Otherwise: what was charged.
    pub amount: Money,
    pub reference: Option<String>,
}

/// More ways to pay one bill than anyone has.
pub const MOST_PAYMENTS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cart {
    pub id: CartId,
    pub status: CartStatus,
    pub lines: Vec<CartLine>,
    pub order_discount: Option<Discount>,
    /// Sold at wholesale prices, where a product has one. Deals are for retail sales.
    #[serde(default)]
    pub wholesale: bool,
    /// Without the shop's service charge, such as for takeaway.
    #[serde(default)]
    pub no_service_charge: bool,
    #[serde(default)]
    pub payments: Vec<RecordedPayment>,
    /// The table, the order's number and what the kitchen knows.
    #[serde(default)]
    pub order: Order,
    pub revision: u64,
    pub void_reason: Option<String>,
}

/// What a mutation did, for the UI to highlight and for audit decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CartChange {
    LineAdded(CartLineId),
    QuantityIncreased { line: CartLineId, to: Quantity },
    QuantitySet(CartLineId),
    LineRemoved(CartLineId),
    DiscountChanged,
    PriceOverridden(CartLineId),
    Cleared { lines: usize },
    Voided,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CartError {
    #[error("the cart is not open")]
    NotOpen,
    #[error("cart line not found")]
    LineNotFound,
    #[error(transparent)]
    Quantity(#[from] QuantityError),
    #[error("the cart is empty")]
    Empty,
    #[error("the cart changed (revision {actual}, expected {expected}); refresh and try again")]
    RevisionMismatch { expected: u64, actual: u64 },
    #[error("a reason is required")]
    ReasonRequired,
    #[error("prices cannot be negative")]
    NegativePrice,
    #[error("a payment is recorded for this sale: remove it first")]
    PaymentsRecorded,
    #[error("a sale can have at most {MOST_PAYMENTS} payments")]
    TooManyPayments,
    #[error(transparent)]
    Payment(#[from] SettlementError),
    #[error("a line can hold at most {} of an item", MOST_ON_A_LINE.milli() / 1000)]
    TooMany,
    #[error("this item's weight or price comes from its label: remove the line and scan it again")]
    LabelledQuantity,
    #[error("an extra goes on an item, not on another extra")]
    ExtraOfExtra,
    #[error("an extra is sold by the piece, not by weight")]
    WeighedExtra,
    #[error("an extra goes on each of its item: change the item, or put one on a line of its own")]
    ExtraQuantity,
    #[error("{what} is at most {longest} characters")]
    TooLong { what: &'static str, longest: usize },
    #[error("a bill is split into two: choose some of the items, not all of them")]
    SplitNothing,
    #[error("there are not that many of this item")]
    SplitTooMany,
    #[error("what is weighed goes onto one bill as a whole")]
    SplitWeighed,
    #[error("take off the discount in money first, or give it as a percentage: it cannot be split")]
    SplitDiscount,
    #[error(transparent)]
    Arithmetic(#[from] ArithmeticError),
}

impl HasErrorCode for CartError {
    fn error_code(&self) -> ErrorCode {
        match self {
            CartError::Empty => ErrorCode::CartEmpty,
            CartError::RevisionMismatch { .. } => ErrorCode::CartRevisionMismatch,
            CartError::PaymentsRecorded => ErrorCode::CartHasPayments,
            CartError::Payment(e) => e.error_code(),
            _ => ErrorCode::ValidationFailed,
        }
    }
}

pub(crate) fn within(qty: Quantity) -> Result<Quantity, CartError> {
    if qty > MOST_ON_A_LINE {
        return Err(CartError::TooMany);
    }
    Ok(qty)
}

impl Cart {
    pub fn new(ids: &dyn IdGenerator) -> Self {
        Self {
            id: CartId::generate(ids),
            status: CartStatus::Open,
            lines: Vec::new(),
            order_discount: None,
            wholesale: false,
            no_service_charge: false,
            payments: Vec::new(),
            order: Order::default(),
            revision: 0,
            void_reason: None,
        }
    }

    pub(crate) fn ensure_open(&self) -> Result<(), CartError> {
        if self.status == CartStatus::Open {
            Ok(())
        } else {
            Err(CartError::NotOpen)
        }
    }

    /// Guards destructive commands against a stale UI.
    pub fn check_revision(&self, expected: u64) -> Result<(), CartError> {
        if self.revision == expected {
            Ok(())
        } else {
            Err(CartError::RevisionMismatch {
                expected,
                actual: self.revision,
            })
        }
    }

    /// Money that was taken would be lost with the cart.
    pub(crate) fn ensure_unpaid(&self) -> Result<(), CartError> {
        if self.payments.is_empty() {
            Ok(())
        } else {
            Err(CartError::PaymentsRecorded)
        }
    }

    /// Replaces the payments recorded so far. A reference is checked as the sale would check it, so
    /// a card number never gets this far (PAY-005).
    pub fn set_payments(
        &mut self,
        expected_revision: u64,
        mut payments: Vec<RecordedPayment>,
    ) -> Result<(), CartError> {
        self.ensure_open()?;
        self.check_revision(expected_revision)?;
        if payments.len() > MOST_PAYMENTS {
            return Err(CartError::TooManyPayments);
        }
        if !payments.is_empty() && self.lines.is_empty() {
            return Err(CartError::Empty);
        }
        for p in &mut payments {
            if p.amount.minor() <= 0 {
                return Err(SettlementError::NonPositiveAmount.into());
            }
            p.reference = if p.kind.is_cash() {
                None
            } else {
                clean_reference(p.reference.as_deref())?
            };
        }
        self.payments = payments;
        self.touch();
        Ok(())
    }

    pub(crate) fn touch(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn line_mut(&mut self, id: CartLineId) -> Result<&mut CartLine, CartError> {
        self.lines
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or(CartError::LineNotFound)
    }

    /// Adds `qty` of a variant (POS-002). BAR-005: a repeated scan or add of the same variant
    /// merges into the **last** line for it, unless that line has a manual price, a discount, a
    /// note or extras, in which case a new line keeps those to the item they were meant for.
    pub fn add(
        &mut self,
        variant: SellableVariant,
        qty: Quantity,
        via: AddVia,
        ids: &dyn IdGenerator,
    ) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        qty.validate_for_unit(variant.unit.allows_fraction())?;
        let last = self
            .lines
            .iter()
            .rposition(|l| l.variant.variant_id == variant.variant_id && l.extra_of.is_none())
            .filter(|at| {
                let l = &self.lines[*at];
                l.price_override.is_none()
                    && l.line_discount.is_none()
                    && l.label.is_none()
                    && l.note.is_none()
                    && self.extras_of(l.id).next().is_none()
            });
        if let Some(at) = last {
            let last = &mut self.lines[at];
            last.quantity = within(last.quantity.checked_add(qty)?)?;
            // Keep the freshest catalogue snapshot (price edits made while the cart is open).
            last.variant = variant;
            let (line, to) = (last.id, last.quantity);
            self.touch();
            return Ok(CartChange::QuantityIncreased { line, to });
        }
        let id = CartLineId::generate(ids);
        self.lines.push(CartLine::new(id, variant, within(qty)?, via));
        self.touch();
        Ok(CartChange::LineAdded(id))
    }

    /// Adds a line of its own that later adds never merge into by quantity: a weight, count
    /// or price read from a scale or GS1 label (E21-T02) belongs to that one label.
    pub fn add_separate(
        &mut self,
        variant: SellableVariant,
        qty: Quantity,
        via: AddVia,
        ids: &dyn IdGenerator,
    ) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        qty.validate_for_unit(variant.unit.allows_fraction())?;
        if !qty.is_positive() {
            return Err(CartError::Quantity(crate::quantity::QuantityError::NotPositive));
        }
        let id = CartLineId::generate(ids);
        self.lines.push(CartLine::new(id, variant, within(qty)?, via));
        self.touch();
        Ok(CartChange::LineAdded(id))
    }

    /// POS-003. Zero is not a quantity: use `remove_line`.
    pub fn set_quantity(&mut self, line: CartLineId, qty: Quantity) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        let l = self.line_mut(line)?;
        if l.label.is_some() {
            return Err(CartError::LabelledQuantity);
        }
        qty.validate_for_unit(l.variant.unit.allows_fraction())?;
        let before = l.times();
        // So many on each of the item, or the kitchen could not tell which of them has it.
        if let Some(of) = l.extra_of {
            let times = self
                .lines
                .iter()
                .find(|l| l.id == of)
                .map_or(Quantity::ONE, CartLine::times);
            if qty.milli() % times.milli().max(1) != 0 {
                return Err(CartError::ExtraQuantity);
            }
        }
        let l = self.line_mut(line)?;
        l.quantity = within(qty)?;
        let (before, now) = (before.milli().max(1), l.times().milli());
        if l.extra_of.is_none() && before != now {
            for extra in self.lines.iter_mut().filter(|l| l.extra_of == Some(line)) {
                extra.quantity = within(Quantity::from_milli(extra.quantity.milli() / before * now))?;
            }
        }
        self.touch();
        Ok(CartChange::QuantitySet(line))
    }

    pub fn remove_line(&mut self, line: CartLineId) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        let before = self.lines.len();
        // What goes on an item goes with it.
        self.lines.retain(|l| l.id != line && l.extra_of != Some(line));
        if self.lines.len() == before {
            return Err(CartError::LineNotFound);
        }
        if self.lines.is_empty() {
            self.order_discount = None;
        }
        self.touch();
        Ok(CartChange::LineRemoved(line))
    }

    /// Discount amounts are validated by the pricing engine; permissions and approvals
    /// by the application layer (E08-T02).
    pub fn set_line_discount(
        &mut self,
        line: CartLineId,
        discount: Option<Discount>,
    ) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        self.line_mut(line)?.line_discount = discount;
        self.touch();
        Ok(CartChange::DiscountChanged)
    }

    pub fn set_order_discount(&mut self, discount: Option<Discount>) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        self.order_discount = discount;
        self.touch();
        Ok(CartChange::DiscountChanged)
    }

    pub fn override_price(&mut self, line: CartLineId, price: Money) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        if price.is_negative() {
            return Err(CartError::NegativePrice);
        }
        self.line_mut(line)?.price_override = Some(price);
        self.touch();
        Ok(CartChange::PriceOverridden(line))
    }

    /// Sells at wholesale prices, or at retail again. Prices somebody set stay.
    pub fn set_wholesale(&mut self, on: bool) -> Result<(), CartError> {
        self.ensure_open()?;
        self.wholesale = on;
        self.touch();
        Ok(())
    }

    /// Takes the service charge off this sale, or puts it back.
    pub fn set_service_charge(&mut self, on: bool) -> Result<(), CartError> {
        self.ensure_open()?;
        self.no_service_charge = !on;
        self.touch();
        Ok(())
    }

    /// POS-003: removes every line and the order discount; the cart stays open.
    pub fn clear(&mut self, expected_revision: u64) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        self.check_revision(expected_revision)?;
        self.ensure_unpaid()?;
        let lines = self.lines.len();
        self.lines.clear();
        self.order_discount = None;
        self.wholesale = false;
        self.no_service_charge = false;
        // What the kitchen has is still to be cancelled there.
        self.order.takeaway = false;
        self.touch();
        Ok(CartChange::Cleared { lines })
    }

    /// POS-012: sets the cart aside with its lines, so the till can serve someone else. An
    /// empty cart cannot be parked.
    pub fn park(&mut self, expected_revision: u64) -> Result<(), CartError> {
        self.ensure_open()?;
        self.check_revision(expected_revision)?;
        if self.lines.is_empty() {
            return Err(CartError::Empty);
        }
        self.ensure_unpaid()?;
        self.status = CartStatus::Parked;
        Ok(())
    }

    /// RET-001: abandons the draft with a reason. Nothing is sold, no stock moves.
    pub fn void(&mut self, expected_revision: u64, reason: &str) -> Result<CartChange, CartError> {
        self.ensure_open()?;
        self.check_revision(expected_revision)?;
        self.ensure_unpaid()?;
        let reason = reason.trim();
        if reason.is_empty() && !self.lines.is_empty() {
            return Err(CartError::ReasonRequired);
        }
        self.status = CartStatus::Voided;
        self.void_reason = (!reason.is_empty()).then(|| reason.to_owned());
        self.touch();
        Ok(CartChange::Voided)
    }

    /// What one of a line costs: the price somebody set, else the catalogue's for this sale.
    pub fn unit_price(&self, line: &CartLine) -> Money {
        line.price_override
            .unwrap_or_else(|| line.variant.catalogue_price(self.wholesale))
    }

    /// Input for `pricing::price_cart`.
    pub fn pricing_lines(&self) -> Vec<PricingLine> {
        self.lines
            .iter()
            .map(|l| PricingLine {
                line_id: l.id,
                product_id: l.variant.product_id,
                quantity: l.quantity,
                unit_price: self.unit_price(l),
                price_overridden: l.price_override.is_some(),
                line_discount: l.line_discount.clone(),
                taxes: l.variant.taxes.clone(),
                fixed_gross: match l.label {
                    Some(CartLabel::Price { price }) => Some(price),
                    _ => None,
                },
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::{PricingPolicy, TaxMode, price_cart};
    use crate::{RatePpm, UuidV7Generator};

    fn ids() -> UuidV7Generator {
        UuidV7Generator
    }

    fn sellable(price: i64, unit: Unit) -> SellableVariant {
        SellableVariant {
            look: crate::catalog::Look::from_name("Item"),
            variant_id: VariantId::generate(&ids()),
            product_id: ProductId::generate(&ids()),
            name: "Cola".into(),
            label: String::new(),
            sku: None,
            unit,
            price: Money::from_minor(price),
            wholesale_price: None,
            other_name: None,
            taxes: vec![],
            track_stock: true,
            product_type: crate::catalog::ProductType::Stock,
            cost: None,
        }
    }

    fn scan() -> AddVia {
        AddVia::Scan {
            event_id: ScanEventId::generate(&ids()),
        }
    }

    #[test]
    fn repeated_scans_merge_into_the_last_line() {
        let mut c = Cart::new(&ids());
        let cola = sellable(120, Unit::Ea);
        for _ in 0..10 {
            c.add(cola.clone(), Quantity::ONE, scan(), &ids()).unwrap();
        }
        assert_eq!(c.lines.len(), 1);
        assert_eq!(c.lines[0].quantity.milli(), 10_000);
        assert_eq!(c.revision, 10);
        // A pack scan of 12 then merges too: 22.
        c.add(cola, Quantity::from_whole(12).unwrap(), scan(), &ids())
            .unwrap();
        assert_eq!(c.lines[0].quantity.milli(), 22_000);
    }

    #[test]
    fn a_discounted_or_overridden_line_is_not_merged_into() {
        let mut c = Cart::new(&ids());
        let cola = sellable(120, Unit::Ea);
        c.add(cola.clone(), Quantity::ONE, scan(), &ids()).unwrap();
        let first = c.lines[0].id;
        c.set_line_discount(first, Some(Discount::percent(RatePpm::new(100_000).unwrap())))
            .unwrap();
        assert!(matches!(
            c.add(cola.clone(), Quantity::ONE, scan(), &ids()).unwrap(),
            CartChange::LineAdded(_)
        ));
        assert_eq!(c.lines.len(), 2);
        // The new undiscounted line is now the merge target.
        c.add(cola, Quantity::ONE, scan(), &ids()).unwrap();
        assert_eq!(
            c.lines.iter().map(|l| l.quantity.milli()).collect::<Vec<_>>(),
            vec![1000, 2000]
        );
    }

    #[test]
    fn a_wholesale_sale_takes_the_second_price_where_there_is_one() {
        let mut c = Cart::new(&ids());
        let mut rice = sellable(300, Unit::Ea);
        rice.wholesale_price = Some(Money::from_minor(250));
        for v in [rice, sellable(100, Unit::Ea)] {
            c.add(v, Quantity::ONE, scan(), &ids()).unwrap();
        }
        c.set_wholesale(true).unwrap();
        let prices = |c: &Cart| {
            c.pricing_lines()
                .iter()
                .map(|l| l.unit_price.minor())
                .collect::<Vec<_>>()
        };
        assert_eq!(prices(&c), [250, 100]);
        // A price somebody set stands either way.
        let first = c.lines[0].id;
        c.override_price(first, Money::from_minor(200)).unwrap();
        assert_eq!(prices(&c), [200, 100]);
        c.set_wholesale(false).unwrap();
        assert_eq!(prices(&c), [200, 100]);
        c.set_wholesale(true).unwrap();
        c.set_service_charge(false).unwrap();
        c.clear(c.revision).unwrap();
        assert!(
            !c.wholesale && !c.no_service_charge,
            "the next customer starts afresh"
        );
    }

    #[test]
    fn quantities_follow_the_unit() {
        let mut c = Cart::new(&ids());
        let half = Quantity::parse_decimal("0.5").unwrap();
        assert!(matches!(
            c.add(sellable(120, Unit::Ea), half, AddVia::Search, &ids()),
            Err(CartError::Quantity(_))
        ));
        c.add(
            sellable(1249, Unit::Kg),
            Quantity::parse_decimal("0.333").unwrap(),
            AddVia::ManualCode,
            &ids(),
        )
        .unwrap();
        let line = c.lines[0].id;
        assert!(matches!(
            c.set_quantity(line, Quantity::ZERO),
            Err(CartError::Quantity(QuantityError::NotPositive))
        ));
        c.set_quantity(line, Quantity::parse_decimal("1.25").unwrap())
            .unwrap();
        assert_eq!(c.lines[0].quantity.milli(), 1250);
    }

    #[test]
    fn a_cart_with_money_on_it_is_not_thrown_away() {
        let mut c = Cart::new(&ids());
        let card = |amount: i64, reference: &str| RecordedPayment {
            kind: TenderKind::CardExternal,
            amount: Money::from_minor(amount),
            reference: Some(reference.into()),
        };
        assert_eq!(c.set_payments(0, vec![card(50, "A1")]), Err(CartError::Empty));
        c.add(sellable(120, Unit::Ea), Quantity::ONE, scan(), &ids())
            .unwrap();
        c.set_payments(1, vec![card(50, " A1 ")]).unwrap();
        assert_eq!(c.payments[0].reference.as_deref(), Some("A1"));
        let err = c.clear(c.revision).unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::CartHasPayments);
        assert_eq!(c.void(c.revision, "gone"), Err(CartError::PaymentsRecorded));
        assert_eq!(c.park(c.revision), Err(CartError::PaymentsRecorded));
        // More can still be bought.
        c.add(sellable(120, Unit::Ea), Quantity::ONE, scan(), &ids())
            .unwrap();
        let err = c
            .set_payments(c.revision, vec![card(50, "4242 4242 4242 4242")])
            .unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::CardDataRejected);
        assert!(matches!(
            c.set_payments(c.revision, vec![card(0, "")]),
            Err(CartError::Payment(_))
        ));
        assert!(matches!(
            c.set_payments(0, vec![]),
            Err(CartError::RevisionMismatch { .. })
        ));
        c.set_payments(c.revision, vec![]).unwrap();
        c.park(c.revision).unwrap();
    }

    #[test]
    fn a_barcode_is_never_a_quantity() {
        let mut c = Cart::new(&ids());
        let cola = sellable(120, Unit::Ea);
        c.add(cola.clone(), Quantity::ONE, scan(), &ids()).unwrap();
        let line = c.lines[0].id;
        for code in ["12345670", "4791234567891"] {
            let qty = Quantity::parse_decimal(code).unwrap();
            assert_eq!(c.set_quantity(line, qty), Err(CartError::TooMany));
            assert_eq!(
                c.add(cola.clone(), qty, AddVia::Search, &ids()),
                Err(CartError::TooMany)
            );
            assert_eq!(
                c.add_separate(cola.clone(), qty, AddVia::Search, &ids()),
                Err(CartError::TooMany)
            );
        }
        assert_eq!(c.lines[0].quantity, Quantity::ONE);
        c.set_quantity(line, MOST_ON_A_LINE).unwrap();
    }

    #[test]
    fn clear_and_void_check_the_revision() {
        let mut c = Cart::new(&ids());
        c.add(sellable(120, Unit::Ea), Quantity::ONE, scan(), &ids())
            .unwrap();
        let err = c.clear(0).unwrap_err();
        assert_eq!(
            err,
            CartError::RevisionMismatch {
                expected: 0,
                actual: 1
            }
        );
        assert_eq!(err.error_code(), ErrorCode::CartRevisionMismatch);
        assert_eq!(c.clear(1).unwrap(), CartChange::Cleared { lines: 1 });
        assert!(c.lines.is_empty() && c.status == CartStatus::Open);
        c.add(sellable(120, Unit::Ea), Quantity::ONE, scan(), &ids())
            .unwrap();
        assert_eq!(c.void(c.revision, "  "), Err(CartError::ReasonRequired));
        c.void(c.revision, "customer left").unwrap();
        assert_eq!(c.status, CartStatus::Voided);
        assert_eq!(
            c.add(sellable(1, Unit::Ea), Quantity::ONE, scan(), &ids()),
            Err(CartError::NotOpen)
        );
    }

    #[test]
    fn prices_through_the_pricing_engine_with_overrides() {
        let mut c = Cart::new(&ids());
        c.add(
            sellable(999, Unit::Ea),
            Quantity::from_whole(3).unwrap(),
            AddVia::Search,
            &ids(),
        )
        .unwrap();
        let line = c.lines[0].id;
        c.override_price(line, Money::from_minor(899)).unwrap();
        assert_eq!(
            c.override_price(line, Money::from_minor(-1)),
            Err(CartError::NegativePrice)
        );
        let priced = price_cart(
            &c.pricing_lines(),
            c.order_discount.as_ref(),
            &PricingPolicy::new(TaxMode::Inclusive),
        )
        .unwrap();
        assert_eq!(priced.total.minor(), 2697);
    }

    #[test]
    fn removing_the_last_line_drops_the_order_discount() {
        let mut c = Cart::new(&ids());
        c.add(sellable(100, Unit::Ea), Quantity::ONE, AddVia::Search, &ids())
            .unwrap();
        c.set_order_discount(Some(Discount::fixed(Money::from_minor(10))))
            .unwrap();
        let line = c.lines[0].id;
        c.remove_line(line).unwrap();
        assert!(c.order_discount.is_none());
        assert_eq!(c.remove_line(line), Err(CartError::LineNotFound));
    }
}
