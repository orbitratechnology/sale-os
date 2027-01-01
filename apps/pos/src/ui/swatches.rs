//! Colours to choose from.

use super::icons;
use crate::brand;
use nsh_base::{radio, radio_group, theme};
use nsh_core::prelude::*;

/// A dot of a colour, beside words about it.
pub fn colour_dot(hex: String) -> View {
    view()
        .size(px(18.0))
        .rounded_full()
        .border_1()
        .border_color(move || theme().border)
        .when_some(shade(&hex), |v, c| v.bg(c))
}

/// `#rrggbb` as the screen has it.
pub fn shade(hex: &str) -> Option<Hsla> {
    hex.parse().ok()
}

/// The colours that are offered, each by its name.
pub fn swatches(
    now: impl Fn() -> String + Copy + 'static,
    choose: impl Fn(&str) + Copy + 'static,
) -> impl IntoElement {
    radio_group()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .accessibility_label(|| Some(SharedString::from(t!("branding.colour"))))
        .children(brand::COLOURS.map(|(name, hex)| {
            let on = computed(move || now() == name);
            radio()
                .checked(on)
                .on_change(move |_: &bool| choose(name))
                .accessibility_label(move || Some(SharedString::from(brand::colour_name(name))))
                .tooltip(super::tip(move || brand::colour_name(name)))
                .size(super::tall_height)
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(3.0))
                .border_color(move || {
                    if on.get() {
                        theme().foreground
                    } else {
                        theme().card
                    }
                })
                .when_some(shade(hex), |v, c| v.bg(c))
                .focus_visible(|s| {
                    s.outline(px(2.0))
                        .outline_offset(px(2.0))
                        .outline_color(move || theme().ring)
                })
                .child(when(on, || {
                    image(icons::CHECK)
                        .size(px(22.0))
                        .tint_color(move || theme().primary_foreground)
                }))
        }))
}
