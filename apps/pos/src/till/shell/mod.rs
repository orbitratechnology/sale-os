//! The open till's frame: the sidebar on a desktop or tablet, tabs on a phone, and the screen.

mod commands;
mod sidebar;

pub use commands::{Command, Group};

use super::start::{broken, setup, sign_in};
use super::state::{Screen, Services, Stage, Till, till};
use super::{notices, screens};
use crate::ui::{self, Kind, Overlays, Width};
use nsh_base::theme;
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::current_window;
use nsh_core::prelude::*;
use std::time::{Duration, Instant};

/// Under this width the till is laid out for a phone.
pub fn phone() -> bool {
    window().width.0 < 760.0
}

/// Everything inside the window once the runtime is up.
pub fn shop(services: Services) -> View {
    let store = Till::provide(services);
    let overlays = Overlays::provide();
    // The window's title names the screen, for the taskbar and for screen readers.
    if os().is_desktop() {
        let window = current_window();
        effect(move || {
            let place = match store.stage() {
                Stage::Starting | Stage::Broken => t!("app.starting"),
                Stage::Setup => t!("app.set_up"),
                Stage::SignIn => t!("common.sign_in"),
                Stage::Open => store.screen().title(),
            };
            let mut attributes = WindowAttributes::default();
            attributes.title = Some(format!("{place} · Sale OS"));
            window.set(attributes);
        });
    }
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(dynamic(move || {
            Some(match store.stage() {
                Stage::Starting => ui::loading().into_element(),
                Stage::Broken => broken().into_element(),
                Stage::Setup => setup().into_element(),
                Stage::SignIn => sign_in().into_element(),
                Stage::Open => untracked(|| open(overlays)).into_element(),
            })
        }))
        .child(notices::notices(store.notices))
}

/// The till itself, once someone is signed in.
fn open(overlays: Overlays) -> impl IntoElement {
    let store = till();
    commands::bind_keys(store, move || overlays.any());
    let touched = lock_when_idle(store);
    // The till stays under the other screens: going back to it is instant, with its cart.
    view()
        .flex_1()
        .flex_row()
        .on_key_down(move |_: &KeyEvent| touched())
        .on_mouse_up(move |_: &MouseEvent| touched())
        .on_touch(move |_: &nsh_core::TouchEvent| touched())
        .on_wheel(move |_: &WheelEvent| touched())
        .child(when(|| !phone(), sidebar::sidebar))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .style_when(move || !store.at_till(), |s| s.hidden())
                        .child(screens::till_screen()),
                )
                .child(dynamic(move || {
                    let screen = store.screen();
                    (screen != Screen::Till).then(|| untracked(|| screens::screen(screen)))
                }))
                .child(when(phone, sidebar::tab_bar)),
        )
        .child(when(move || store.asks_to_leave(), leave_dialog))
}

fn leave_dialog() -> impl IntoElement {
    let store = till();
    ui::modal(
        || t!("shell.leave_without_saving"),
        Width::Small,
        move || store.leave(false),
        view()
            .gap_4()
            .child(ui::body(|| t!("shell.changes_will_be_lost")))
            .child(
                ui::row()
                    .justify_end()
                    .gap_2()
                    .child(ui::button(
                        Kind::Ghost,
                        || t!("shell.leave"),
                        move || store.leave(true),
                    ))
                    .child(ui::button(
                        Kind::Primary,
                        || t!("shell.keep_editing"),
                        move || {
                            store.leave(false);
                        },
                    )),
            ),
    )
}

/// Locks the till when nobody used it for the shop's chosen time. The answer is what every key,
/// press and turn of the wheel calls.
fn lock_when_idle(store: Till) -> impl Fn() + Copy + 'static {
    let last = stored(Instant::now());
    let touched = move || last.with(|l| *l = Instant::now());
    let after = computed(move || store.preferences().lock_timeout_secs);
    effect(move || {
        let secs = after.get();
        if secs == 0 {
            return;
        }
        touched();
        set_interval(Duration::from_secs(1), move || {
            if last.with(|l| l.elapsed()) >= Duration::from_secs(u64::from(secs)) {
                store.idle();
            }
        });
    });
    touched
}
