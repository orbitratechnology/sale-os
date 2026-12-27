//! Stock (E11): what is on hand and how it got there, receiving and adjusting, and checking the
//! figures against their history. Cashiers see what is on hand only.

mod check;
pub mod document;
pub mod history;
mod on_hand;
mod post;

use super::state::till;
use crate::ui;
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Part {
    #[default]
    OnHand,
    Post,
    Check,
}

pub fn stock() -> impl IntoElement {
    let store = till();
    let shown = signal(store.recall::<Part>());
    let tabs = move || {
        view().children(untracked(|| store.manages()).then(|| {
            ui::segmented(
                move || shown.get(),
                vec![
                    (
                        Part::OnHand,
                        Box::new(|| t!("common.on_hand")) as Box<dyn Fn() -> String>,
                    ),
                    (Part::Post, Box::new(|| t!("stock.receive_and_adjust"))),
                    (Part::Check, Box::new(|| t!("stock.check_figures"))),
                ],
                move |v| {
                    store.remember(v);
                    shown.set(v);
                },
            )
        }))
    };
    dynamic(move || {
        Some(match shown.get() {
            Part::OnHand => untracked(|| on_hand::on_hand(store, tabs())).into_element(),
            Part::Post => untracked(|| post::post(store, tabs())).into_element(),
            Part::Check => untracked(|| check::check(store, tabs())).into_element(),
        })
    })
}
