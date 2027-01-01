//! The open till's frame: the sidebar on a desktop or tablet, tabs on a phone, and the screen.

mod commands;
mod find;
mod keys;
mod sidebar;

pub use crate::ui::phone;
pub use commands::{Command, Group};

use super::checkout::{
    self,
    cart::{Cart, new_scan},
};
use super::native::{Native, native};
use super::start::{broken, repair, setup, sign_in};
use super::state::{Screen, Services, Stage, Till, till};
use super::{approval, notices, screens};
use crate::scan::detector;
use crate::scan::wedge::{keep_keyboard, scan_area};
use crate::till::words::without_a_copy;
use crate::ui::{self, Kind, Overlays, Tone, Width};
use nsh_base::theme;
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::current_window;
use nsh_core::prelude::*;
use pos_domain::ScanEventId;
use std::time::Duration;

/// The keyboard on the screen is up.
fn typing_on_screen() -> bool {
    keyboard_height() > px(0.0)
}

/// Everything inside the window once the runtime is up.
pub fn shop(services: Services) -> View {
    let store = Till::provide(services.clone());
    super::photos::provide(store);
    let overlays = Overlays::provide();
    let native = Native::provide(store, services);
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
    let touch = !os().is_desktop();
    view()
        .flex_1()
        .bg(move || theme().background)
        // A computer whose screen is touched gets the sizes for fingers.
        .on_touch(|e: &nsh_core::TouchEvent| {
            if let Some(finger) = e.points.iter().find(|p| p.changed) {
                ui::pressed_with(finger.pointer_type);
            }
        })
        // Clear of a phone's status bar and cutouts, and above its keyboard.
        .when(touch, |v| {
            v.pt_safe_area().pl_safe_area().pr_safe_area().pb_keyboard()
        })
        .child(dynamic(move || {
            Some(match store.stage() {
                Stage::Starting => ui::loading().into_element(),
                Stage::Broken => ui::guarded(broken),
                Stage::Setup => ui::guarded(setup),
                Stage::SignIn => ui::guarded(sign_in),
                Stage::Open => ui::guarded(move || untracked(|| open(overlays))),
            })
        }))
        .child(notices::notices(store.notices))
        .children(native.customer_window())
        .child(native.farewell())
}

/// The till itself, once someone is signed in.
fn open(overlays: Overlays) -> impl IntoElement {
    let store = till();
    let typing = ui::Typing::provide();
    let cart = Cart::provide();
    native().watch(cart);
    let waiting = move || overlays.any() || store.waiting().is_some();
    checkout::bind_keys(cart, waiting);
    commands::bind_keys(store, waiting);
    store.look_after_the_data();
    // Until someone signs in again.
    let reminded = signal(false);
    let finding = signal(false);
    let reading_keys = signal(false);
    let touched = lock_when_idle(store);
    let scanned = move |raw: String, id| route_scan(cart, overlays, raw, id);
    hear_scanners(store, scanned);
    // A code scanned into a field for a number, or into any field of the checkout.
    typing.catch_scans(
        move || scanner(store),
        move || store.at_till(),
        move |scan| scanned(scan.raw, new_scan()),
    );
    // The system's back button and gesture; at the till with nothing open, they leave the app.
    on_back_press(move || {
        let away = !untracked(|| store.at_till());
        if away {
            store.back();
        } else if untracked(|| cart.paying() || cart.done()) {
            cart.escape();
        } else {
            return false;
        }
        true
    });
    // The till stays under the other screens: going back to it is instant, with its cart.
    // A scan is heard wherever the keyboard is, the sidebar and dialogs included, so its Enter
    // never presses a button; what is typed in a field is the field's (`Typing`).
    // The keyboard stays with what is open while a dialog is, or money is taken.
    let paused = move || {
        waiting() || typing.any() || !store.hears() && (!store.at_till() || cart.paying() && !cart.done())
    };
    keep_keyboard(cart.home(), paused);
    scan_area(
        move || {
            if typing.on_a_pad() {
                fast_only(scanner(store))
            } else {
                scanner(store)
            }
        },
        move || typing.in_text(),
        move |scan| {
            if untracked(|| typing.on_a_pad()) && store.card_over_a_pad(&scan.raw) {
                return;
            }
            scanned(scan.raw, new_scan());
        },
        move |what| {
            if store.at_till() && !overlays.any() {
                cart.diagnosed(what);
            }
        },
    )
    .element_ref(&cart.home())
    .flex_1()
    .flex_row()
    // Above a tablet's home bar; on a phone the tabs are there.
    .pb(move || {
        if phone() || typing_on_screen() {
            px(0.0)
        } else {
            safe_area().bottom
        }
    })
    .on_key_down(move |e: &KeyEvent| {
        touched();
        // The number pad's + and − change the chosen line; scanners send the main row's.
        if untracked(|| paused() || !store.at_till() || cart.done()) {
            return;
        }
        let delta = match e.code.as_ref() {
            "NumpadAdd" => 1,
            "NumpadSubtract" => -1,
            _ => return,
        };
        if let Some(line) = untracked(|| cart.chosen()) {
            cart.step(line, delta);
        }
    })
    .on_mouse_up(move |_: &MouseEvent| touched())
    .on_touch(move |_: &nsh_core::TouchEvent| touched())
    .on_wheel(move |_: &WheelEvent| touched())
    .child(when(|| !phone(), move || sidebar::sidebar(finding)))
    .child(
        view()
            .flex_1()
            .min_w(px(0.0))
            .child(when(move || store.damaged(), damage))
            .child(when(
                move || {
                    !store.damaged() && !reminded.get() && store.manages() && store.without_a_copy().is_some()
                },
                move || no_copy(move || reminded.set(true)),
            ))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .style_when(move || !store.at_till(), |s| s.hidden())
                    .child(ui::guarded(checkout::checkout)),
            )
            .child(dynamic(move || {
                let screen = store.screen();
                (screen != Screen::Till)
                    .then(|| untracked(|| ui::guarded(move || untracked(|| screens::screen(screen.clone())))))
            }))
            .child(when(|| phone() && !typing_on_screen(), sidebar::tab_bar)),
    )
    .child(when(move || store.asks_to_leave(), leave_dialog))
    .child(ui::guarded(checkout::ask))
    .child(find::find(cart, finding, reading_keys, waiting))
    .child(keys::keys(store, reading_keys, waiting))
    .children(native().reports_window(touched))
    // Last, so it is over whatever asked for it.
    .child(dynamic(move || {
        store
            .waiting()
            .map(|w| untracked(|| approval::approval(&w).into_element()))
    }))
}

