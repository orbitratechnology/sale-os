//! The app's text styles. Money and quantities use tabular figures, so columns line up and a
//! changing total does not shift.

use super::tokens::Tone;
use super::touch::touch;
use nsh_base::theme;
use nsh_core::prelude::*;

/// Words people read, a little larger where the screen is held in the hand or pressed.
fn readable(t: Text) -> Text {
    t.text_size(|| px(if touch() { 15.0 } else { 14.0 }))
        .line_height(|| px(if touch() { 21.0 } else { 20.0 }))
}

/// A screen's title.
pub fn title(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_2xl()
        .font_weight(FontWeight::BOLD)
        .text_color(move || theme().foreground)
        .role(AccessibilityRole::Header)
        .accessibility_level(1_u32)
}

/// A section's or a dialog's title.
pub fn heading(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_lg()
        .font_weight(FontWeight::BOLD)
        .text_color(move || theme().foreground)
        .role(AccessibilityRole::Header)
        .accessibility_level(2_u32)
}

pub fn body(content: impl IntoReactive<SharedString>) -> Text {
    readable(text(content)).text_color(move || theme().foreground)
}

pub fn strong(content: impl IntoReactive<SharedString>) -> Text {
    body(content).font_weight(FontWeight::SEMIBOLD)
}

/// Secondary text: help, dates, units.
pub fn muted(content: impl IntoReactive<SharedString>) -> Text {
    readable(text(content)).text_color(move || theme().muted_foreground)
}

pub fn caption(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

/// Text that carries a meaning.
pub fn toned(tone: Tone, content: impl IntoReactive<SharedString>) -> Text {
    readable(text(content)).text_color(move || tone.ink())
}

/// An amount or a quantity.
pub fn figure(content: impl IntoReactive<SharedString>) -> Text {
    body(content).tabular_nums().whitespace_nowrap()
}

/// Words at a size of their own. The usual sizes follow the screen, and what follows something
/// wins over what is fixed: so this follows nothing.
pub fn sized(says: Text, size: f32) -> Text {
    says.text_size(move || px(size))
        .line_height(move || px((size * 1.35).round()))
}

/// "Tea 200 g" does not break before its unit.
pub fn unbroken(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((before, unit))
            if unit.chars().count() <= 3 && before.ends_with(|c: char| c.is_ascii_digit()) =>
        {
            format!("{before}\u{a0}{unit}")
        }
        _ => name.to_owned(),
    }
}

/// The largest figure on the screen; a long amount gets smaller rather than wrapping. `size` is
/// that of a short one.
pub fn big(amount: impl Fn() -> String + Clone + 'static, size: f32) -> Text {
    let length = amount.clone();
    figure(amount)
        .text_size(move || {
            px(match length().chars().count() {
                0..=9 => size,
                10..=12 => size * 0.82,
                _ => size * 0.62,
            })
        })
        .line_height(move || px((size * 1.2).round()))
        .number_of_lines(1)
        .font_weight(FontWeight::BOLD)
}
