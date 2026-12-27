//! Pick your name, enter your PIN. A wrong PIN says how many tries are left; a lock-out counts
//! down. After an owner reset it, a new PIN comes first.

use super::pin_pad::{LEAST, MOST};
use super::{centred, language_picker, pin_pad};
use crate::till::errors::describe;
use crate::till::state::{role_name, till};
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::api;
use pos_runtime::dto::SignInUser;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[component]
pub fn SignIn() -> impl IntoElement {
    let store = till();
    let must_change = computed(move || store.session().is_some_and(|s| s.must_change_pin));
    centred(when(must_change, change_pin).otherwise(pick_and_pin))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default()
}

#[component]
fn PickAndPin() -> impl IntoElement {
    let store = till();
    let users = signal(Vec::<SignInUser>::new());
    let user = signal(None::<SignInUser>);
    let pin = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);
    // Seconds until a locked-out person may try again.
    let wait = signal(0_i64);

    store_users(users, user, problem);

    let count_down = move |until: i64| {
        spawn(async move {
            loop {
                let left = (until - now_ms() + 999).div_euclid(1000).max(0);
                wait.set(left);
                if left == 0 {
                    problem.set(None);
                    break;
                }
                timer(Duration::from_millis(250)).await;
            }
        });
    };
    let submit = move || {
        let Some(who) = user.get_untracked() else { return };
        if busy.get_untracked() || wait.get_untracked() > 0 {
            return;
        }
        let typed = pin.get_untracked();
        busy.set(true);
        spawn(async move {
            let answer = store
                .ask(move |s| async move { api::app::auth_login(&s, who.user_id, typed).await })
                .await;
            busy.set(false);
            pin.set(String::new());
            match answer {
                Ok(session) => store.signed_in(session),
                Err(e) => {
                    let until = e
                        .details
                        .as_ref()
                        .and_then(|d| d.retry_at_ms.as_ref())
                        .and_then(|ms| ms.parse().ok());
                    problem.set(Some(describe(&e)));
                    if let (ErrorCode::AuthLockedOut, Some(until)) = (e.code, until) {
                        count_down(until);
                    }
                }
            }
        });
    };
    let other = move || {
        batch(|| {
            user.set(None);
            pin.set(String::new());
            problem.set(None);
            wait.set(0);
        });
    };

    view()
        .items_center()
        .gap_8()
        .w(relative(1.0))
        .child(shop_name())
        .child(
            when(
                move || user.with(Option::is_none),
                move || people(users, move |u| user.set(Some(u))),
            )
            .otherwise(move || {
                let name =
                    move || user.with(|u| u.as_ref().map(|u| u.display_name.clone()).unwrap_or_default());
                let role = move || user.with(|u| u.as_ref().map(|u| role_name(u.role)).unwrap_or_default());
                view()
                    .items_center()
                    .gap_5()
                    .child(
                        ui::row()
                            .gap_2()
                            .child(ui::heading(name))
                            .child(ui::badge(Tone::Neutral, role)),
                    )
                    .child(pin_pad(
                        move || t!("auth.pin_for_name", name = name()),
                        pin,
                        move || busy.get() || wait.get() > 0,
                        submit,
                    ))
                    .child(
                        // Room for two lines, so the pad does not move when a message comes.
                        view()
                            .min_h(px(40.0))
                            .max_w(px(300.0))
                            .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
                            .child(
                                ui::toned(Tone::Danger, move || {
                                    let left = wait.get();
                                    if left > 0 {
                                        t!("auth.too_many_wrong_pins_try_again", s = left)
                                    } else {
                                        problem.get().unwrap_or_default()
                                    }
                                })
                                .text_center(),
                            ),
                    )
                    .child(when(
                        move || users.with(|u| u.len() > 1),
                        move || ui::button(Kind::Ghost, move || t!("auth.not_name", name = name()), other),
                    ))
            }),
        )
        .child(view().items_center().child(language_picker()))
}

/// Loads who can sign in; the only person there is chosen already.
fn store_users(
    users: Signal<Vec<SignInUser>>,
    user: Signal<Option<SignInUser>>,
    problem: Signal<Option<String>>,
) {
    let store = till();
    spawn(async move {
        match store
            .ask(|s| async move { api::app::auth_list_users(&s).await })
            .await
        {
            Ok(list) => batch(|| {
                if let [only] = list.as_slice() {
                    user.set(Some(only.clone()));
                }
                users.set(list);
            }),
            Err(e) => problem.set(Some(describe(&e))),
        }
    });
}

