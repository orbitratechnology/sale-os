//! The app's text styles. Money and quantities use tabular figures, so columns line up and a
//! changing total does not shift.

use super::tokens::Tone;
use nsh_base::theme;
use nsh_core::prelude::*;

/// A screen's title.
pub fn title(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().foreground)
        .role(AccessibilityRole::Header)
        .accessibility_level(1_u32)
}

/// A section's or a dialog's title.
pub fn heading(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().foreground)
        .role(AccessibilityRole::Header)
        .accessibility_level(2_u32)
}

pub fn body(content: impl IntoReactive<SharedString>) -> Text {
    text(content).text_sm().text_color(move || theme().foreground)
}

pub fn strong(content: impl IntoReactive<SharedString>) -> Text {
    body(content).font_weight(FontWeight::MEDIUM)
}

/// Secondary text: help, dates, units.
pub fn muted(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}

pub fn caption(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

/// Text that carries a meaning.
pub fn toned(tone: Tone, content: impl IntoReactive<SharedString>) -> Text {
    text(content).text_sm().text_color(move || tone.ink())
}

/// An amount or a quantity.
pub fn figure(content: impl IntoReactive<SharedString>) -> Text {
    body(content).tabular_nums().whitespace_nowrap()
}

/// The largest figure on the screen; a long amount gets smaller rather than wrapping.
pub fn big(amount: impl Fn() -> String + Clone + 'static) -> impl IntoElement {
    let length = amount.clone();
    figure(amount)
        .text_size(move || match length().chars().count() {
            0..=9 => px(52.0),
            10..=12 => px(42.0),
            _ => px(32.0),
        })
        .line_height(px(60.0))
        .number_of_lines(1)
        .font_weight(FontWeight::SEMIBOLD)
}
