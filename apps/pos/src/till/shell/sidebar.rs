//! Moving between screens: a rail at the window's side, each place an icon over its name, large
//! enough for a thumb. Its key is in the tip, so the keys can be learnt.

use super::commands::{Command, Group};
use crate::till::checkout::cart::{Ask, cart};
use crate::till::state::{role_name, till};
use crate::ui::{self, icons};
use nsh_base::{theme, title_bar};
use nsh_core::prelude::*;

/// `finding`: opens the palette.
pub fn sidebar(finding: Signal<bool>) -> impl IntoElement {
    let store = till();
    let roam = ui::Roam::new();
    roam.area(view())
        .w(px(92.0))
        .flex_shrink(0.0)
        .bg(move || theme().card)
        // The system's window buttons take the corner on macOS.
        .child(title_bar())
        .child(
            view().items_center().pt_3().pb_2().child(
                ui::shop_mark(
                    move || store.logo(),
                    move || store.workspace().business_name,
                    || 44.0,
                    false,
                )
                .tooltip(ui::tip(move || store.workspace().business_name)),
            ),
        )
        .child(
            ui::scroller().scrollbar(false).flex_1().child(
                view()
                    .role(AccessibilityRole::Navigation)
                    .label(|| SharedString::from(t!("shell.go_to")))
                    .px_2()
                    .py_1()
                    .gap_3()
                    .children(Group::ALL.map(|group| {
                        view()
                            .gap(px(2.0))
                            .children(group.commands().iter().map(|c| entry(*c, roam)))
                    })),
            ),
        )
        .child(
            view()
                .px_2()
                .pt_1()
                .pb_3()
                .gap(px(2.0))
                .child(roam.item(
                    ui::rail_item(
                        icons::SEARCH,
                        || t!("shell.commands"),
                        computed(|| false),
                        Some(super::find::KEY),
                        move || finding.set(true),
                    ),
                    || false,
                ))
                .child(entry(Command::Settings, roam))
                .child(who(roam)),
        )
}

fn entry(command: Command, roam: ui::Roam) -> impl IntoElement {
    let store = till();
    when(
        move || command.offered(store),
        move || {
            let on = computed(move || command.current(store));
            roam.item(
                ui::rail_item(
                    command.icon(),
                    move || command.name(),
                    on,
                    command.key(),
                    move || command.run(store),
                ),
                move || on.get(),
            )
        },
    )
}

/// Who is signed in. Pressing it locks the till.
fn who(roam: ui::Roam) -> impl IntoElement {
    let store = till();
    roam.item(ui::frameless(move || Command::Lock.run(store)), || false)
        .accessibility_label(|| Some(SharedString::from(t!("common.lock"))))
        .tooltip(ui::tip(move || {
            format!(
                "{} · {} · {} F12",
                store.user_name(),
                role_name(store.role()),
                t!("common.lock")
            )
        }))
        .items_center()
        .gap(px(3.0))
        .pt_2()
        .child(ui::initials(move || store.user_name(), ui::Slot::Small))
        .child(
            ui::row()
                .gap_1()
                .child(ui::quiet_icon(icons::LOCK).size(px(12.0)))
                .child(
                    // The one selling now, as a cashier takes over from another many times a day.
                    ui::caption(move || first_name(&store.user_name()))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .number_of_lines(1)
                        .max_w(px(66.0)),
                ),
        )
}

fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or_default().to_owned()
}

/// The phone's way around: what a cashier uses most, and the rest one press away.
pub fn tab_bar() -> impl IntoElement {
    let store = till();
    let sale = cart();
    let more = signal(false);
    let first = [Command::Till, Command::Sales, Command::Stock];
    ui::tab_row()
        .children(first.map(|c| {
            ui::tab_item(
                c.icon(),
                move || c.name(),
                computed(move || c.current(store)),
                move || c.run(store),
            )
        }))
        .child(ui::tab_item(
            icons::ELLIPSIS,
            || t!("shell.more"),
            computed(move || !first.iter().any(|c| c.current(store))),
            move || more.set(true),
        ))
        .child(when(more, move || {
            ui::modal(
                || t!("shell.go_to"),
                ui::Width::Small,
                move || more.set(false),
                view()
                    .gap_1()
                    .children(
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
                    )
                    .child(
                        ui::icon_button(
                            ui::Kind::Ghost,
                            icons::LIFE_BUOY,
                            || t!("trouble.something_does_not_work"),
                            move || {
                                more.set(false);
                                sale.ask(Ask::Trouble);
                            },
                        )
                        .justify_start(),
                    ),
            )
        }))
}
