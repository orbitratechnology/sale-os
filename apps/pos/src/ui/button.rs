//! Buttons. One look per meaning; a screen has at most one [`Kind::Primary`].

use super::icons::icon;
use super::tokens::{self, Pace};
use super::touch::touch;
use nsh_base::{ButtonElement, theme, tooltip};
use nsh_core::platform::InputModality;
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The thing most people came to do.
    Primary,
    #[default]
    Secondary,
    /// One of several beside each other on a card, where borders would be noise.
    Soft,
    /// In a toolbar or a row, where a fill would be noise too.
    Ghost,
    /// Destroys something.
    Danger,
}

impl Kind {
    fn fill(self) -> AdaptiveColor {
        match self {
            Kind::Primary => theme().primary,
            Kind::Secondary => theme().card,
            Kind::Soft => theme().muted,
            Kind::Ghost => transparent_black().into(),
            Kind::Danger => theme().destructive,
        }
    }

    fn ink(self) -> AdaptiveColor {
        match self {
            Kind::Primary => theme().primary_foreground,
            Kind::Secondary | Kind::Soft | Kind::Ghost => theme().foreground,
            Kind::Danger => tokens::destructive_foreground(),
        }
    }

    /// Filled kinds fade while pointed at; the others take the accent.
    fn filled(self) -> bool {
        matches!(self, Kind::Primary | Kind::Danger)
    }
}

/// Not for the key a scanner ends a code with, whichever button has the keyboard.
pub fn by_hand(act: impl Fn() + 'static) -> impl Fn() + 'static {
    move || {
        let key = untracked(input_modality) == Some(InputModality::Keyboard);
        if !(key && crate::scan::is_typing()) {
            act();
        }
    }
}

/// The button's box, without content.
/// Its height and corners follow the device and the theme, and so win over a plain value set later:
/// another size is given as a closure.
fn frame(kind: Kind, on_press: impl Fn() + 'static) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(by_hand(on_press))
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(tokens::control_height)
        .rounded(move || theme().radius)
        .bg(move || kind.fill())
        .text_color(move || kind.ink())
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
        .disabled_style(|s| s.opacity(0.45));
    let b = if kind == Kind::Secondary {
        b.border_1().border_color(move || theme().input)
    } else {
        b
    };
    let b = tokens::eased(b, Pace::Instant);
    if kind.filled() {
        b.hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.85).scale(PRESSED))
    } else {
        b.hover(|s| s.bg(move || theme().accent))
            .active(|s| s.bg(tokens::selected).scale(PRESSED))
    }
}

/// How much of its size a pressed button keeps.
pub const PRESSED: f32 = 0.97;

fn named(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_size(|| px(if touch() { 15.0 } else { 14.0 }))
        .line_height(px(20.0))
        .font_weight(FontWeight::SEMIBOLD)
}

/// A button with a label. Add [`hint`] after it for its key.
pub fn button(
    kind: Kind,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(kind, on_press).px_4().py_1().child(named(label))
}

/// A button with an icon before its label.
pub fn icon_button(
    kind: Kind,
    src: ImageAsset,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(kind, on_press)
        .px_4()
        .py_1()
        .child(icon(src, move || kind.ink()))
        .child(named(label))
}

/// The one that the whole screen leads to, such as *Pay*: large, and at the foot of its card.
pub fn main_button(label: impl IntoReactive<SharedString>, on_press: impl Fn() + 'static) -> ButtonElement {
    frame(Kind::Primary, on_press)
        .min_h(|| px(if touch() { 64.0 } else { 60.0 }))
        .px_5()
        .gap_3()
        .rounded(|| px(16.0))
        .child(text(label).text_lg().font_weight(FontWeight::BOLD))
}

/// One of a few ways to go on, told apart by its mark: a way to pay, a kind of stock document.
pub fn choice_button(
    mark: super::Mark,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(Kind::Secondary, on_press)
        .justify_start()
        .gap_3()
        .p_2()
        .pr_3()
        .min_h(|| px(60.0))
        .rounded(|| px(14.0))
        .child(mark.show(super::Slot::Small))
        .child(super::strong(label).flex_1().number_of_lines(2))
}

/// How a [`round_button`] stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    /// The one pressed less often: a minus.
    Quiet,
    Soft,
    Filled,
    /// Over a picture.
    Raised,
}

/// A plus or a minus. `label` is what a screen reader says.
pub fn round_button(
    look: Round,
    src: ImageAsset,
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    round(frame(Kind::Ghost, on_press), look, src)
        .accessibility_label(move || Some(SharedString::from(label())))
}

/// The look of a [`round_button`] on something that is pressed as a whole.
pub(super) fn round_sign(look: Round, src: ImageAsset) -> View {
    round(view().items_center().justify_center(), look, src)
}