fn shop_name() -> impl IntoElement {
    let store = till();
    view()
        .items_center()
        .gap_1()
        .child(
            ui::title(move || store.workspace().business_name)
                .text_2xl()
                .text_center(),
        )
        .child(
            ui::row()
                .gap_2()
                .child(ui::muted(move || {
                    let w = store.workspace();
                    format!("{} · {}", w.register_name, w.register_code)
                }))
                .child(when(
                    move || store.sandbox(),
                    || ui::badge(Tone::Warning, || t!("common.sandbox")),
                )),
        )
}

/// Everyone who works here. The first has the keyboard, so Enter and the arrow keys are enough.
fn people(users: Signal<Vec<SignInUser>>, pick: impl Fn(SignInUser) + Clone + 'static) -> impl IntoElement {
    view()
        .w(relative(1.0))
        .max_w(px(420.0))
        .gap_3()
        .child(ui::heading(|| t!("auth.who_is_signing_in")).text_center())
        .child(ui::card().overflow_hidden().child(each(
            users,
            |u| u.user_id,
            move |u, at| {
                let pick = pick.clone();
                let first = element_ref();
                if untracked(|| at.get()) == 0 {
                    ui::focus_as_it_appears(first);
                }
                let shown = u;
                nsh_base::button()
                    .element_ref(&first)
                    .on_press(move || pick(untracked(|| u.get())))
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .min_h(px(56.0))
                    .style_when(
                        move || at.get() > 0,
                        |s| s.border_t_1().border_color(move || theme().border),
                    )
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.7))
                    .focus_visible(|s| s.bg(move || theme().accent))
                    .child(initial(move || shown.with(|u| u.display_name.clone())))
                    .child(ui::strong(move || shown.with(|u| u.display_name.clone())).flex_1())
                    .child(ui::muted(move || shown.with(|u| role_name(u.role))))
                    .child(ui::quiet_icon(icons::CHEVRON_RIGHT))
            },
        )))
}

/// A person's first letter in a circle.
fn initial(name: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .size(px(32.0))
        .rounded_full()
        .items_center()
        .justify_center()
        .bg(move || theme().muted)
        .accessibility_elements_hidden(true)
        .child(ui::strong(move || {
            name()
                .trim()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default()
        }))
}

#[component]
fn ChangePin() -> impl IntoElement {
    let store = till();
    let (current, next, again) = (
        signal(String::new()),
        signal(String::new()),
        signal(String::new()),
    );
    let problem = signal(None::<String>);
    let busy = signal(false);
    let save = move || {
        let (old, new) = (current.get_untracked(), next.get_untracked());
        if !is_pin(&new) {
            problem.set(Some(t!("auth.the_new_pin_must_be_4")));
            return;
        }
        if new != again.get_untracked() {
            problem.set(Some(t!("auth.the_two_new_pins_do_not")));
            return;
        }
        busy.set(true);
        spawn(async move {
            let answer = store
                .ask(move |s| async move { api::app::auth_change_pin(&s, old, new).await })
                .await;
            busy.set(false);
            match answer {
                Ok(session) => store.signed_in(session),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    ui::card()
        .w(relative(1.0))
        .max_w(px(400.0))
        .p_6()
        .gap_4()
        .child(ui::heading(move || {
            t!("auth.choose_a_new_pin_name", name = store.user_name())
        }))
        .child(ui::muted(|| t!("auth.your_pin_was_reset_choose_a")))
        .child(pin_field(
            || t!("common.temporary_pin"),
            current,
            ui::none,
            true,
            save,
        ))
        .child(pin_field(|| t!("auth.new_pin"), next, ui::none, false, save))
        .child(pin_field(
            || t!("auth.new_pin_again"),
            again,
            move || problem.get(),
            false,
            save,
        ))
        .child(
            ui::button(Kind::Primary, || t!("auth.save_pin"), save)
                .disabled(busy)
                .self_end(),
        )
}

pub(super) fn is_pin(s: &str) -> bool {
    (LEAST..=MOST).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A field for a PIN being chosen. `first`: it has the keyboard when it appears.
pub(super) fn pin_field(
    label: impl Fn() -> String + Clone + 'static,
    value: Signal<String>,
    error: impl Fn() -> Option<String> + Clone + 'static,
    first: bool,
    submit: impl Fn() + 'static,
) -> View {
    ui::field(
        label.clone(),
        ui::none,
        error,
        ui::text_input(label, value)
            .masked(true)
            .keyboard_type(KeyboardType::Number)
            .auto_focus(first)
            .on_submit(move |_: &str| submit()),
    )
}
