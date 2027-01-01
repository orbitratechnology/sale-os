//! What people usually give as a reason, by its text.

use nsh_core::prelude::*;

pub type Texts = &'static [&'static str];

/// A sale that comes to nothing.
pub const GIVEN_UP: Texts = &[
    "usual.customer_changed_their_mind",
    "usual.rung_up_by_mistake",
    "usual.not_enough_money",
    "usual.left_without_paying",
];

/// The drawer, without a sale.
pub const NO_SALE: Texts = &[
    "usual.change_for_a_note",
    "usual.forgot_to_give_change",
    "usual.to_look_into_it",
];

pub const DISCOUNT: Texts = &[
    "usual.regular_customer",
    "usual.large_order",
    "usual.slightly_damaged",
    "usual.short_date",
    "usual.making_good",
];

pub const PRICE: Texts = &[
    "usual.price_on_the_shelf",
    "usual.slightly_damaged",
    "usual.short_date",
    "usual.agreed_with_the_customer",
];

pub const PAID_OUT: Texts = &[
    "usual.delivery",
    "usual.tea_and_snacks",
    "usual.cleaning",
    "usual.transport",
    "usual.repairs",
];

pub const PAID_IN: Texts = &["usual.change_from_the_bank", "usual.from_the_owner"];

pub fn texts(of: Texts) -> impl Iterator<Item = String> {
    of.iter().map(|key| t!(*key))
}