/// How the scanner that types was set up.
pub(super) fn scanner(store: Till) -> detector::Config {
    let p = store.preferences();
    detector::Config {
        max_inter_key_ms: i64::from(p.scanner_max_key_gap_ms),
        suffix: match p.scanner_suffix.as_str() {
            "tab" => detector::Suffix::Tab,
            "none" => detector::Suffix::None,
            _ => detector::Suffix::Enter,
        },
        ..detector::Config::default()
    }
}

/// Where a person types digits, a slow scanner's steady rhythm is also theirs.
pub(super) fn fast_only(config: detector::Config) -> detector::Config {
    detector::Config {
        slow_max_inter_key_ms: 0,
        ..config
    }
}

/// Where a code goes, from whichever scanner it came: to the screen that takes codes, else on the
/// bill. A dialog that asks for a staff card gets it first. A scan that can go nowhere is said out
/// loud.
fn route_scan(cart: Cart, overlays: Overlays, raw: String, id: ScanEventId) {
    let store = cart.till;
    if store.card(&raw) {
        return;
    }
    let (at_till, dialog) = untracked(|| (store.at_till(), overlays.any()));
    if untracked(|| store.waiting().is_some()) {
        cart.refuse_scan(t!("checkout.finish_the_approval_then_scan"));
    } else if dialog && !(at_till && untracked(|| cart.asking().is_some())) {
        cart.refuse_scan(t!("checkout.close_this_then_scan"));
    } else if !dialog && store.heard(&raw) {
    } else if at_till {
        cart.scanned(raw, id);
    } else {
        cart.refuse_scan(t!("checkout.go_to_the_till_to_scan"));
    }
}

/// Scanners on a serial port or as a USB device: their scans go where typed ones go.
pub(super) fn hear_scanners(store: Till, scanned: impl Fn(String, ScanEventId) + 'static) {
    use tokio::sync::broadcast::error::RecvError;
    let Some((mut scans, _)) = store.with_services(pos_runtime::AppServices::scanner_events) else {
        return;
    };
    spawn(async move {
        loop {
            match scans.recv().await {
                Ok(scan) => scanned(scan.raw, scan.scan_event_id),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Over every screen while the till runs on damaged data. Whoever is there can see to it: the
/// repair itself asks for the owner's PIN.
fn damage() -> impl IntoElement {
    let open = signal(false);
    ui::row()
        .flex_wrap()
        .gap_3()
        .px_4()
        .pt_3()
        .child(
            ui::banner(Tone::Danger, || t!("recover.damaged_repair_it_now"))
                .flex_1()
                .min_w(px(220.0)),
        )
        .child(ui::button(
            Kind::Danger,
            || t!("recover.repair"),
            move || open.set(true),
        ))
        .child(when(open, move || {
            ui::modal(
                || t!("recover.this_tills_data_is_damaged"),
                Width::Medium,
                move || open.set(false),
                repair(),
            )
        }))
}

/// For who runs the shop: no copy of the data has left the till for long. The owner can go and see
/// to it; a manager can tell them, or plug the stick in.
fn no_copy(later: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store = till();
    ui::row()
        .flex_wrap()
        .gap_3()
        .px_4()
        .pt_3()
        .child(
            ui::banner(Tone::Warning, move || {
                let says = without_a_copy(store.without_a_copy().unwrap_or_default());
                format!("{says} {}", t!("backups.plug_the_stick_in"))
            })
            .flex_1()
            .min_w(px(220.0)),
        )
        .children(untracked(|| store.owns()).then(|| {
            ui::button(
                Kind::Secondary,
                || t!("settings.backups"),
                move || {
                    later();
                    store.go(Screen::Settings {
                        group: Some("backups".into()),
                    });
                },
            )
        }))
        .child(ui::button(Kind::Ghost, || t!("backups.later"), later))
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
    let touched = move || store.used();
    let after = computed(move || store.preferences().lock_timeout_secs);
    effect(move || {
        let secs = after.get();
        if secs == 0 {
            return;
        }
        touched();
        set_interval(Duration::from_secs(1), move || {
            if store.unused_for() >= Duration::from_secs(u64::from(secs)) {
                store.idle();
            }
        });
    });
    touched
}
