//! The items to pick by sight: quick items, all products, or one category. They stand beside the
//! bill where there is room, and in a dialog where there is not. They stay open: a basket of
//! fruit is several presses.

use super::cart::{Ask, Cart, cart, steps};
use super::find::full_name;
use crate::till::errors::describe;
use crate::till::money;
use crate::ui::{self, Faces, Kind, Need, Rows, Shape, Size, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::catalog::{Tint, Unit};
use pos_domain::{ProductId, Quantity};
use pos_runtime::api;
use pos_runtime::api::sale::{ShelfCategoryDto, ShelfDto, ShelfProductDto};
use pos_runtime::dto::{AddViaDto, CatalogHitDto};
use std::collections::HashMap;
use std::rc::Rc;

const PAGE: u32 = 60;

/// What there is to choose from.
#[derive(Debug, Clone, PartialEq)]
struct Parts {
    quick: u32,
    all: u32,
    categories: Vec<ShelfCategoryDto>,
}

#[derive(Clone, Copy)]
struct Shelves {
    on: Signal<ShelfDto>,
    parts: Signal<Option<Parts>>,
}

/// The categories, and the products of the chosen one. `added` hears what went on the bill.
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
                        all: page.all,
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
    let shelves = Shelves { on, parts };
    let layout = computed(move || c.layout());
    let side = computed(move || layout.get().side && !ui::phone());
    let looks = computed(move || (layout.get().faces, layout.get().size));
    let products = move || {
        view()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(dynamic(move || {
                rows.problem()
                    .map(|p| ui::banner(Tone::Danger, p).mb_3().into_element())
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
                    dynamic(move || {
                        let looks = looks.get();
                        Some(untracked(|| products(c, rows, looks, added).into_element()))
                    })
                }),
            )
    };
    view().flex_1().min_h(px(0.0)).child(
        when(side, move || {
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_row()
                .gap_4()
                .child(column(shelves))
                .child(products())
        })
        .otherwise(move || {
            view()
                .flex_1()
                .min_h(px(0.0))
                .gap_3()
                .child(strip(shelves))
                .child(products())
        }),
    )
}

fn products(
    c: Cart,
    rows: Rows<ShelfProductDto>,
    looks: (Faces, Size),
    added: impl Fn(String) + Copy + 'static,
) -> impl IntoElement {
    let on_bill = computed(move || on_bill(c));
    let shop = untracked(|| c.till.shop());
    let add = move |hit: &CatalogHitDto| {
        let name = full_name(&hit.name, &hit.label);
        c.add(hit.variant_id, name.clone(), hit.unit, AddViaDto::QuickSelect);
        added(name);
    };
    ui::tiles(
        || t!("common.products"),
        rows,
        looks,
        move |p: &ShelfProductDto| ui::Tile {
            look: p.look,
            name: p.name.clone(),
            detail: match p.variants.as_slice() {
                [only] if shop.codes => only.sku.clone().unwrap_or_default(),
                [_] => String::new(),
                several => kinds(several),
            },
            // Sizes say more than a number that is of none of them.
            stock: match p.variants.as_slice() {
                [_] if shop.stock => stock(&p.variants),
                [_] => String::new(),
                several => kinds(several),
            },
            price: price_range(c, &p.variants),
            count: on_bill.with(|n| {
                n.get(&p.product_id).map(|(n, steps)| ui::Count {
                    says: money::quantity(*n),
                    steps: *steps,
                })
            }),
        },
        move |p| match p.variants.as_slice() {
            [only] => {
                let (only, product) = (only.clone(), p.product_id);
                ui::Press::Act {
                    more: Rc::new(move || add(&only)),
                    fewer: Rc::new(move || take_back(c, product)),
                }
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
                        detail: stock(std::slice::from_ref(&v)),
                        price: c.till.money(v.price),
                        act: Box::new(move || add(&v)),
                    })
                    .collect(),
            ),
        },
    )
}

