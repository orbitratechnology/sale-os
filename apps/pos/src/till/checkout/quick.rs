//! The items without a barcode that sell most, one press each. The grid stays open: a basket of
//! fruit is several presses.

use super::cart::{Cart, cart};
use crate::till::errors::describe;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::CategoryId;
use pos_runtime::api;
use pos_runtime::api::sale::{QuickProductDto, QuickSelectPageDto};
use pos_runtime::dto::{AddViaDto, CatalogHitDto};

const PAGE: u32 = 24;

pub fn quick() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    let category = signal(None::<CategoryId>);
    let at = signal(0_u32);
    let shown = signal(None::<QuickSelectPageDto>);
    let problem = signal(None::<String>);
    let added = signal(None::<String>);
    // A product with variants asks which one.
    let which = signal(None::<QuickProductDto>);
    let turn = stored(0_u32);
    effect(move || {
        let (category, offset) = (category.get(), at.get() * PAGE);
        let mine = turn.with(|t| {
            *t += 1;
            *t
        });
        spawn(async move {
            let found = store
                .ask(
                    move |s| async move { api::sale::catalog_quick_select(&s, category, offset, PAGE).await },
                )
                .await;
            if turn.with(|t| *t) != mine {
                return;
            }
            match found {
                Ok(page) => shown.set(Some(page)),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    });
    let add = move |hit: &CatalogHitDto| {
        let name = super::find::full_name(&hit.name, &hit.label);
        c.add(hit.variant_id, name.clone(), hit.unit, AddViaDto::QuickSelect);
        added.set(Some(t!("checkout.added_name", name = name)));
    };
    let pages = move || shown.with(|p| p.as_ref().map_or(1, |p| p.total.div_ceil(PAGE).max(1)));

    ui::modal(
        || t!("checkout.quick_items"),
        Width::Large,
        move || c.close(),
        view()
            .gap_4()
            .child(when(
                move || shown.with(|p| p.as_ref().is_some_and(|p| p.categories.len() > 1)),
                move || tabs(category, at, shown),
            ))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(
                view().min_h(px(280.0)).child(
                    when(
                        move || which.with(Option::is_some),
                        move || variants(c, which, add),
                    )
                    .otherwise(move || grid(c, shown, which, add)),
                ),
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
                    .child(when(
                        move || pages() > 1,
                        move || {
                            ui::row()
                                .gap_2()
                                .child(
                                    ui::tool_button(
                                        icons::CHEVRON_LEFT,
                                        || t!("checkout.previous"),
                                        move || at.update(|a| *a = a.saturating_sub(1)),
                                    )
                                    .disabled(move || at.get() == 0),
                                )
                                .child(ui::muted(move || {
                                    t!("checkout.page_n_of_of", n = at.get() + 1, of = pages())
                                }))
                                .child(
                                    ui::tool_button(
                                        icons::CHEVRON_RIGHT,
                                        || t!("common.next"),
                                        move || at.update(|a| *a += 1),
                                    )
                                    .disabled(move || at.get() + 1 >= pages()),
                                )
                        },
                    ))
                    .child(ui::button(
                        Kind::Primary,
                        || t!("checkout.done"),
                        move || c.close(),
                    )),
            ),
    )
}

fn tabs(
    category: Signal<Option<CategoryId>>,
    at: Signal<u32>,
    shown: Signal<Option<QuickSelectPageDto>>,
) -> impl IntoElement {
    let list = move || {
        let mut all = vec![(None, t!("common.all"))];
        shown.with(|p| {
            if let Some(p) = p {
                all.extend(p.categories.iter().map(|k| (Some(k.category_id), k.name.clone())));
            }
        });
        all
    };
    ui::row()
        .flex_wrap()
        .gap_2()
        .role(AccessibilityRole::Tablist)
        .child(each(
            list,
            |(id, _)| *id,
            move |tab, _| {
                let on = computed(move || tab.with(|(id, _)| *id == category.get()));
                ui::button(
                    Kind::Ghost,
                    move || tab.get().1,
                    move || {
                        batch(|| {
                            at.set(0);
                            category.set(tab.get_untracked().0);
                        });
                    },
                )
                .role(AccessibilityRole::Tab)
                .accessibility_state(move || AccessibilityState {
                    selected: on.get(),
                    ..AccessibilityState::default()
                })
                .style_when(on, |s| s.bg(ui::selected))
            },
        ))
}

/// As many tiles in a row as fit, all the same width.
fn tiles() -> View {
    view()
        .grid()
        .grid_template_columns("repeat(auto-fill, minmax(140px, 1fr))")
        .gap_2()
}

fn tile(name: impl Fn() -> String + 'static, under: impl Fn() -> String + 'static) -> ButtonTile {
    ButtonTile {
        name: Box::new(name),
        under: Box::new(under),
    }
}

struct ButtonTile {
    name: Box<dyn Fn() -> String>,
    under: Box<dyn Fn() -> String>,
}

impl ButtonTile {
    fn on_press(self, press: impl Fn() + 'static) -> impl IntoElement {
        let Self { name, under } = self;
        nsh_base::button()
            .on_press(press)
            .min_w(px(0.0))
            .min_h(px(72.0))
            .p_3()
            .items_start()
            .justify_between()
            .rounded(px(10.0))
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().card)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.opacity(0.7))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(ui::strong(name).number_of_lines(2))
            .child(
                ui::figure(under)
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
    }
}

fn grid(
    c: Cart,
    shown: Signal<Option<QuickSelectPageDto>>,
    which: Signal<Option<QuickProductDto>>,
    add: impl Fn(&CatalogHitDto) + Copy + 'static,
) -> impl IntoElement {
    when(
        move || shown.with(|p| p.as_ref().is_some_and(|p| p.products.is_empty())),
        || {
            ui::empty(
                icons::LAYOUT_GRID,
                || t!("checkout.quick_items"),
                || t!("checkout.no_quick_items_yet_in_products"),
            )
        },
    )
    .otherwise(move || {
        tiles().child(each(
            move || shown.with(|p| p.as_ref().map(|p| p.products.clone()).unwrap_or_default()),
            |p| p.product_id,
            move |p, _| {
                tile(
                    move || p.with(|p| p.name.clone()),
                    move || p.with(|p| price_range(c, &p.variants)),
                )
                .on_press(move || {
                    let product = p.get_untracked();
                    match product.variants.as_slice() {
                        [only] => add(only),
                        _ => which.set(Some(product)),
                    }
                })
            },
        ))
    })
}

/// "250.00", or "250.00 – 400.00" where sizes cost different amounts.
fn price_range(c: Cart, variants: &[CatalogHitDto]) -> String {
    let price = |v: &&CatalogHitDto| v.price_minor.parse::<i64>().unwrap_or_default();
    let (low, high) = (
        variants.iter().min_by_key(price),
        variants.iter().max_by_key(price),
    );
    match (low, high) {
        (Some(low), Some(high)) if low.price_minor != high.price_minor => format!(
            "{} – {}",
            c.till.money(&low.price_minor),
            c.till.money(&high.price_minor)
        ),
        (Some(only), _) => c.till.money(&only.price_minor),
        _ => String::new(),
    }
}

fn variants(
    c: Cart,
    which: Signal<Option<QuickProductDto>>,
    add: impl Fn(&CatalogHitDto) + Copy + 'static,
) -> impl IntoElement {
    view()
        .gap_3()
        .child(
            ui::row()
                .gap_2()
                .child(ui::tool_button(
                    icons::ARROW_LEFT,
                    || t!("common.back"),
                    move || which.set(None),
                ))
                .child(ui::heading(move || {
                    let name = which.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default());
                    t!("checkout.choose_a_name", name = name)
                })),
        )
        .child(tiles().child(each(
            move || which.with(|p| p.as_ref().map(|p| p.variants.clone()).unwrap_or_default()),
            |v| v.variant_id,
            move |v, _| {
                tile(
                    move || {
                        v.with(|v| {
                            if v.label.is_empty() {
                                v.name.clone()
                            } else {
                                v.label.clone()
                            }
                        })
                    },
                    move || v.with(|v| c.till.money(&v.price_minor)),
                )
                .on_press(move || {
                    add(&v.get_untracked());
                    which.set(None);
                })
            },
        )))
}
