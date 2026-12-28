//! Everything the app can do, by typing part of its name.

use super::tokens::{self, Lift, Lifts};
use super::{icon, icons, surface::Overlays};
use nsh_base::{CommandEntry, CommandItem, command, dialog, theme};
use nsh_core::{ModalAnimation, prelude::*};
use std::{collections::HashMap, rc::Rc};

/// One thing to choose. `also`: other words that find it.
pub struct Action {
    pub group: String,
    pub name: String,
    pub also: String,
    pub icon: ImageAsset,
    pub key: Option<&'static str>,
    pub run: Rc<dyn Fn()>,
}

/// Over the screen, near its top, where the eyes are when a search opens. It closes before the
/// chosen action runs, which may open a dialog of its own.
pub fn palette(
    name: impl Fn() -> String + 'static,
    asks: impl Fn() -> String + 'static,
    nothing: impl Fn() -> String + 'static,
    actions: Vec<Action>,
    on_close: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    Overlays::hold();
    let items: Vec<CommandItem> = actions
        .iter()
        .enumerate()
        .map(|(id, a)| {
            let item = CommandItem::new(id.to_string(), a.name.clone())
                .group(a.group.clone())
                .keywords([a.also.clone(), a.group.clone()]);
            match a.key {
                Some(key) => item.shortcut(key),
                None => item,
            }
        })
        .collect();
    let marks: HashMap<SharedString, ImageAsset> = actions
        .iter()
        .enumerate()
        .map(|(id, a)| (SharedString::from(id.to_string()), a.icon))
        .collect();
    let runs: Vec<Rc<dyn Fn()>> = actions.into_iter().map(|a| a.run).collect();
    let (cancel, escape, outside, close) = (on_close.clone(), on_close.clone(), on_close.clone(), on_close);
    let name = Rc::new(name);
    let label = name.clone();
    let quiet = "text-xs text-muted-foreground";
    dialog()
        .label(move || SharedString::from(label()))
        .animation(ModalAnimation::Fade)
        .on_cancel(cancel)
        .flex_1()
        .items_center()
        .pt(relative(0.12))
        .px_4()
        .child(view().absolute().inset_0().bg(tokens::scrim).on_press(outside))
        .child(
            command()
                .items(items)
                .auto_focus(true)
                .placeholder(move || Some(SharedString::from(asks())))
                .accessibility_label(move || Some(SharedString::from(name())))
                .on_cancel(escape)
                .on_select(move |id: &SharedString| {
                    let run = id.parse::<usize>().ok().and_then(|at| runs.get(at).cloned());
                    close();
                    if let Some(run) = run {
                        run();
                    }
                })
                .search_prefix(icon(icons::SEARCH, move || theme().muted_foreground))
                .empty(super::muted(nothing).text_center().py_8())
                .search_bar_class("flex-row items-center gap-3 border-b border-border px-4")
                .search_class("h-12 flex-1 text-base text-foreground placeholder:text-muted-foreground")
                .list_class("max-h-96 p-2")
                .group_class(format!("px-2 pt-2 pb-1 {quiet}"))
                .separator(false)
                .item_class("group h-9 flex-row items-center rounded-md px-2 focus:bg-accent")
                .render_item(move |entry: &CommandEntry| {
                    super::row()
                        .flex_1()
                        .gap_3()
                        .children(
                            marks
                                .get(&entry.id)
                                .cloned()
                                .map(|m| icon(m, move || theme().muted_foreground)),
                        )
                        .child(
                            super::body(entry.label.clone())
                                .text_sm()
                                .number_of_lines(1)
                                .flex_1(),
                        )
                        .children(entry.shortcut_label.clone().map(super::caption))
                })
                .w(relative(1.0))
                .max_w(px(560.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .lift(Lift::Dialog)
                .overflow_hidden(),
        )
}
