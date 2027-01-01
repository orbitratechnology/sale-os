//! How Sale OS looks and behaves on this device. Kept here, not in the shop's data.

use crate::till::native::{Choice, native, notify::Topic};
use crate::ui::{self, Kind, Tone, part, setting, stack};
use nsh_core::element::desktop::{launch_at_login, set_launch_at_login};
use nsh_core::notifications::NotificationPermission;
use nsh_core::prelude::*;

pub(super) fn device() -> impl IntoElement {
    view()
        .gap_5()
        .child(part(
            || t!("settings.look_and_language"),
            stack([ui::appearance(), ui::control_sizes(), ui::language()]),
        ))
        .child(part(|| t!("native.the_screen"), stack([awake()])))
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
        .px_5()
        .py_2()
        .child(ui::toggle_row(name, help, on, change))
        .into_element()
}

fn awake() -> AnyElement {
    let native = native();
    toggle(
        || t!("native.keep_the_screen_on"),
        || t!("native.keep_the_screen_on_help"),
        move || native.stays_awake(),
        move |on| native.set_awake(on),
    )
}

/// What only a desktop has.
fn window_and_start() -> impl IntoElement {
    part(|| t!("native.window_and_start"), stays_on([]))
}

/// That it starts with the computer and goes on with its window closed: on the main till's page too,
/// as the others need it there.
pub(super) fn stays_on(more: impl IntoIterator<Item = AnyElement>) -> View {
    let keep = signal(Choice::KeepRunning.on());
    let starts = signal(false);
    let refused = signal(false);
    spawn(async move {
        let now = launch_at_login().await;
        starts.try_set(now);
    });
    let rows = [
        toggle(
            || t!("native.start_at_login"),
            || t!("native.start_at_login_help"),
            move || starts.get(),
            move |on| {
                spawn(async move {
                    let done = set_launch_at_login(on).await;
                    if let Err(e) = &done {
                        tracing::warn!(error = %e, "starting at login was not changed");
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
    ];
    view()
        .gap_2()
        .child(when(refused, || {
            ui::banner(Tone::Danger, || t!("native.start_at_login_refused"))
        }))
        .child(stack(rows.into_iter().chain(more)))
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
