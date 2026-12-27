//! Moving between screens. Every entry shows its key, so the keys are learnt by using it.

use super::commands::{Command, Group};
use crate::till::state::{role_name, till};
use crate::ui::{self, icons};
use nsh_base::{theme, title_bar};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;

/// Under this width the sidebar is its icons alone, whatever was chosen: the till needs the room.
const FOLDS_UNDER: f32 = 1000.0;
/// Where this device keeps that the sidebar was folded.
const FOLDED: &str = "sidebar-folded";

/// `finding`: opens the palette.
pub fn sidebar(finding: Signal<bool>) -> impl IntoElement {
    let chosen = signal(Storage::get_item(FOLDED).is_some());
    let narrow = computed(|| window().width.0 < FOLDS_UNDER);
    let folded = computed(move || narrow.get() || chosen.get());
    let fold = move || {
        let fold = !chosen.get_untracked();
        chosen.set(fold);
        if !fold {
            Storage::remove_item(FOLDED);
        } else if let Err(e) = Storage::set_item(FOLDED, "yes") {
            log::warn!("the sidebar's width was not kept: {e}");
        }
    };
    let find = move || {
        item(
            folded,
            icons::SEARCH,
            || t!("shell.commands"),
            computed(|| false),
            Some(super::find::KEY),
            move || finding.set(true),
        )
    };
    view()
        .w(move || if folded.get() { px(56.0) } else { px(200.0) })
        .flex_shrink(0.0)
        .bg(move || theme().card)
        .border_r_1()
        .border_color(move || theme().border)
        .child(top(folded, narrow, fold))
        .child(
            ui::scroller().flex_1().child(
                view()
                    .role(AccessibilityRole::Navigation)
                    .label(|| SharedString::from(t!("shell.go_to")))
                    .px_2()
                    .pb_2()
                    .gap_4()
                    .child(find())
                    .children(Group::ALL.map(|group| {
                        view()
                            .gap(px(2.0))
                            .child(
                                when(folded, || ui::rule().mb_2())
                                    .otherwise(move || ui::caption(move || group.name()).px_2().pb_1()),
                            )
                            .children(group.commands().iter().map(|c| entry(folded, *c)))
                    })),
            ),
        )
        .child(
            view()
                .p_2()
                .gap(px(2.0))
                .border_t_1()
                .border_color(move || theme().border)
                .child(entry(folded, Command::Settings))
                .child(when(folded, move || entry(folded, Command::Lock)).otherwise(who)),
        )
}

/// The shop's name and the fold. Folded, the fold stands under the system's window buttons,
/// which take the corner on macOS.
fn top(folded: Memo<bool>, narrow: Memo<bool>, fold: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store = till();
    let toggle = move || {
        ui::tool_button(
            icons::PANEL_LEFT,
            move || {
                if folded.get() {
                    t!("shell.show_the_names")
                } else {
                    t!("shell.show_only_icons")
                }
            },
            fold,
        )
    };
    when(folded, move || {
        view().child(title_bar()).child(
            view()
                .items_center()
                .py_2()
                .child(when(move || !narrow.get(), toggle)),
        )
    })
    .otherwise(move || {
        ui::bar(
            ui::row()
                .min_h(px(52.0))
                .pl_4()
                .pr_2()
                .gap_1()
                .child(
                    ui::strong(move || store.workspace().business_name)
                        .number_of_lines(1)
                        .flex_1(),
                )
                .child(toggle()),
        )
    })
}

/// One line of the sidebar, or its icon alone.
fn item(
    folded: Memo<bool>,
    src: ImageAsset,
    name: impl Fn() -> String + Copy + 'static,
    current: Memo<bool>,
    key: Option<&'static str>,
    act: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(folded, move || {
        view()
            .items_center()
            .child(ui::nav_icon(src, name, current, key, act))
    })
    .otherwise(move || ui::nav_item(src, name, current, key, act))
}

fn entry(folded: Memo<bool>, command: Command) -> impl IntoElement {
    let store = till();
    when(
        move || command.offered(store),
        move || {
            item(
                folded,
                command.icon(),
                move || command.name(),
                computed(move || command.current(store)),
                command.key(),
                move || command.run(store),
            )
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
