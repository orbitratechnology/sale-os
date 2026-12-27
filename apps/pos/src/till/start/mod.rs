//! Before the till is open: starting, a database that cannot be read, setup, sign-in.

mod pin_pad;
mod setup;
mod sign_in;
mod unlock;

pub use pin_pad::pin_pad;
pub use setup::setup;
pub use sign_in::sign_in;
pub(super) use sign_in::{is_pin, pin_field};
pub use unlock::unlock;

use super::errors::describe;
use super::state::till;
use crate::text::LANGUAGES;
use crate::ui::{self, Kind, Tone};
use nsh_base::{theme, title_bar};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;

/// A screen of its own, in the middle of the window, that scrolls when it does not fit.
pub(super) fn centred(content: impl IntoElement) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .bg(move || theme().background)
        .child(title_bar().min_h(px(40.0)))
        .child(
            ui::scroller().flex_1().child(
                view()
                    .flex_grow(1.0)
                    .items_center()
                    .justify_center()
                    .px_4()
                    .pb_safe_area_plus(px(40.0))
                    .child(content),
            ),
        )
}

/// The language, each name in its own script: someone who cannot read the current one can
/// still find theirs.
pub fn language_picker() -> impl IntoElement {
    ui::segmented(
        crate::text::current,
        LANGUAGES
            .iter()
            .map(|(tag, name)| {
                let name = (*name).to_owned();
                (*tag, Box::new(move || name.clone()) as Box<dyn Fn() -> String>)
            })
            .collect(),
        crate::text::choose,
    )
    .accessibility_label(|| Some(SharedString::from(t!("auth.language"))))
}

/// The till cannot start: why, and what to do.
pub fn broken() -> impl IntoElement {
    let store = till();
    let locked = computed(move || store.fault().is_some_and(|e| e.code == ErrorCode::StoreLocked));
    centred(when(locked, unlock).otherwise(move || {
        ui::card()
            .w(relative(1.0))
            .max_w(px(480.0))
            .p_6()
            .gap_4()
            .child(ui::heading(|| t!("shell.something_needs_attention")))
            .child(ui::banner(Tone::Danger, move || {
                store.fault().map(|e| describe(&e)).unwrap_or_default()
            }))
            .child(ui::caption(move || {
                store
                    .fault()
                    .map(|e| format!("{} · {} {}", e.code.as_str(), t!("common.ref"), e.correlation_id))
                    .unwrap_or_default()
            }))
            .child(
                ui::button(Kind::Secondary, || t!("shell.try_again"), move || store.refresh()).self_start(),
            )
    }))
}