fn round<S: Styled + ParentElement>(s: S, look: Round, src: ImageAsset) -> S {
    let fill = move || match look {
        Round::Quiet => theme().accent,
        Round::Soft => tokens::selected(),
        Round::Filled => theme().primary,
        Round::Raised => theme().card,
    };
    let ink = move || match look {
        Round::Quiet => theme().foreground,
        Round::Soft | Round::Raised => tokens::selected_ink(),
        Round::Filled => theme().primary_foreground,
    };
    s.size(tokens::snug_height)
        .min_h(|| px(0.0))
        .flex_shrink(0.0)
        .rounded(|| px(999.0))
        .bg(fill)
        .child(icon(src, ink))
}

/// One of a few ways, side by side: its picture, and under it a word. `name` says it in full;
/// `key` does the same as pressing it.
pub fn way_button(
    mark: super::Mark,
    short: impl IntoReactive<SharedString>,
    name: impl Fn() -> String + 'static,
    key: impl Fn() -> &'static str + 'static,
    on: Memo<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(by_hand(on_press))
        .accessibility_label(move || Some(SharedString::from(name())))
        .flex_1()
        .w(px(0.0))
        .min_h(px(72.0))
        .px_1()
        .py_2()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .rounded(px(16.0))
        .border(px(1.5))
        .border_color(move || if on.get() { theme().primary } else { theme().border })
        .bg(move || {
            if on.get() {
                tokens::selected()
            } else {
                theme().card
            }
        })
        .accessibility_state(is_here(on));
    tokens::eased(b, Pace::Instant)
        .hover(|s| s.opacity(0.85))
        .active(|s| s.scale(PRESSED))
        .disabled_style(|s| s.opacity(0.5))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
        .child(mark.show(super::Slot::Tiny))
        .child(
            super::typography::caption(short)
                .font_weight(FontWeight::SEMIBOLD)
                .number_of_lines(1),
        )
        // In its corner, out of the word's way. One with Shift has no room there; F1 tells it.
        .children((!touch()).then(|| {
            super::typography::caption(move || {
                let key = key();
                if key.contains('+') {
                    String::new()
                } else {
                    key_label(key)
                }
            })
            .text_size(px(10.0))
            .line_height(px(12.0))
            .absolute()
            .top(px(5.0))
            .right(px(6.0))
        }))
}

/// Something to press that brings its own look, such as a picture.
pub fn frameless(on_press: impl Fn() + 'static) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(by_hand(on_press))
        .rounded(px(14.0))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        });
    tokens::eased(b, Pace::Instant)
        .hover(|s| s.opacity(0.8))
        .active(|s| s.scale(PRESSED))
}

