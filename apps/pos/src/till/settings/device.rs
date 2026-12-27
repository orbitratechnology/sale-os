//! How Sale OS looks and behaves on this device. Kept here, not in the shop's data.

use super::{part, setting, stack};
use crate::till::native::{Choice, native, notify::Topic};
use crate::ui::{self, Kind, Tone};
use crate::{look, text};
use nsh_core::element::desktop::{launch_at_login, set_launch_at_login};
use nsh_core::notifications::NotificationPermission;
use nsh_core::prelude::*;

pub(super) fn device() -> impl IntoElement {
    let looks = signal(look::kept());
    view()
        .gap_5()
        .child(part(
            || t!("settings.look_and_language"),
            stack([
                setting(
                    || t!("settings.appearance"),
                    || t!("settings.light_and_dark_follow_this_device"),
                    ui::segmented(
                        move || looks.get(),
                        look::LOOKS
                            .into_iter()
                            .map(|(tag, _)| {
                                let say: Box<dyn Fn() -> String> = Box::new(move || match tag {
                                    "light" => t!("settings.light"),
                                    "dark" => t!("settings.dark"),
                                    _ => t!("settings.automatic"),
                                });
                                (tag, say)
                            })
                            .collect(),
                        move |tag| {
                            looks.set(tag);
                            look::choose(tag);
                        },
                    ),
                )
                .into_element(),
                setting(
                    || t!("settings.language"),
                    || t!("settings.on_this_device_only"),
                    ui::choice(
                        || t!("settings.language"),
                        || {
                            text::LANGUAGES
                                .into_iter()
                                .map(|(tag, name)| (tag.to_owned(), name.to_owned()))
                                .collect()
                        },
                        || text::current().to_owned(),
                        |tag| {
                            if let Some((tag, _)) = text::LANGUAGES.into_iter().find(|(t, _)| *t == tag) {
                                text::choose(tag);
                            }
                        },
                    )
                    .w(px(220.0)),
                )
                .into_element(),
            ]),
        ))
        .child(when(|| os().is_desktop(), window_and_start))
        .child(notifications())
}

fn toggle(
    name: impl Fn() -> String + Clone + 'static,
    help: impl Fn() -> String + 'static,
    on: impl Fn() -> bool + 'static,
    change: impl Fn(bool) + 'static,
) -> AnyElement {
    view()
        .px_4()
        .py_2()
        .child(ui::toggle_row(name, help, on, change))
        .into_element()
}

/// What only a desktop has.
fn window_and_start() -> impl IntoElement {
    let native = native();
    let keep = signal(Choice::KeepRunning.on());
    let starts = signal(false);
    let refused = signal(false);
    spawn(async move {
        let now = launch_at_login().await;
        starts.try_set(now);
    });
    part(
        || t!("native.window_and_start"),
        view()
            .gap_2()
            .child(when(refused, || {
                ui::banner(Tone::Danger, || t!("native.start_at_login_refused"))
            }))
            .child(stack([
                toggle(
                    || t!("native.start_at_login"),
                    || t!("native.start_at_login_help"),
                    move || starts.get(),
                    move |on| {
                        spawn(async move {
                            let done = set_launch_at_login(on).await;
                            if let Err(e) = &done {
                                log::warn!("starting at login was not changed: {e}");
                            }
                            // As the system has it now: it may wait for the user's approval.
                            let now = launch_at_login().await;
                            batch(|| {
                                starts.try_set(now);
                                refused.try_set(done.is_err());
                            });
                        });
                    },
                ),
                toggle(
                    || t!("native.keep_running"),
                    || t!("native.keep_running_help"),
                    move || keep.get(),
                    move |on| {
                        keep.set(on);
                        Choice::KeepRunning.set(on);
                    },
                ),
                toggle(
                    || t!("native.customer_screen"),
                    || t!("native.customer_screen_help"),
                    move || native.customer_screen(),
                    move |on| native.show_customer_screen(on),
                ),
            ])),
    )
}

fn notifications() -> impl IntoElement {
    let allowed = signal(NotificationPermission::Granted);
    spawn(async move {
        let now = notification_permission().await;
        allowed.try_set(now);
    });
    let is = move |state| allowed.get() == state;
    let state = view()
        .gap_2()
        .child(when(
            move || is(NotificationPermission::Default),
            move || {
                ui::card().child(setting(
                    || t!("native.notifications_are_off"),
                    || t!("native.the_system_asks_once"),
                    ui::button(
                        Kind::Secondary,
                        || t!("native.allow"),
                        move || {
                            spawn(async move {
                                let now = request_notification_permission().await;
                                allowed.try_set(now);
                            });
                        },
                    ),
                ))
            },
        ))
        .child(when(
            move || is(NotificationPermission::Denied),
            || ui::banner(Tone::Warning, || t!("native.notifications_blocked")),
        ))
        .child(when(
            move || is(NotificationPermission::Unavailable),
            || ui::muted(|| t!("native.notifications_unavailable")),
        ));
    let topics = || {
        stack(Topic::ALL.map(|topic| {
            let choice = Choice::Tell(topic);
            let on = signal(choice.on());
            toggle(
                move || topic.name(),
                move || topic.help(),
                move || on.get(),
                move |next| {
                    on.set(next);
                    choice.set(next);
                },
            )
        }))
    };
    part(
        || t!("native.notifications"),
        state.child(when(move || !is(NotificationPermission::Unavailable), topics)),
    )
}
