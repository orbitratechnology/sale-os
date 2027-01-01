//! One field that finds one thing the shop sells: by a scan, a code or a few letters of its name.

use super::state::Till;
use super::{camera, records, words};
use crate::ui::{self, Holds, Known, Slot, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::CatalogHitDto;

const MOST: u32 = 8;

/// Enter, or a scan, takes what has exactly this code; a name shows what it could be. `at_once`: it
/// has the keyboard as it appears.
pub fn finder(
    store: Till,
    name: impl Fn() -> String + Clone + 'static,
    field: ElementRef,
    at_once: bool,
    found: impl Fn(CatalogHitDto) + Copy + 'static,
) -> impl IntoElement {
    let typed = signal(String::new());
    let hits = signal(Vec::<CatalogHitDto>::new());
    // The text the hits answer, once it was asked.
    let answered = signal(String::new());
    let turn = stored(0_u32);
    let settled = records::settled(typed);
    effect(move || {
        let text = settled.get().trim().to_owned();
        let mine = turn.with(|t| {
            *t += 1;
            *t
        });
        if text.is_empty() {
            batch(|| {
                hits.set(Vec::new());
                answered.set(String::new());
            });
            return;
        }
        spawn(async move {
            let query = text.clone();
            let some = store
                .ask(move |s| async move { api::sale::catalog_search(&s, query, MOST).await })
                .await
                .unwrap_or_default();
            if turn.with(|t| *t) == mine {
                batch(|| {
                    hits.set(some);
                    answered.set(text);
                });
            }
        });
    });
    let take = move |hit: CatalogHitDto| {
        typed.set(String::new());
        hits.set(Vec::new());
        found(hit);
    };
    let owner = Owner::current();
    let submit = move |text: &str| {
        let code = text.trim().to_owned();
        if code.is_empty() {
            return;
        }
        owner.run(|| {
            spawn(async move {
                match store
                    .ask(move |s| async move { api::sale::catalog_lookup_code(&s, code).await })
                    .await
                {
                    Ok(Some(hit)) => take(hit),
                    // Its name was typed: what was found stands below.
                    Ok(None) => {}
                    Err(e) => store.report(&e),
                }
            });
        });
    };
    let label = name.clone();
    view()
        .gap_1()
        .child(camera::beside(
            ui::text_input(name, Holds::Search, typed)
                .placeholder(label)
                .auto_focus(at_once)
                .known_as(&field)
                .flex_1()
                .on_submit(submit),
        ))
        .child(each(
            move || hits.get(),
            |h| h.variant_id,
            move |hit, _| {
                nsh_base::button()
                    .on_press(move || take(untracked(|| hit.get())))
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .min_h(ui::row_height)
                    .rounded(px(12.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .focus_visible(|s| s.bg(move || theme().accent))
                    .child(ui::picture(move || hit.with(|h| h.look), Slot::Small))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                ui::body(move || hit.with(|h| words::item(&h.name, &h.label)))
                                    .number_of_lines(1),
                            )
                            .child(when(
                                move || hit.with(|h| h.sku.is_some()),
                                move || ui::caption(move || hit.with(|h| h.sku.clone().unwrap_or_default())),
                            )),
                    )
                    .child(ui::figure(move || hit.with(|h| store.money(h.price))))
            },
        ))
        .child(when(
            move || {
                hits.with(Vec::is_empty)
                    && answered.with(|a| !a.is_empty() && *a == typed.with(|t| t.trim().to_owned()))
            },
            || {
                ui::row()
                    .gap_2()
                    .px_2()
                    .min_h(ui::row_height)
                    .child(ui::quiet_icon(icons::PACKAGE_SEARCH))
                    .child(ui::muted(|| t!("catalog.no_products_match")))
            },
        ))
}