/// How many of each product are on the bill, and whether one of them can be taken back.
fn on_bill(c: Cart) -> HashMap<ProductId, (Quantity, bool)> {
    c.read(|v| {
        let mut all: HashMap<ProductId, (Quantity, bool)> = HashMap::new();
        for l in &v.lines {
            let (so_far, can) = all.entry(l.product_id).or_insert((Quantity::ZERO, true));
            *so_far = Quantity::from_milli(so_far.milli().saturating_add(l.quantity.milli()));
            *can &= steps(l);
        }
        all
    })
    .unwrap_or_default()
}

/// One fewer of what came last; the last one goes off the bill.
fn take_back(c: Cart, product: ProductId) {
    let last = untracked(|| c.read(|v| v.lines.iter().rfind(|l| l.product_id == product).cloned()));
    if let Some(line) = last.flatten() {
        if line.quantity.milli() > 1000 {
            c.step(line.line_id, -1);
        } else {
            c.remove(line.line_id);
        }
    }
}

impl Shelves {
    fn is(self, what: ShelfDto) -> Memo<bool> {
        computed(move || self.on.get() == what)
    }

    /// Every shelf there is, each in `shape`.
    fn buttons(self, shape: Shape, roam: ui::Roam) -> [AnyElement; 3] {
        let Self { on, parts } = self;
        let stop = move |b: nsh_base::ButtonElement, on: Memo<bool>| roam.item(b, move || on.get());
        let categories =
            computed(move || parts.with(|p| p.as_ref().map(|p| p.categories.clone()).unwrap_or_default()));
        [
            when(
                move || parts.with(|p| p.as_ref().is_some_and(|p| p.quick > 0)),
                move || {
                    let now = self.is(ShelfDto::Quick);
                    stop(
                        ui::shelf_button(
                            shape,
                            ui::Mark::Icon(icons::STAR, Tint::Amber),
                            || t!("checkout.quick_items"),
                            move || parts.with(|p| p.as_ref().map(|p| p.quick)),
                            now,
                            move || on.set(ShelfDto::Quick),
                        ),
                        now,
                    )
                },
            )
            .into_element(),
            {
                let now = self.is(ShelfDto::All);
                stop(
                    ui::shelf_button(
                        shape,
                        ui::Mark::Icon(icons::LAYOUT_GRID, Tint::Blue),
                        || t!("common.all"),
                        move || parts.with(|p| p.as_ref().map(|p| p.all)),
                        now,
                        move || on.set(ShelfDto::All),
                    ),
                    now,
                )
                .into_element()
            },
            each(
                categories,
                // Another look makes another button.
                |k| (k.category_id, k.look.icon, k.look.colour),
                move |k, _| {
                    let (id, look) = untracked(|| k.with(|k| (k.category_id, k.look)));
                    let what = ShelfDto::Category { category_id: id };
                    let now = self.is(what);
                    stop(
                        ui::shelf_button(
                            shape,
                            ui::Mark::Product(look),
                            move || k.with(|k| k.name.clone()),
                            move || k.with(|k| Some(k.count)),
                            now,
                            move || on.set(what),
                        ),
                        now,
                    )
                },
            )
            .into_element(),
        ]
    }
}

/// Over the products: cards, or pills where the window is low.
fn strip(shelves: Shelves) -> impl IntoElement {
    let c = cart();
    let shape = computed(move || {
        if ui::phone() || window().height.0 < 740.0 || c.layout().size == Size::Small {
            Shape::Pill
        } else {
            Shape::Card
        }
    });
    dynamic(move || {
        let shape = shape.get();
        let roam = ui::Roam::new();
        Some(untracked(|| {
            scroll()
                .horizontal()
                .scrollbar(false)
                .flex_grow(0.0)
                .flex_shrink(0.0)
                // The outline of the one with the keyboard is not cut.
                .mx(px(-4.0))
                .child(
                    roam.area(view())
                        .flex_row()
                        .gap(px(10.0))
                        .p(px(4.0))
                        .role(AccessibilityRole::Tablist)
                        .label(|| SharedString::from(t!("checkout.which_items")))
                        .children(shelves.buttons(shape, roam)),
                )
                .into_element()
        }))
    })
}

