//! Buttons. One look per meaning; a screen has at most one [`Kind::Primary`] or [`Kind::Pay`].

use super::icons::icon;
use super::tokens;
use nsh_base::{ButtonElement, theme, tooltip};
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The default action of a form or a dialog.
    Primary,
    #[default]
    Secondary,
    /// In a toolbar or a row, where a border would be noise.
    Ghost,
    /// Destroys something.
    Danger,
    /// Takes the customer's money.
    Pay,
}

impl Kind {
    fn fill(self) -> AdaptiveColor {
        match self {
            Kind::Primary => theme().primary,
            Kind::Secondary => theme().background,
            Kind::Ghost => transparent_black().into(),
            Kind::Danger => theme().destructive,
            Kind::Pay => tokens::pay(),
        }
    }

    fn ink(self) -> AdaptiveColor {
        match self {
            Kind::Primary => theme().primary_foreground,
            Kind::Secondary | Kind::Ghost => theme().foreground,
            Kind::Danger => tokens::destructive_foreground(),
            Kind::Pay => tokens::pay_foreground(),
        }
    }

    /// Filled kinds fade while pointed at; the others take the accent.
    fn filled(self) -> bool {
        matches!(self, Kind::Primary | Kind::Danger | Kind::Pay)
    }
}

/// The button's box, without content.
fn frame(kind: Kind, on_press: impl Fn() + 'static) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(on_press)
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(tokens::control_height())
        .rounded(move || theme().radius)
        .bg(move || kind.fill())
        .text_color(move || kind.ink())
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(1.0))
                .outline_color(move || theme().ring)
        })
        .disabled_style(|s| s.opacity(0.45));
    let b = if kind == Kind::Secondary {
        b.border_1().border_color(move || theme().input)
    } else {
        b
    };
    if kind.filled() {
        b.hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.8))
    } else {
        b.hover(|s| s.bg(move || theme().accent))
            .active(|s| s.opacity(0.7))
    }
}

/// A button with a label. Add [`hint`] after it for its key.
pub fn button(
    kind: Kind,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(kind, on_press)
        .px_3()
        .py_1()
        .child(text(label).text_sm().font_weight(FontWeight::MEDIUM))
}

/// A button with an icon before its label.
pub fn icon_button(
    kind: Kind,
    src: ImageAsset,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(kind, on_press)
        .px_3()
        .py_1()
        .child(icon(src, move || kind.ink()))
        .child(text(label).text_sm().font_weight(FontWeight::MEDIUM))
}

/// Words that open something, inside other text.
pub fn link(label: impl IntoReactive<SharedString>, on_press: impl Fn() + 'static) -> ButtonElement {
    nsh_base::button()
        .on_press(on_press)
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(tokens::control_height())
        .rounded(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(super::body(label).flex_1())
        .child(super::quiet_icon(super::icons::CHEVRON_RIGHT))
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
    nsh_base::button()
        .on_press(on_press)
        .accessibility_label(move || Some(SharedString::from(name())))
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .min_h(tokens::control_height())
        .rounded(px(6.0))
        .style_when(current, |s| s.bg(move || theme().accent))
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(src, move || {
            if current.get() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }))
        .child(
            super::body(label)
                .text_sm()
                .flex_1()
                .number_of_lines(1)
                .style_when(current, |s| s.font_weight(FontWeight::MEDIUM)),
        )
        .children(key.map(|k| super::caption(key_label(k))))
}

/// [`nav_item`] in a sidebar folded to its icons: the name and the key are its tooltip.
pub fn nav_icon(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    current: Memo<bool>,
    key: Option<&str>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let name = label.clone();
    let key = key.map(key_label);
    let says = move || match &key {
        Some(key) => format!("{} · {key}", label()),
        None => label(),
    };
    tool_button(src, says, on_press)
        .accessibility_label(move || Some(SharedString::from(name())))
        .style_when(current, |s| s.bg(move || theme().accent))
}

/// What a phone's [`tab_item`]s stand on, at the bottom of the window.
pub fn tab_row() -> View {
    view()
        .flex_row()
        .border_t_1()
        .border_color(move || theme().border)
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
            theme().foreground
        } else {
            theme().muted_foreground
        }
    };
    let name = label.clone();
    nsh_base::button()
        .on_press(on_press)
        .accessibility_label(move || Some(SharedString::from(name())))
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .min_h(px(52.0))
        .child(icon(src, ink))
        .child(super::body(label).text_xs().text_color(ink))
}

/// A button that is only an icon: its name shows as a tooltip and is what a screen reader says.
pub fn tool_button(
    src: ImageAsset,
    label: impl Fn() -> String + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let name = label.clone();
    frame(Kind::Ghost, on_press)
        .w(tokens::control_height())
        .accessibility_label(move || Some(SharedString::from(name())))
        .child(icon(src, move || theme().foreground))
        .tooltip(tip(label))
}

/// An action beside the main one at a page's top: only its icon on a phone.
pub fn minor_button(
    src: ImageAsset,
    label: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(
        || window().width.0 < 760.0,
        move || tool_button(src, label, on_press),
    )
    .otherwise(move || icon_button(Kind::Ghost, src, label, on_press))
}

/// A tool on a phone: its icon with its name under it.
pub fn stacked_button(
    src: ImageAsset,
    label: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    frame(Kind::Ghost, on_press)
        .flex_col()
        .gap(px(2.0))
        .px_1()
        .accessibility_label(move || Some(SharedString::from(label())))
        .child(icon(src, move || theme().foreground))
        .child(
            text(label)
                .text_xs()
                .number_of_lines(1)
                .text_color(move || theme().foreground),
        )
}

/// A tooltip's look.
pub fn tip(label: impl Fn() -> String + 'static) -> nsh_base::TooltipElement {
    tooltip()
        .rounded(px(6.0))
        .bg(move || theme().foreground)
        .px_2()
        .py_1()
        .child(text(label).text_xs().text_color(move || theme().background))
}

/// The key that does the same as the button it is in, written as this system writes it. Nothing
/// where there is no keyboard to press it on.
pub fn hint(key: &str) -> Option<impl IntoElement + use<>> {
    (!tokens::touch()).then(|| text(key_label(key)).text_xs().opacity(0.65))
}
