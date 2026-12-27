//! Moving between screens. Every entry shows its key, so the keys are learnt by using it.

use super::commands::{Command, Group};
use crate::till::state::{role_name, till};
use crate::ui::{self, icons};
use nsh_base::{theme, title_bar};
use nsh_core::prelude::*;

pub fn sidebar() -> impl IntoElement {
    let store = till();
    view()
        .w(px(200.0))
        .flex_shrink(0.0)
        .bg(move || theme().card)
        .border_r_1()
        .border_color(move || theme().border)
        .child(
            title_bar().min_h(px(52.0)).items_center().child(
                ui::strong(move || store.workspace().business_name)
                    .number_of_lines(1)
                    .flex_1()
                    .px_4(),
            ),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .role(AccessibilityRole::Navigation)
                    .label(|| SharedString::from(t!("shell.go_to")))
                    .px_2()
                    .gap_4()
                    .children(Group::ALL.map(|group| {
                        view()
                            .gap(px(2.0))
                            .child(ui::caption(move || group.name()).px_2().pb_1())
                            .children(group.commands().iter().map(|c| entry(*c)))
                    })),
            ),
        )
        .child(
            view()
                .p_2()
                .gap(px(2.0))
                .border_t_1()
                .border_color(move || theme().border)
                .child(entry(Command::Settings))
                .child(who()),
        )
}

fn entry(command: Command) -> impl IntoElement {
    let store = till();
    when(
        move || command.offered(store),
        move || {
            let current = computed(move || command.current(store));
            nsh_base::button()
                .on_press(move || command.run(store))
                .accessibility_label(move || Some(SharedString::from(command.name())))
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .min_h(ui::control_height())
                .rounded(px(6.0))
                .style_when(current, |s| s.bg(move || theme().accent))
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(ui::icon(command.icon(), move || {
                    if current.get() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(
                    ui::body(move || command.name())
                        .text_sm()
                        .flex_1()
                        .number_of_lines(1)
                        .style_when(current, |s| s.font_weight(FontWeight::MEDIUM)),
                )
                .children(command.key().map(|k| ui::caption(key_label(k))))
        },
    )
}

/// Who is signed in, and the way out.
fn who() -> impl IntoElement {
    let store = till();
    ui::row()
        .pl_2()
        .gap_2()
        .child(
            view()
                .flex_1()
                .child(ui::strong(move || store.user_name()).number_of_lines(1))
                .child(ui::caption(move || role_name(store.role()))),
        )
        .child(ui::tool_button(
            icons::LOCK,
            || format!("{} · F12", t!("common.lock")),
            move || Command::Lock.run(store),
        ))
}

/// The phone's way around: what a cashier uses most, and the rest one press away.
pub fn tab_bar() -> impl IntoElement {
    let store = till();
    let more = signal(false);
    let first = [Command::Till, Command::Sales, Command::Stock];
    let tab = move |name: Box<dyn Fn() -> String>, src: ImageAsset, on: Memo<bool>, act: Box<dyn Fn()>| {
        let ink = move || {
            if on.get() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        };
        let name: std::rc::Rc<dyn Fn() -> String> = name.into();
        let spoken = name.clone();
        nsh_base::button()
            .on_press(act)
            .accessibility_label(move || Some(SharedString::from(spoken())))
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .min_h(px(52.0))
            .child(ui::icon(src, ink))
            .child(ui::body(move || name()).text_xs().text_color(ink))
    };
    view()
        .flex_row()
        .border_t_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .pb_safe_area_plus(px(0.0))
        .children(first.map(|c| {
            tab(
                Box::new(move || c.name()),
                c.icon(),
                computed(move || c.current(store)),
                Box::new(move || c.run(store)),
            )
        }))
        .child(tab(
            Box::new(|| t!("shell.more")),
            icons::ELLIPSIS,
            computed(move || !first.iter().any(|c| c.current(store))),
            Box::new(move || more.set(true)),
        ))
        .child(when(more, move || {
            ui::modal(
                || t!("shell.go_to"),
                ui::Width::Small,
                move || more.set(false),
                view().gap_1().children(
                    Command::ALL
                        .into_iter()
                        .filter(|c| !first.contains(c) && untracked(|| c.offered(store)))
                        .map(|c| {
                            ui::icon_button(
                                ui::Kind::Ghost,
                                c.icon(),
                                move || c.name(),
                                move || {
                                    more.set(false);
                                    c.run(store);
                                },
                            )
                            .justify_start()
                        }),
                ),
            )
        }))
}