/// Beside the products, under each other.
fn column(shelves: Shelves) -> impl IntoElement {
    let roam = ui::Roam::new();
    ui::scroller()
        .flex_grow(0.0)
        .flex_shrink(0.0)
        .w(px(188.0))
        // Its first shelf stands level with the first product.
        .mt(px(-4.0))
        .ml(px(-4.0))
        .child(
            roam.area(view())
                .gap(px(6.0))
                .p(px(4.0))
                .role(AccessibilityRole::Tablist)
                .label(|| SharedString::from(t!("checkout.which_items")))
                .children(shelves.buttons(Shape::Row, roam)),
        )
}

/// "S · M · L · XL" where that is short enough to read at a glance, else how many there are.
fn kinds(variants: &[CatalogHitDto]) -> String {
    let labels: Vec<&str> = variants.iter().map(|v| v.label.as_str()).collect();
    let length: usize = labels.iter().map(|l| l.chars().count()).sum();
    if length <= 14 && labels.iter().all(|l| !l.is_empty()) {
        labels.join(" · ")
    } else {
        t!("checkout.n_kinds", n = variants.len())
    }
}

/// "24 in stock", where one thing is counted.
fn stock(variants: &[CatalogHitDto]) -> String {
    let [only] = variants else {
        return String::new();
    };
    match only.on_hand {
        None => String::new(),
        Some(left) if money::none_left(left) => t!("checkout.none_in_stock"),
        Some(left) => t!("checkout.qty_in_stock", qty = money::quantity(left)),
    }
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
        (Some(only), _) => {
            let unit = variants.first().map_or(Unit::Ea, |v| v.unit);
            c.till.price_of(only, unit)
        }
        _ => String::new(),
    }
}

/// The quick items over the bill, where everything else is scanned: bananas and bread have no barcode.
/// Nothing in a shop that marked none.
pub fn strip_of_quick_items(c: Cart) -> impl IntoElement {
    let items = signal(Vec::<ShelfProductDto>::new());
    effect(move || {
        c.shelf_asked();
        spawn(async move {
            let page = c
                .till
                .ask(|s| async move { api::sale::catalog_shelf(&s, ShelfDto::Quick, 0, 20).await })
                .await;
            if let Ok(page) = page {
                items.try_set(page.products);
            }
        });
    });
    when(
        move || !items.with(Vec::is_empty),
        move || {
            let roam = ui::Roam::new();
            scroll()
                .horizontal()
                .scrollbar(false)
                .flex_grow(0.0)
                .flex_shrink(0.0)
                .child(
                    roam.area(view())
                        .flex_row()
                        .gap_2()
                        .px_4()
                        .pt(px(4.0))
                        .pb_3()
                        .role(AccessibilityRole::Toolbar)
                        .label(|| SharedString::from(t!("checkout.quick_items")))
                        .child(each(
                            items,
                            |p| (p.product_id, p.look.icon, p.look.colour),
                            move |p, _| {
                                let p = untracked(|| p.get());
                                let name = p.name.clone();
                                let press = move || match p.variants.as_slice() {
                                    [only] => c.add(
                                        only.variant_id,
                                        full_name(&only.name, &only.label),
                                        only.unit,
                                        AddViaDto::QuickSelect,
                                    ),
                                    // Which of them is asked where they all stand.
                                    _ => c.ask(Ask::Quick),
                                };
                                roam.item(
                                    ui::shelf_button(
                                        Shape::Pill,
                                        ui::Mark::Product(p.look),
                                        move || name.clone(),
                                        || None,
                                        computed(|| false),
                                        press,
                                    ),
                                    || false,
                                )
                            },
                        )),
                )
        },
    )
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
                    .h(move || (window().height - px(240.0)).max(px(280.0)).min(px(620.0)))
                    .p_3()
                    .mx(px(-8.0))
                    .rounded(px(18.0))
                    .bg(ui::page_colour)
                    .child(shelf(move |name| {
                        added.set(Some(t!("checkout.added_name", name = name)));
                    })),
            )
            .child(
                ui::row()
                    .gap_2()
                    .min_h(ui::control_height)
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
