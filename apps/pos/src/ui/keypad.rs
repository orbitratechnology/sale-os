//! Numbers to press: for a PIN and for money, where a finger is nearer than the keyboard.

use super::button::PRESSED;
use super::icons::{self, icon};
use super::row;
use super::tokens::{self, Pace};
use super::typography::{figure, sized};
use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

/// A large key. The field that is typed in keeps the keyboard.
pub fn pad_key(name: impl Fn() -> String + 'static, on_press: impl Fn() + 'static) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(super::button::by_hand(on_press))
        .focusable(false)
        .accessibility_label(move || Some(SharedString::from(name())))
        .flex_1()
        .min_h(|| px(54.0))
        .px_1()
        .items_center()
        .justify_center()
        .rounded(px(16.0))
        .bg(move || theme().muted);
    tokens::eased(b, Pace::Instant)
        .hover(|s| s.opacity(0.85))
        .active(|s| s.scale(PRESSED).opacity(0.7))
        .disabled_style(|s| s.opacity(0.4))
}

fn digits(says: &str) -> Text {
    sized(figure(says.to_owned()), 22.0).font_weight(FontWeight::SEMIBOLD)
}

/// 1 to 9, and under them the point, zero and back. It writes into `text`.
pub fn number_pad(text: Signal<String>, point: impl Fn() -> bool + 'static, high: fn() -> f32) -> View {
    let press = move |c: char| {
        text.update(|t| {
            // One point, and nothing longer than any amount.
            if t.len() < 12 && !(c == '.' && t.contains('.')) {
                t.push(c);
            }
        });
    };
    let key = move |c: char| {
        pad_key(move || c.to_string(), move || press(c))
            .min_h(move || px(high()))
            .child(digits(&c.to_string()))
    };
    let line = |keys: [char; 3]| row().gap_2().children(keys.map(key));
    view()
        .gap_2()
        .child(line(['1', '2', '3']))
        .child(line(['4', '5', '6']))
        .child(line(['7', '8', '9']))
        .child(
            row()
                .gap_2()
                .child(key('.').disabled(move || !point()))
                .child(key('0'))
                .child(
                    pad_key(
                        || t!("auth.delete_last_digit"),
                        move || {
                            text.update(|t| {
                                t.pop();
                            });
                        },
                    )
                    .min_h(move || px(high()))
                    .child(icon(icons::DELETE, move || theme().foreground).size(px(22.0))),
                ),
        )
}
