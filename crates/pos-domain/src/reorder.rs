//! What to order (INV-012): how much of an item to buy, from how fast it sells and what is left.

use crate::Quantity;
use crate::catalog::Unit;

/// How an item sold lately, and what there is of it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Selling {
    pub on_hand: Quantity,
    /// Sold less brought back, over `days`.
    pub sold: Quantity,
    /// How many days that was: fewer than were asked about where the item is new.
    pub days: u32,
    /// The shop wants to know when there is no more than this.
    pub low_at: Option<Quantity>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Advice {
    pub a_week: Quantity,
    /// Whole days until there is none; `None` where nothing sells.
    pub days_left: Option<u32>,
    /// Zero: there is enough.
    pub order: Quantity,
}

/// New goods are judged by this many days at least: two sold on the first day are not 14 a week.
pub const FEWEST_DAYS: u32 = 7;

/// Enough to sell for `cover` more days, and never to end below what the shop calls low. Below zero
/// nobody knows how much there is, so it counts as none.
pub fn advise(s: &Selling, cover: u32, unit: Unit) -> Advice {
    let days = i128::from(s.days.max(FEWEST_DAYS));
    let sold = i128::from(s.sold.milli().max(0));
    let there = i128::from(s.on_hand.milli().max(0));
    let quantity = |milli: i128| Quantity::from_milli(i64::try_from(milli).unwrap_or(i64::MAX));
    let up = |a: i128, b: i128| (a + b - 1) / b;
    let needed = up(sold * i128::from(cover), days);
    let low = i128::from(s.low_at.map_or(0, |q| q.milli().max(0)));
    let missing = (needed.max(low) - there).max(0);
    // Nobody orders 3.217 kg.
    let whole = if matches!(unit, Unit::G | Unit::Ml) {
        100_000
    } else {
        1_000
    };
    Advice {
        a_week: quantity((sold * 7 + days / 2) / days),
        days_left: (sold > 0).then(|| u32::try_from(there * days / sold).unwrap_or(u32::MAX)),
        order: quantity(up(missing, whole) * whole),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn of(on_hand: i64, sold: i64, days: u32, low_at: Option<i64>) -> Selling {
        let q = |n: i64| Quantity::from_milli(n * 1000);
        Selling {
            on_hand: q(on_hand),
            sold: q(sold),
            days,
            low_at: low_at.map(q),
        }
    }

    fn numbers(s: Selling, cover: u32) -> (i64, Option<u32>, i64) {
        let a = advise(&s, cover, Unit::Ea);
        (a.a_week.milli(), a.days_left, a.order.milli() / 1000)
    }

    #[test]
    fn enough_for_the_weeks_asked() {
        // 56 in four weeks are 14 a week; 10 last five days; two weeks need 28.
        assert_eq!(numbers(of(10, 56, 28, None), 14), (14_000, Some(5), 18));
        // There is enough.
        assert_eq!(numbers(of(40, 56, 28, None), 14), (14_000, Some(20), 0));
        // Not one of them is left; what was oversold is not ordered twice.
        assert_eq!(numbers(of(-3, 56, 28, None), 14), (14_000, Some(0), 28));
        // One every three weeks still needs a whole one.
        assert_eq!(numbers(of(0, 1, 21, None), 7), (333, Some(0), 1));
    }

    #[test]
    fn what_hardly_sells_is_kept_above_low() {
        assert_eq!(numbers(of(1, 0, 28, Some(5)), 14), (0, None, 4));
        assert_eq!(numbers(of(6, 0, 28, Some(5)), 14), (0, None, 0));
        assert_eq!(numbers(of(0, 0, 28, None), 14), (0, None, 0));
        // More came back than was sold.
        assert_eq!(numbers(of(3, -2, 28, None), 14), (0, None, 0));
    }

    #[test]
    fn a_new_item_is_judged_by_a_week() {
        assert_eq!(numbers(of(0, 7, 1, None), 7), (7_000, Some(0), 7));
    }

    #[test]
    fn small_units_come_in_hundreds() {
        let s = of(250, 1_000, 28, None);
        assert_eq!(advise(&s, 28, Unit::G).order.milli(), 800_000);
        assert_eq!(advise(&s, 28, Unit::Kg).order.milli(), 750_000);
    }

    proptest! {
        #[test]
        fn the_order_lasts_and_is_not_too_much(on_hand in -50_000i64..500_000, sold in 0i64..1_000_000,
                                               days in 7u32..100, cover in 1u32..100) {
            let s = Selling {
                on_hand: Quantity::from_milli(on_hand),
                sold: Quantity::from_milli(sold),
                days,
                low_at: None,
            };
            let a = advise(&s, cover, Unit::Ea);
            let with = on_hand.max(0) + a.order.milli();
            let wanted = i128::from(sold) * i128::from(cover);
            prop_assert!(i128::from(with) * i128::from(days) >= wanted);
            if !a.order.is_zero() {
                prop_assert!(i128::from(with - 1_000) * i128::from(days) <= wanted);
            }
        }
    }
}
