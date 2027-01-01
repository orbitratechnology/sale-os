//! Pick your name, enter your PIN; or hold your card to the reader, which says who you are. A wrong PIN says how many tries are left; a lock-out counts
//! down. After an owner reset it, a new PIN comes first.

use super::pin_pad::{LEAST, MOST};
use super::{centred, pin_pad};
use crate::scan::wedge::{keep_keyboard, scan_area};
use crate::till::errors::describe;
use crate::till::shell::{fast_only, hear_scanners, scanner};
use crate::till::shop::shop_look;
use crate::till::state::{role_name, till};
use crate::ui::{self, Holds, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::{ErrorCode, Timestamp};
use pos_runtime::dto::{SessionDto, SignInUser};
use pos_runtime::{ApiError, api};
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
    let answered = move |answer: Result<SessionDto, ApiError>| {
        busy.set(false);
        pin.set(String::new());
        match answer {
            Ok(session) => store.signed_in(session),
            Err(e) => {
                let until = e
                    .details
                    .as_ref()
                    .and_then(|d| d.retry_at)
                    .map(Timestamp::as_millis);
                problem.set(Some(describe(&e)));
                if let (ErrorCode::AuthLockedOut, Some(until)) = (e.code, until) {
                    count_down(until);
                }
            }
        }
    };
    let submit = move || {
        let Some(who) = user.get_untracked() else { return };
        if busy.get_untracked() || wait.get_untracked() > 0 {
            return;
        }
        let typed = pin.get_untracked();
        busy.set(true);
        spawn(async move {
            answered(
                store
                    .ask(move |s| async move { api::app::auth_login(&s, who.user_id, typed).await })
                    .await,
            );
        });
    };
    let owner = Owner::current();
    store.take_cards(move |card| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        owner.run(|| {
            spawn(async move {
                answered(
                    store
                        .ask(move |s| async move { api::app::auth_login_card(&s, card).await })
                        .await,
                );
            });
        });
    });
    // From any reader: one that types, on a port, or a USB device.
    let typing = ui::Typing::provide();
    let home = element_ref();
    // The pad has it while it is there.
    keep_keyboard(home, move || typing.any());
    hear_scanners(store, move |card, _| {
        store.card(&card);
    });
    let other = move || {
        batch(|| {
            user.set(None);
            pin.set(String::new());
            problem.set(None);
            wait.set(0);
        });
    };

    let cards = computed(move || users.with(|u| u.iter().any(|u| u.has_card)));
    let complaint = move || {
        // Room for two lines, so the pad does not move when a message comes.
        view()
            .min_h(ui::tall_height())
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
            )
    };
    let asks = view().items_center().justify_center().gap_6().child(
        when(
            move || user.with(Option::is_none),
            move || {
                view()
                    .w(relative(1.0))
                    .items_center()
                    .gap_4()
                    .child(people(users, move |u| {
                        batch(|| {
                            problem.set(None);
                            user.set(Some(u));
                        });
                    }))
                    .child(when(cards, || ui::muted(|| t!("auth.or_hold_your_card_to_the"))))
                    .child(complaint())
            },
        )
        .otherwise(move || {
            let name = move || user.with(|u| u.as_ref().map(|u| u.display_name.clone()).unwrap_or_default());
            let role = move || user.with(|u| u.as_ref().map(|u| role_name(u.role)).unwrap_or_default());
            view()
                .items_center()
                .gap_5()
                .child(
                    ui::row()
                        .gap_3()
                        .child(ui::initials(name, ui::Slot::Medium))
                        .child(view().child(ui::heading(name)).child(ui::muted(role))),
                )
                .child(pin_pad(
                    move || t!("auth.pin_for_name", name = name()),
                    pin,
                    move || busy.get() || wait.get() > 0,
                    submit,
                ))
                .child(complaint())
                .child(when(
                    move || users.with(|u| u.len() > 1),
                    move || ui::button(Kind::Ghost, move || t!("auth.not_name", name = name()), other),
                ))
        }),
    );
    let sheet = ui::card()
        .rounded(px(28.0))
        .overflow_hidden()
        .w(relative(1.0))
        .max_w(move || px(if side_by_side() { 960.0 } else { 440.0 }))
        .style_when(side_by_side, |s| s.flex_row())
        .child(
            shop_side()
                .style_when(side_by_side, |s| s.flex_1().w(px(0.0)))
                .style_when(move || !side_by_side(), |s| s.py(px(20.0))),
        )
        .child(
            asks.p(px(28.0))
                .style_when(side_by_side, |s| s.flex_1().w(px(0.0)).min_h(px(600.0))),
        );
    scan_area(
        move || fast_only(scanner(store)),
        move || typing.in_text(),
        move |card| {
            if untracked(|| typing.on_a_pad()) {
                store.card_over_a_pad(&card.raw);
            } else {
                store.card(&card.raw);
            }
        },
        |_| (),
    )
    .element_ref(&home)
    .w(relative(1.0))
    .items_center()
    .child(sheet)
}

