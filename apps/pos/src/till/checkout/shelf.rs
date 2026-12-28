//! The items to pick by sight: quick items, all products, or one category. They stand beside the
//! bill where there is room, and in a dialog where there is not. They stay open: a basket of
//! fruit is several presses.

use super::cart::{Cart, cart};
use super::find::full_name;
use crate::till::errors::describe;
use crate::till::money;
use crate::ui::{self, Kind, Need, Rows, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_domain::{ProductId, Quantity};
use pos_runtime::api;
use pos_runtime::api::sale::{ShelfCategoryDto, ShelfDto, ShelfProductDto};
use pos_runtime::dto::{AddViaDto, CatalogHitDto};
use std::collections::HashMap;

const PAGE: u32 = 60;

/// What there is to choose from beside "All".
#[derive(Debug, Clone, PartialEq)]
struct Parts {
    quick: u32,
    categories: Vec<ShelfCategoryDto>,
}

/// The chips, and under them the tiles. `added` hears what went on the bill.
pub fn shelf(added: impl Fn(String) + Copy + 'static) -> View {
    let c = cart();
    let store = c.till;
    let on = signal(ShelfDto::Quick);
    let parts = signal(None::<Parts>);
    let rows = Rows::<ShelfProductDto>::new();
    let turn = stored(0_u32);
    let read = move |first: bool| {
        let shelf = on.get_untracked();
        let offset = if first {
            0
        } else {
            u32::try_from(untracked(|| rows.total()).unwrap_or(0)).unwrap_or(u32::MAX)
        };
        let mine = turn.with(|t| {
            *t += 1;
            *t
        });
        rows.asking();
        spawn(async move {
            let found = store
                .ask(move |s| async move { api::sale::catalog_shelf(&s, shelf, offset, PAGE).await })
                .await;
            if turn.with(|t| *t) != mine {
                return;
            }
            match found {
                // A shop that marked no quick items sees its products.
                Ok(page) if shelf == ShelfDto::Quick && page.quick == 0 && page.total == 0 => {
                    on.set(ShelfDto::All);
                }
                Ok(page) => batch(|| {
                    parts.set(Some(Parts {
                        quick: page.quick,
                        categories: page.categories,
                    }));
                    let more = page.total > offset.saturating_add(PAGE);
                    rows.page(first, page.products, more);
                }),
                Err(e) => rows.failed(describe(&e)),
            }
        });
    };
    rows.on_need(move |need| {
        if need == Need::More {
            read(false);
        }
    });
    // Another shelf, or a catalogue that someone may have changed.
    effect(move || {
        on.get();
        c.shelf_asked();
        untracked(|| read(true));
    });
    let counts = computed(move || counts(c));
    let add = move |hit: &CatalogHitDto| {
        let name = full_name(&hit.name, &hit.label);
        c.add(hit.variant_id, name.clone(), hit.unit, AddViaDto::QuickSelect);
        added(name);
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .gap_3()
        .child(chips(on, parts))
        .child(dynamic(move || {
            rows.problem().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .child(
            when(
                move || rows.total() == Some(0),
                || {
                    ui::empty(
                        icons::PACKAGE,
                        || t!("checkout.no_products_yet"),
                        || t!("checkout.no_products_yet_help"),
                    )
                },
            )
            .otherwise(move || {
                ui::tiles(
                    || t!("common.products"),
                    rows,
                    move |p: &ShelfProductDto| ui::Tile {
                        look: p.look,
                        name: p.name.clone(),
                        price: price_range(c, &p.variants),
                        count: counts.with(|n| n.get(&p.product_id).copied().map(money::quantity)),
                    },
                    move |p| match p.variants.as_slice() {
                        [only] => {
                            let only = only.clone();
                            ui::Press::Act(Box::new(move || add(&only)))
                        }
                        several => ui::Press::Choose(
                            several
                                .iter()
                                .cloned()
                                .map(|v| ui::Choice {
                                    name: if v.label.is_empty() {
                                        v.name.clone()
                                    } else {
                                        v.label.clone()
                                    },
                                    price: c.till.money(v.price),
                                    act: Box::new(move || add(&v)),
                                })
                                .collect(),
                        ),
                    },
                )
            }),
        )
}

/// How many of each product are on the bill, for the tiles.
fn counts(c: Cart) -> HashMap<ProductId, Quantity> {
    c.read(|v| {
        let mut all: HashMap<ProductId, Quantity> = HashMap::new();
        for l in &v.lines {
            let so_far = all.entry(l.product_id).or_default();
            *so_far = Quantity::from_milli(so_far.milli().saturating_add(l.quantity.milli()));
        }
        all
    })
    .unwrap_or_default()
}

fn chips(on: Signal<ShelfDto>, parts: Signal<Option<Parts>>) -> impl IntoElement {
    let is = move |what: ShelfDto| computed(move || on.get() == what);
    let categories =
        computed(move || parts.with(|p| p.as_ref().map(|p| p.categories.clone()).unwrap_or_default()));
    ui::scroller().flex_grow(0.0).max_h(px(136.0)).child(
        ui::row()
            .flex_wrap()
            .gap_2()
            .role(AccessibilityRole::Tablist)
            .label(|| SharedString::from(t!("checkout.which_items")))
            .child(when(
                move || parts.with(|p| p.as_ref().is_some_and(|p| p.quick > 0)),
                move || {
                    ui::chip(
                        icons::STAR,
                        Tint::Amber,
                        || t!("checkout.quick_items"),
                        is(ShelfDto::Quick),
                        move || on.set(ShelfDto::Quick),
                    )
                },
            ))
            .child(ui::chip(
                icons::LAYOUT_GRID,
                Tint::Slate,
                || t!("common.all"),
                is(ShelfDto::All),
                move || on.set(ShelfDto::All),
            ))
            .child(each(
                categories,
                // Another look makes another chip.
                |k| (k.category_id, k.look.icon, k.look.colour),
                move |k, _| {
                    let (id, look) = untracked(|| k.with(|k| (k.category_id, k.look)));
                    let what = ShelfDto::Category { category_id: id };
                    ui::chip(
                        ui::glyph(look.icon),
                        look.colour,
                        move || k.with(|k| k.name.clone()),
                        is(what),
                        move || on.set(what),
                    )
                },
            )),
    )
}

/// "250.00", or "250.00 – 400.00" where sizes cost different amounts.
fn price_range(c: Cart, variants: &[CatalogHitDto]) -> String {
    let (low, high) = (
        variants.iter().map(|v| v.price).min(),
        variants.iter().map(|v| v.price).max(),
    );
    match (low, high) {
        (Some(low), Some(high)) if low != high => {
            format!("{} – {}", c.till.money(low), c.till.money(high))
        }
        (Some(only), _) => c.till.money(only),
        _ => String::new(),
    }
}

/// The items over the till, where the window has no room for them beside the bill.
pub fn dialog() -> impl IntoElement {
    let c = cart();
    let added = signal(None::<String>);
    ui::modal(
        || t!("checkout.quick_items"),
        Width::Large,
        move || c.close(),
        view()
            .gap_4()
            .child(
                view()
                    // The dialog scrolls by its tiles, so they need a height of their own.
                    .h(move || (window().height - px(240.0)).max(px(280.0)).min(px(560.0)))
                    .child(shelf(move |name| {
                        added.set(Some(t!("checkout.added_name", name = name)));
                    })),
            )
            .child(
                ui::row()
                    .gap_2()
                    .min_h(ui::control_height())
                    .child(
                        ui::toned(Tone::Good, move || added.get().unwrap_or_default())
                            .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
                            .flex_1(),
                    )
                    .child(ui::button(
                        Kind::Primary,
                        || t!("checkout.done"),
                        move || c.close(),
                    )),
            ),
    )
}