/// Words that open something, inside other text.
pub fn link(label: impl IntoReactive<SharedString>, on_press: impl Fn() + 'static) -> ButtonElement {
    nsh_base::button()
        .on_press(by_hand(on_press))
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(tokens::control_height)
        .rounded(px(10.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(super::body(label).flex_1())
        .child(super::quiet_icon(super::icons::CHEVRON_RIGHT))
}

/// Says that this is the place one is at.
fn is_here(current: Memo<bool>) -> impl Fn() -> AccessibilityState + 'static {
    move || AccessibilityState {
        selected: current.get(),
        ..AccessibilityState::default()
    }
}

/// A place to go, in a list of them. `key` is the one that goes there too.
pub fn nav_item(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    current: Memo<bool>,
    key: Option<&str>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let name = label.clone();
    let ink = move || {
        if current.get() {
            tokens::selected_ink()
        } else {
            theme().foreground
        }
    };
    frame(Kind::Ghost, on_press)
        .accessibility_label(move || Some(SharedString::from(name())))
        .accessibility_state(is_here(current))
        .justify_start()
        .gap_3()
        .px_3()
        .hover(move |s| {
            s.bg(move || {
                if current.get() {
                    tokens::selected()
                } else {
                    theme().accent
                }
            })
        })
        .style_when(current, |s| s.bg(tokens::selected))
        .child(icon(src, ink))
        .child(super::strong(label).flex_1().number_of_lines(1).text_color(ink))
        .children(key.map(|k| super::caption(key_label(k))))
}

/// A place to go on the rail at the window's side: its icon over its name. Its key is in the tip.
pub fn rail_item(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    current: Memo<bool>,
    key: Option<&str>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let (name, tells) = (label.clone(), label.clone());
    let key = key.map(key_label);
    let ink = move || {
        if current.get() {
            theme().primary_foreground
        } else {
            theme().muted_foreground
        }
    };
    let b = frame(Kind::Ghost, on_press)
        .accessibility_label(move || Some(SharedString::from(name())))
        .accessibility_state(is_here(current))
        .flex_col()
        .gap(px(3.0))
        .px_1()
        .py(px(4.0))
        // All ten of them in the height of a small screen.
        .min_h(|| {
            px(if window().height.0 < 800.0 {
                52.0
            } else if touch() {
                62.0
            } else {
                58.0
            })
        })
        .rounded(|| px(14.0))
        .hover(move |s| {
            s.bg(move || {
                if current.get() {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .style_when(current, |s| s.bg(move || theme().primary))
        .child(icon(src, ink).size(px(22.0)))
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .number_of_lines(2)
                .text_center()
                .text_color(ink),
        );
    match key {
        Some(key) => b.tooltip(tip(move || format!("{} · {key}", tells()))),
        None => b,
    }
}

/// What a phone's [`tab_item`]s stand on, at the bottom of the window.
pub fn tab_row() -> View {
    view()
        .flex_row()
        .bg(move || theme().card)
        .pb_safe_area_plus(px(0.0))
}

/// A place to go on a phone: its icon over its name.
pub fn tab_item(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    current: Memo<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let ink = move || {
        if current.get() {
            tokens::selected_ink()
        } else {
            theme().muted_foreground
        }
    };
    let name = label.clone();
    nsh_base::button()
        .on_press(by_hand(on_press))
        .accessibility_label(move || Some(SharedString::from(name())))
        .accessibility_state(is_here(current))
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .min_h(px(60.0))
        .child(
            view()
                .w(px(56.0))
                .h(px(28.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .style_when(current, |s| s.bg(tokens::selected))
                .child(icon(src, ink).size(px(20.0))),
        )
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
        )
}

/// A button that is only an icon: its name shows as a tooltip and is what a screen reader says.
pub fn tool_button(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let name = label.clone();
    frame(Kind::Ghost, on_press)
        .w(tokens::control_height)
        .accessibility_label(move || Some(SharedString::from(name())))
        .child(icon(src, move || theme().foreground).size(px(20.0)))
        .tooltip(tip(label))
}

/// An action beside the main one at a page's top: only its icon on a phone.
pub fn minor_button(
    src: ImageAsset,
    label: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(tokens::phone, move || tool_button(src, label, on_press))
        .otherwise(move || icon_button(Kind::Ghost, src, label, on_press))
}

/// One of several tools beside each other, where there is no room for its name beside its icon.
pub fn stacked_button(
    src: ImageAsset,
    label: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(Kind::Soft, on_press)
        .flex_col()
        .gap(px(3.0))
        .px_1()
        .min_h(|| px(56.0))
        .rounded(|| px(14.0))
        .accessibility_label(move || Some(SharedString::from(label())))
        .child(icon(src, move || theme().foreground))
        .child(
            text(label)
                .text_xs()
                .line_height(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(2)
                .text_center()
                .text_color(move || theme().foreground),
        )
}

/// A small one beside others, for what is done often: its picture and its name, and its key in the tip.
pub fn chip_button(
    src: ImageAsset,
    label: impl Fn() -> String + Copy + 'static,
    key: Option<&'static str>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(Kind::Soft, on_press)
        .gap(px(6.0))
        .px_3()
        .min_h(tokens::snug_height)
        .rounded(|| px(24.0))
        .accessibility_label(move || Some(SharedString::from(label())))
        .tooltip(tip(move || match key.filter(|_| !touch()) {
            Some(key) => format!("{}  {}", label(), key_label(key)),
            None => label(),
        }))
        .child(icon(src, move || theme().foreground).size(px(16.0)))
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || theme().foreground),
        )
}

/// A tooltip's look.
pub fn tip(label: impl Fn() -> String + 'static) -> nsh_base::TooltipElement {
    tooltip()
        .rounded(px(8.0))
        .bg(move || theme().foreground)
        .px(px(10.0))
        .py(px(6.0))
        .child(text(label).text_xs().text_color(move || theme().background))
}

/// The key that does the same as the button it is in, written as this system writes it. Nothing
/// where there is no keyboard to press it on.
pub fn hint(key: &str) -> Option<impl IntoElement + use<>> {
    (!touch()).then(|| text(key_label(key)).text_xs().opacity(0.75))
}

/// A key as it stands on the keyboard.
pub fn key_cap(key: &str) -> View {
    view()
        .px_2()
        .py(px(3.0))
        .rounded(px(8.0))
        .bg(move || theme().muted)
        .child(super::strong(key_label(key)).text_size(px(13.0)))
}

/// The same outside a button, whose text colour it would take.
pub fn key(key: &str) -> Option<impl IntoElement + use<>> {
    (!touch()).then(|| super::caption(key_label(key)))
}
