//! Every key of the till on one page (F1), so that nobody needs the manual to work without a mouse.
//! `docs/keyboard.md` tells more about each.

use super::commands::Command;
use super::find;
use crate::till::state::Till;
use crate::ui::{self, Width};
use nsh_core::prelude::*;

pub const KEY: &str = "f1";

type Key = (&'static str, fn() -> String);

/// What the keys do to the sale.
const SALE: [Key; 13] = [
    ("f2", || t!("shell.search_products")),
    ("shift+f2", || t!("checkout.quick_items")),
    ("f3", || t!("common.quantity")),
    ("shift+f3", || t!("checkout.weigh")),
    ("f4", || t!("common.discount")),
    ("shift+f4", || t!("common.order_discount")),
    ("shift+f8", || t!("checkout.change_price")),
    ("shift+f7", || t!("checkout.wholesale_prices")),
    ("delete", || t!("common.remove")),
    ("f5", || t!("checkout.park")),
    ("shift+f5", || t!("checkout.parked_carts")),
    ("f9", || t!("checkout.pay")),
    ("mod+p", || t!("checkout.print_the_last_receipt")),
];

/// And in a restaurant or a cafe, where Shift+F5 opens the tables.
const ORDERS: [Key; 3] = [
    ("shift+f9", || t!("orders.send_to_the_kitchen")),
    ("mod+e", || t!("orders.note_and_extras")),
    ("shift+f5", || t!("orders.tables")),
];

/// What they do while money is taken.
const PAYMENT: [Key; 7] = [
    ("enter", || t!("checkout.the_exact_amount_in_cash")),
    ("f2", || t!("common.cash")),
    ("f3", || t!("checkout.card")),
    ("f4", || t!("common.bank_transfer")),
    ("f5", || t!("checkout.qr_payment")),
    ("shift+f5", || t!("common.other")),
    ("escape", || t!("checkout.back_to_cart")),
];

/// Binds the key and shows the page while `open`.
pub fn keys(store: Till, open: Signal<bool>, waiting: impl Fn() -> bool + 'static) -> impl IntoElement {
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    on_key_with(KEY, always, move |_| {
        if !untracked(&waiting) {
            open.set(true);
        }
    });
    when(open, move || page(store, open))
}

fn page(store: Till, open: Signal<bool>) -> impl IntoElement {
    let screens: Vec<(&'static str, String)> = Command::ALL
        .into_iter()
        .filter(|c| c.offered(store))
        .filter_map(|c| Some((c.key()?, c.name())))
        .chain([(find::KEY, t!("shell.commands"))])
        .collect();
    let said = |keys: &[Key]| keys.iter().map(|(k, name)| (*k, name())).collect::<Vec<_>>();
    ui::modal(
        || t!("shell.keys"),
        Width::Large,
        move || open.set(false),
        view()
            .flex_row()
            .flex_wrap()
            .gap_6()
            .child(part(t!("checkout.this_sale"), {
                let mut keys = said(&SALE);
                if store.reads(|p| p.orders) {
                    keys.extend(said(&ORDERS));
                }
                keys
            }))
            .child(
                view()
                    .flex_1()
                    .min_w(px(240.0))
                    .gap_6()
                    .child(part(t!("common.payment"), said(&PAYMENT)))
                    .child(part(t!("shell.go_to"), screens)),
            ),
    )
}

fn part(name: String, keys: Vec<(&'static str, String)>) -> View {
    view()
        .flex_1()
        .min_w(px(240.0))
        .role(AccessibilityRole::Group)
        .label(SharedString::from(name.clone()))
        .child(ui::heading(name))
        .children(keys.into_iter().map(|(key, does)| {
            ui::row()
                .justify_between()
                .gap_3()
                .min_h(px(29.0))
                .child(ui::body(does).flex_shrink(1.0))
                .child(ui::key_cap(key))
        }))
}
