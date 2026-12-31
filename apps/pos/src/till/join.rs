//! Joining the shop's main till with its code, typed or scanned: on the first screen of a new device and
//! in the settings.

use super::camera;
use super::errors::describe;
use super::start::Asking;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::ApiError;
use pos_runtime::api::shop::{self, CODE_MINUTES};

/// Why it did not join.
pub(super) fn wrong(e: &ApiError) -> String {
    match e.code {
        ErrorCode::SyncOffline => t!("tills.not_found"),
        ErrorCode::AuthCredentialsInvalid => t!("tills.the_code_is_not_good", n = CODE_MINUTES),
        ErrorCode::SyncJoinNotAllowed => t!("tills.it_has_its_own"),
        ErrorCode::SyncRegisterInUse => t!("tills.it_is_a_copy"),
        _ => describe(e),
    }
}

/// Where the code goes.
pub(super) fn code_field(code: Signal<String>, go: impl Fn() + Clone + 'static) -> impl IntoElement {
    ui::field(
        || t!("tills.the_code"),
        || Some(t!("tills.twelve_letters")),
        ui::none,
        camera::beside_text(
            ui::text_input(|| t!("tills.the_code"), code)
                .font_family("monospace")
                .auto_focus(true)
                .auto_correct(false)
                .auto_capitalize(AutoCapitalize::Characters)
                .on_submit(ui::entered(move |_| go())),
            code,
        ),
    )
}

/// Joins; `joined` hears what is said of it.
fn go(asking: Asking, code: Signal<String>, joined: impl Fn(String) + Copy + 'static) {
    let typed = code.with_untracked(|c| c.trim().to_owned());
    if typed.is_empty() {
        return;
    }
    asking.ask(
        move |s| async move { shop::shop_join(&s, typed).await },
        move |answer| match answer {
            Ok(j) => joined(t!("tills.joined_as", shop = j.shop, code = j.register_code)),
            Err(e) => asking.problem.set(Some(wrong(&e))),
        },
    );
}

fn what_to_do(asking: Asking, code: Signal<String>, join: impl Fn() + Copy + 'static) -> View {
    view()
        .gap_4()
        .child(asking.trouble())
        .child(ui::body(|| t!("tills.where_the_code_is")))
        .child(code_field(code, join))
        .child(when(asking.busy, || ui::muted(|| t!("tills.looking_for_it"))))
}

fn button(asking: Asking, code: Signal<String>, join: impl Fn() + Copy + 'static) -> impl IntoElement {
    ui::button(Kind::Primary, || t!("tills.join"), join)
        .disabled(move || asking.busy.get() || code.with(|c| c.trim().is_empty()))
}

/// In the settings.
pub(super) fn dialog(
    close: impl Fn() + Copy + 'static,
    joined: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let (asking, code) = (Asking::new(), signal(String::new()));
    let join = move || go(asking, code, move |_| joined());
    ui::modal(
        || t!("tills.join_the_main_till"),
        Width::Medium,
        close,
        view()
            .gap_4()
            .child(what_to_do(asking, code, join))
            .child(ui::caption(|| t!("tills.it_replaces_what_is_here")))
            .child(ui::dialog_actions(close, button(asking, code, join))),
    )
}

/// On a device where nothing is set up.
pub(super) fn card(leave: impl Fn() + Copy + 'static) -> impl IntoElement {
    let (asking, code) = (Asking::new(), signal(String::new()));
    let done = signal(None::<String>);
    let join = move || go(asking, code, move |says| done.set(Some(says)));
    when(
        move || done.with(Option::is_some),
        move || ui::banner(Tone::Good, move || done.get().unwrap_or_default()),
    )
    .otherwise(move || {
        ui::card()
            .p_6()
            .gap_4()
            .child(ui::marked(
                icons::MONITOR_SMARTPHONE,
                Tint::Blue,
                ui::heading(|| t!("tills.join_the_main_till")).flex_1(),
            ))
            .child(what_to_do(asking, code, join))
            .child(
                ui::row()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(ui::button(Kind::Secondary, || t!("common.back"), leave).disabled(asking.busy))
                    .child(button(asking, code, join)),
            )
    })
}
