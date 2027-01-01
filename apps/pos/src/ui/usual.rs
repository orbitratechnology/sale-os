//! What is usually written in a field, one press each: nobody types "Customer changed their mind"
//! with a queue waiting. The field takes anything else.

use super::Roam;
use super::tokens;
use nsh_base::theme;
use nsh_core::Checked;
use nsh_core::prelude::*;

/// `all` under a field that `value` is of. A press writes it, and on the same one takes it away.
pub fn usual(value: Signal<String>, all: impl IntoIterator<Item = String>) -> View {
    let roam = Roam::new();
    roam.area(view())
        .flex_row()
        .flex_wrap()
        .gap_2()
        .children(all.into_iter().map(|says| {
            let (held, next) = (says.clone(), says.clone());
            let on = computed(move || value.with(|v| v.trim() == held));
            let ink = move || {
                if on.get() {
                    tokens::selected_ink()
                } else {
                    theme().foreground
                }
            };
            let name = says.clone();
            roam.item(
                super::frameless(move || {
                    value.set(if untracked(|| on.get()) {
                        String::new()
                    } else {
                        next.clone()
                    });
                }),
                move || on.get(),
            )
            .role(AccessibilityRole::Checkbox)
            .accessibility_label(move || Some(SharedString::from(name.clone())))
            .accessibility_state(move || AccessibilityState {
                checked: Some(if on.get() { Checked::True } else { Checked::False }),
                ..AccessibilityState::default()
            })
            .justify_center()
            .px_3()
            .min_h(tokens::snug_height)
            .max_w(px(260.0))
            .rounded_full()
            .bg(move || {
                if on.get() {
                    tokens::selected()
                } else {
                    theme().muted
                }
            })
            .child(
                super::body(says)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .number_of_lines(1)
                    .text_color(ink),
            )
        }))
}
