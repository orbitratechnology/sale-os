//! Stock (E11): what is on hand and how it got there, receiving and adjusting, and checking the
//! figures against their history, and what to order. Cashiers see what is on hand only.

mod check;
pub mod document;
pub mod history;
mod on_hand;
mod order;
mod post;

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
    let tabs = move || {
        view().children(untracked(|| store.manages()).then(|| {
            ui::parts(
                || t!("common.stock"),
                move || shown.get(),
                || {
                    Part::ALL
                        .map(|p| (p, Box::new(move || p.name()) as Box<dyn Fn() -> String>))
                        .into()
                },
                turn,
            )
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
