//! A menu that opens from a button: things done now and then.

use super::icons::{self, quiet_icon};
use super::tokens::{self, Lift, Pace, Tone, eased, lifted};
use super::typography::{body, caption, sized, strong};
use nsh_base::{MenuElement, menu, menu_item, menu_separator, theme};
use nsh_core::prelude::*;

/// What opens over the page: its shadow, and that it grows from what opened it.
pub(super) fn floating<S: Styled>(s: S) -> S {
    eased(lifted(s, Lift::Floating), Pace::Instant)
}

/// The box a menu's items are in.
fn popup<S: Styled>(s: S) -> S {
    floating(
        // On a phone it is a sheet at the foot of the screen, over the home indicator.
        s.p(px(6.0))
            .pb(move || {
                px(6.0)
                    + if super::touch() {
                        safe_area().bottom
                    } else {
                        px(0.0)
                    }
            })
            .min_w(px(220.0))
            .rounded(px(16.0))
            .bg(move || theme().popover),
    )
}

/// A menu's look, opened by `trigger`.
fn frame(name: impl Fn() -> String + 'static, trigger: View) -> MenuElement {
    menu()
        .offset(px(4.0))
        .popup_style(popup)
        .popup_starting_style(tokens::unborn)
        .popup_ending_style(|s| s.opacity(0.0))
        // The menu's own name is not the button's: a screen reader needs both on the trigger.
        .trigger(
            trigger
                .role(AccessibilityRole::Button)
                .label(name)
                .items_center()
                .justify_center()
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring)),
        )
}

/// Behind three dots.
pub fn more_menu(name: impl Fn() -> String + 'static) -> MenuElement {
    frame(
        name,
        view()
            .size(tokens::control_height)
            .rounded(move || theme().radius)
            .child(quiet_icon(icons::ELLIPSIS)),
    )
}

/// Behind its own name.
pub fn named_menu(src: ImageAsset, name: impl Fn() -> String + Clone + 'static) -> MenuElement {
    frame(
        name.clone(),
        view()
            .flex_row()
            .gap_2()
            .px_3()
            .min_h(tokens::control_height)
            .rounded(move || theme().radius)
            .border_1()
            .border_color(move || theme().input)
            .bg(move || theme().card)
            .child(quiet_icon(src))
            .child(body(name))
            .child(quiet_icon(icons::CHEVRON_DOWN)),
    )
}

/// A state in a word or two, for the top of the window.
pub fn pill(tone: impl Fn() -> Tone + Copy + 'static, says: impl Fn() -> String + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(14.0))
        .min_h(tokens::snug_height)
        .rounded_full()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .bg(move || match tone() {
            Tone::Good | Tone::Neutral => theme().card,
            other => other.soft(),
        })
        .child(super::dot(tone))
        .child(sized(strong(says), 13.5).number_of_lines(1).flex_shrink(1.0))
}

/// The same, which says more when it is pressed.
pub fn pill_button(
    tone: impl Fn() -> Tone + Copy + 'static,
    says: impl Fn() -> String + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    super::button::frameless(on_press)
        .accessibility_label(move || Some(SharedString::from(says())))
        .rounded_full()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .child(pill(tone, says))
}

/// The same with a menu.
pub fn pill_menu(
    tone: impl Fn() -> Tone + Copy + 'static,
    says: impl Fn() -> String + Copy + 'static,
) -> MenuElement {
    frame(says, pill(tone, says).child(quiet_icon(icons::CHEVRON_DOWN)))
}

/// Behind a tile, which brings its own look: the menu opens under it.
pub(super) fn from_tile(name: impl Fn() -> String + 'static, tile: View) -> MenuElement {
    menu()
        .offset(px(4.0))
        .popup_style(popup)
        .popup_starting_style(tokens::unborn)
        .popup_ending_style(|s| s.opacity(0.0))
        .trigger(tile.role(AccessibilityRole::Button).label(name))
}

/// One of a few: how many there are of it, and what it costs.
pub(super) fn menu_choice(
    name: String,
    detail: String,
    price: String,
    act: Box<dyn Fn()>,
) -> impl IntoElement {
    menu_item()
        .on_select(act)
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .px_3()
        .min_h(tokens::tall_height)
        .rounded(px(10.0))
        .focus(|s| s.bg(move || theme().accent))
        .child(
            view()
                .flex_shrink(1.0)
                .child(super::typography::strong(name))
                .children((!detail.is_empty()).then(|| caption(detail))),
        )
        .child(super::typography::figure(price))
}

pub fn menu_action(
    src: ImageAsset,
    name: impl Fn() -> String + 'static,
    off: impl Fn() -> bool + 'static,
    act: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .disabled(off)
        .on_select(act)
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .min_h(tokens::control_height)
        .rounded(px(10.0))
        .focus(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .child(quiet_icon(src))
        .child(body(name).flex_shrink(1.0))
}

/// Parts the items of a menu, with what the next ones are.
pub fn menu_section(name: impl Fn() -> String + 'static) -> View {
    view()
        .child(menu_separator().h(px(1.0)).my_1().bg(move || theme().border))
        .child(caption(name).px_3().py_1())
}
