//! Stock (E11): what is on hand and how it got there, receiving and adjusting, and checking the
//! figures against their history, and what to order. Cashiers see what is on hand only.

mod check;
pub mod document;
pub mod history;
mod on_hand;
mod order;
mod post;

use super::shell::phone;
use super::state::till;
use crate::ui;
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Part {
    #[default]
    OnHand,
    Order,
    Post,
    Check,
}

impl Part {
    const ALL: [Part; 4] = [Part::OnHand, Part::Order, Part::Post, Part::Check];

    fn name(self) -> String {
        match self {
            Part::OnHand => t!("common.on_hand"),
            Part::Order => t!("stock.what_to_order"),
            Part::Post => t!("stock.receive_and_adjust"),
            Part::Check => t!("stock.check_figures"),
        }
    }
}

pub fn stock() -> impl IntoElement {
    let store = till();
    let shown = signal(store.recall::<Part>());
    let turn = move |part: Part| {
        store.remember(part);
        shown.set(part);
    };
    // Side by side where they fit; a menu on a phone.
    let tabs = move || {
        view().children(untracked(|| store.manages()).then(|| {
            when(phone, move || {
                ui::choice(
                    || t!("common.stock"),
                    || Part::ALL.map(|p| (format!("{p:?}"), p.name())).to_vec(),
                    move || format!("{:?}", shown.get()),
                    move |v| {
                        if let Some(part) = Part::ALL.into_iter().find(|p| format!("{p:?}") == v) {
                            turn(part);
                        }
                    },
                )
                .min_w(px(200.0))
            })
            .otherwise(move || {
                let parts = Part::ALL.map(|p| (p, Box::new(move || p.name()) as Box<dyn Fn() -> String>));
                ui::segmented(move || shown.get(), parts.into(), turn)
            })
        }))
    };
    dynamic(move || {
        Some(match shown.get() {
            Part::OnHand => untracked(|| on_hand::on_hand(store, tabs())).into_element(),
            Part::Order => untracked(|| order::order(store, tabs())).into_element(),
            Part::Post => untracked(|| post::post(store, tabs())).into_element(),
            Part::Check => untracked(|| check::check(store, tabs())).into_element(),
        })
    })
}
