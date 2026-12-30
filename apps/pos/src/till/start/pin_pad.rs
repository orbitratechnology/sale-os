//! A PIN pad for fingers, mouse and keyboard. It shows dots; the PIN is never on screen.

use crate::ui::{self, icons};
use nsh_base::theme;
use nsh_core::keymap::Keystroke;
use nsh_core::prelude::*;
use pos_domain::staff::StaffCard;
use std::rc::Rc;

/// No reader pauses this long within a card.
const PAUSE_MS: f64 = 100.0;

pub const LEAST: usize = 4;
pub const MOST: usize = 8;

/// `pin` holds what was typed. Digits, Backspace and Enter work from the keyboard while the pad
/// has it, which it takes as it appears. A card reader types there too: the window hears the card
/// ([`crate::till::state::Till::take_cards`]), and the reader's Enter is not the person's.
pub fn pin_pad(
    label: impl Fn() -> String + 'static,
    pin: Signal<String>,
    disabled: impl Fn() -> bool + Clone + 'static,
    on_submit: impl Fn() + 'static,
) -> impl IntoElement {
    let pad = element_ref();
    let submit: Rc<dyn Fn()> = Rc::new(on_submit);
    let ready = move || pin.with(|p| p.chars().count() >= LEAST);
    let add = move |c: char| {
        pin.update(|p| {
            if p.len() < MOST {
                p.push(c);
            }
        });
    };
    let back = move || {
        pin.update(|p| {
            p.pop();
        });
    };
    ui::focus_as_it_appears(pad);
    ui::Typing::hold();

    let (off, enter) = (disabled.clone(), submit.clone());
    let digit = {
        let off = disabled.clone();
        move |c: char| {
            let off = off.clone();
            pin_key(move || c.to_string(), off, move || add(c))
                .child(ui::sized(ui::strong(c.to_string()), 24.0))
        }
    };
    let row = || ui::row().gap_3();
    // How many keys came one right after another. A card has more of them than a PIN typed fast.
    let run = stored((0.0_f64, 0_usize));
    let (off_back, off_enter, press) = (disabled.clone(), disabled, submit);
    view()
        .element_ref(&pad)
        .focusable(true)
        .role(AccessibilityRole::Group)
        .label(move || SharedString::from(label()))
        .items_center()
        .gap_5()
        // Enter signs in, also when the digit pressed last has the keyboard.
        .capture_keys(|| {
            KeyCapture::keys(
                ["enter", "backspace"]
                    .iter()
                    .filter_map(|k| Keystroke::parse_with(k, false).ok()),
            )
        })
        .on_key_down(move |e: &KeyEvent| {
            let m = &e.modifiers;
            if off() || m.ctrl || m.alt || m.cmd {
                return;
            }
            if e.key.chars().count() == 1 {
                run.with(|(last, n)| {
                    *n = if e.timestamp - *last < PAUSE_MS { *n + 1 } else { 1 };
                    *last = e.timestamp;
                });
            }
            match e.key.as_ref() {
                "Enter" if crate::scan::is_typing() && run.with(|r| r.1) >= StaffCard::LEAST => {
                    pin.set(String::new());
                }
                "Enter" if untracked(ready) => enter(),
                "Backspace" => back(),
                k => {
                    if let Some(c) = k.chars().next().filter(|c| k.len() == 1 && c.is_ascii_digit()) {
                        add(c);
                    }
                }
            }
        })
        .child(dots(pin))
        .child(
            view()
                .gap_3()
                .child(row().child(digit('1')).child(digit('2')).child(digit('3')))
                .child(row().child(digit('4')).child(digit('5')).child(digit('6')))
                .child(row().child(digit('7')).child(digit('8')).child(digit('9')))
                .child(
                    row()
                        .child(
                            pin_key(|| t!("auth.delete_last_digit"), off_back, back)
                                .child(ui::icon(icons::DELETE, move || theme().foreground)),
                        )
                        .child(digit('0'))
                        .child(
                            pin_key(
                                || t!("common.sign_in"),
                                move || off_enter() || !ready(),
                                move || press(),
                            )
                            .bg(move || theme().primary)
                            .child(ui::icon(icons::ARROW_RIGHT, move || theme().primary_foreground)),
                        ),
                ),
        )
}

fn pin_key(
    name: impl Fn() -> String + 'static,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    nsh_base::button()
        .on_press(ui::by_hand(on_press))
        .disabled(disabled)
        .accessibility_label(move || Some(SharedString::from(name())))
        .w(px(92.0))
        .h(px(64.0))
        .items_center()
        .justify_center()
        .rounded(px(18.0))
        .bg(move || theme().muted)
        .hover(|s| s.opacity(0.85))
        .active(|s| s.scale(ui::PRESSED).opacity(0.65))
        .disabled_style(|s| s.opacity(0.4))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
}

fn dots(pin: Signal<String>) -> impl IntoElement {
    let count = computed(move || pin.with(String::len));
    ui::row()
        .gap_3()
        .h(px(16.0))
        .label(move || SharedString::from(t!("auth.n_digits_entered", n = count.get())))
        .accessible(true)
        .children((0..MOST).map(move |i| {
            view()
                .size(px(16.0))
                .rounded_full()
                .bg(move || {
                    if i < count.get() {
                        theme().primary
                    } else {
                        theme().input
                    }
                })
                // Four places to start with: a longer PIN adds its own.
                .style_when(move || i >= LEAST.max(count.get()), |s| s.hidden())
        }))
}