/// The shop beside who signs in, not above.
fn side_by_side() -> bool {
    nsh_core::element::window().width.0 >= 860.0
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

/// Which shop and which till this is, with the time, on the shop's colour.
fn shop_side() -> View {
    let store = till();
    let now = signal(crate::clock::time_now());
    set_interval(Duration::from_secs(5), move || now.set(crate::clock::time_now()));
    view()
        .items_center()
        .justify_center()
        .gap_5()
        .p(px(28.0))
        .bg(ui::selected)
        .child(when(side_by_side, move || {
            ui::sized(ui::figure(move || now.get()), 60.0)
                .font_weight(FontWeight::BOLD)
                .text_color(ui::selected_ink)
        }))
        .child(when(side_by_side, move || {
            let side = || if ui::low() { 150.0 } else { 220.0 };
            // Its own logo, or what it sells.
            when(
                move || store.logo().is_some(),
                move || {
                    ui::shop_mark(
                        move || store.logo(),
                        move || store.workspace().business_name,
                        move || side() * 0.7,
                        false,
                    )
                },
            )
            .otherwise(move || {
                ui::poster(move || shop_look(&store.workspace().shop_kind), side)
                    .w(move || px(side()))
                    .bg(ui::card_colour)
                    .rounded(px(110.0))
            })
        }))
        .child(
            view()
                .items_center()
                .gap_1()
                .child(
                    ui::title(move || store.workspace().business_name)
                        .text_size(|| px(if side_by_side() { 28.0 } else { 22.0 }))
                        .line_height(|| px(if side_by_side() { 38.0 } else { 30.0 }))
                        .font_weight(FontWeight::BOLD)
                        .text_center(),
                )
                .child(which_till()),
        )
        .child(view().items_center().child(ui::language_picker()))
}

fn which_till() -> impl IntoElement {
    let store = till();
    view().items_center().child(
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
    let roam = ui::Roam::new();
    roam.take_the_keyboard();
    view()
        .w(relative(1.0))
        .max_w(px(420.0))
        .gap_4()
        .child(ui::heading(|| t!("auth.who_is_signing_in")).text_center())
        .child(roam.area(view()).gap_2().child(each(
            users,
            |u| u.user_id,
            move |u, _| {
                let pick = pick.clone();
                let shown = u;
                roam.item(nsh_base::button(), || false)
                    .on_press(ui::by_hand(move || pick(untracked(|| u.get()))))
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .min_h(px(72.0))
                    .rounded(px(18.0))
                    .bg(move || theme().muted)
                    .hover(|s| s.bg(ui::selected))
                    .active(|s| s.scale(ui::PRESSED))
                    .focus_visible(|s| {
                        s.bg(ui::selected)
                            .outline(px(2.0))
                            .outline_color(move || theme().ring)
                    })
                    .child(ui::initials(
                        move || shown.with(|u| u.display_name.clone()),
                        ui::Slot::Medium,
                    ))
                    .child(ui::strong(move || shown.with(|u| u.display_name.clone())).flex_1())
                    .child(ui::muted(move || shown.with(|u| role_name(u.role))))
                    .child(ui::quiet_icon(icons::CHEVRON_RIGHT))
            },
        )))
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

pub fn is_pin(s: &str) -> bool {
    (LEAST..=MOST).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A field for a PIN being chosen. `first`: it has the keyboard when it appears.
pub fn pin_field(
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
        ui::text_input(label, Holds::Pin, value)
            .auto_focus(first)
            .on_submit(ui::entered(move |_| submit())),
    )
}
