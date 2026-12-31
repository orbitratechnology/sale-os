//! The order of the quick items beside the bill, the same on every till of the shop. Hands learn
//! where a thing stands, so nothing moves unless a manager moves it here.

use super::cart::cart;
use crate::till::errors::describe;
use crate::ui::{self, Kind, Slot, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::api::sale::{ShelfDto, ShelfProductDto};

/// The runtime gives this many at once; nobody finds a thing among more.
const MOST: u32 = 200;

pub fn dialog() -> impl IntoElement {
    let c = cart();
    let items = signal(Vec::<ShelfProductDto>::new());
    let read = signal(false);
    let moved = signal(false);
    let busy = signal(false);
    let problem = signal(None::<String>);
    spawn(async move {
        let found = c
            .till
            .ask(|s| async move { api::sale::catalog_shelf(&s, ShelfDto::Quick, 0, MOST).await })
            .await;
        batch(|| {
            match found {
                Ok(page) => items.set(page.products),
                Err(e) => problem.set(Some(describe(&e))),
            }
            read.set(true);
        });
    });
    // From one place to another; the rest close up.
    let put = move |from: usize, to: usize| {
        items.update(|all| {
            if from < all.len() && to < all.len() && from != to {
                let item = all.remove(from);
                all.insert(to, item);
            }
        });
        moved.set(true);
    };
    let save = move || {
        if !untracked(|| moved.get()) {
            c.close();
            return;
        }
        busy.set(true);
        let order: Vec<_> = items.with_untracked(|all| all.iter().map(|p| p.product_id).collect());
        spawn(async move {
            let kept = c
                .till
                .ask(move |s| async move { api::sale::quick_items_arrange(&s, order).await })
                .await;
            busy.set(false);
            match kept {
                Ok(()) => {
                    c.shelf_changed();
                    c.close();
                }
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    ui::modal(
        || t!("checkout.arrange_quick_items"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::muted(|| t!("checkout.arrange_quick_items_help")))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(
                when(
                    move || read.get() && items.with(Vec::is_empty),
                    || {
                        ui::empty(
                            icons::STAR,
                            || t!("checkout.no_quick_items_yet"),
                            || t!("checkout.no_quick_items_yet_help"),
                        )
                    },
                )
                .otherwise(move || {
                    ui::scroller()
                        .h(move || (window().height - px(330.0)).max(px(220.0)).min(px(480.0)))
                        .child(
                            view()
                                .role(AccessibilityRole::List)
                                .label(|| SharedString::from(t!("checkout.quick_items")))
                                .child(each(
                                    move || items.get(),
                                    |p| p.product_id,
                                    move |item, at| line(item, at, move || items.with(Vec::len), put),
                                )),
                        )
                }),
            )
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(Kind::Primary, || t!("common.save"), save).disabled(move || busy.get()),
            )),
    )
}

fn line(
    item: ReadSignal<ShelfProductDto>,
    at: ReadSignal<usize>,
    many: impl Fn() -> usize + Copy + 'static,
    put: impl Fn(usize, usize) + Copy + 'static,
) -> impl IntoElement {
    let name = move || item.with(|p| p.name.clone());
    let here = move || untracked(|| at.get());
    ui::row()
        .gap_2()
        .min_h(px(56.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            ui::caption(move || (at.get() + 1).to_string())
                .w(px(26.0))
                .text_right(),
        )
        .child(ui::picture(move || item.with(|p| p.look), Slot::Small))
        .child(ui::strong(name).flex_1().min_w(px(0.0)).number_of_lines(1))
        .child(
            ui::tool_button(
                icons::ARROW_UP_FROM_LINE,
                move || t!("checkout.name_to_the_front", name = name()),
                move || put(here(), 0),
            )
            .disabled(move || at.get() == 0),
        )
        .child(
            ui::tool_button(
                icons::CHEVRON_UP,
                move || t!("checkout.name_one_earlier", name = name()),
                move || put(here(), here().saturating_sub(1)),
            )
            .disabled(move || at.get() == 0),
        )
        .child(
            ui::tool_button(
                icons::CHEVRON_DOWN,
                move || t!("checkout.name_one_later", name = name()),
                move || put(here(), here() + 1),
            )
            .disabled(move || at.get() + 1 >= many()),
        )
}
