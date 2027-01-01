//! The owner's back office: what every register sold, the products, the registers and the account,
//! from the cloud. It is what the web gets instead of a till, which needs hardware and a database
//! of its own. It builds everywhere, so its tests run like all others.

mod account;
mod products;
mod registers;
mod sales;
mod shell;
mod sign_in;
mod state;

use crate::notices::notices;
use crate::ui;
use nsh_base::theme;
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::main_window;
use nsh_core::prelude::*;
use state::Office as Store;

#[component]
pub fn Office() -> impl IntoElement {
    crate::text::restore();
    crate::look::restore();
    ui::Overlays::provide();
    ui::Typing::provide();
    let office = Store::new();
    provide_context(office);
    office.follow_the_address();
    // The browser's tab and history name the page.
    effect(move || {
        let mut window = WindowAttributes::default();
        window.title = Some(if office.signed_in() {
            format!("{} · Sale OS", office.page().name())
        } else {
            "Sale OS".to_owned()
        });
        main_window().set(window);
    });
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(ui::guarded(move || {
            when(move || office.signed_in(), shell::shell).otherwise(sign_in::sign_in)
        }))
        .child(when(move || office.expired(), sign_in::again))
        .child(notices(office.notices))
}
