//! Every product, found by name, SKU, barcode or a scan.

use super::{choices, look, many};
use crate::till::camera;
use crate::till::money;
use crate::till::records::{counted, settled};
use crate::till::shell::Command;
use crate::till::state::{Return, Screen, Till, till};
use crate::ui::{self, Brief, Kind, Mark, Tone, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::{CategoryDto, ProductFilterDto, ProductRowDto, ProductStatusDto};

/// What the list was asked, kept while a product is open.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    query: String,
    status: String,
    stock: String,
    category: String,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            query: String::new(),
            status: "active".into(),
            stock: "any".into(),
            category: String::new(),
        }
    }
}

pub fn products() -> impl IntoElement {
    let store = till();
    let asked: Asked = store.recall();
    let query = signal(asked.query);
    let status = signal(asked.status);
    let stock = signal(asked.stock);
    let category = signal(asked.category);
    let categories = signal(Vec::<CategoryDto>::new());
    let settled = settled(query);
    // The dialogs over the list, and how often one of them changed it.
    let adding = signal(false);
    let dressing = signal(None::<ProductRowDto>);
    let changes = signal(0_u32);
    effect(move || {
        store.remember(Asked {
            query: settled.get(),
            status: status.get(),
            stock: stock.get(),
            category: category.get(),
        });
    });
    spawn(async move {
        match store
            .ask(|s| async move { api::config::categories_list(&s).await })
            .await
        {
            Ok(all) => categories.set(all),
            Err(e) => store.report(&e),
        }
    });
    let list = counted(
        store,
        move || {
            changes.get();
            ProductFilterDto {
                query: settled.get().trim().to_owned(),
                status: status.with(|s| match s.as_str() {
                    "archived" => ProductStatusDto::Archived,
                    "all" => ProductStatusDto::All,
                    _ => ProductStatusDto::Active,
                }),
                track_stock: stock.with(|s| match s.as_str() {
                    "tracked" => Some(true),
                    "untracked" => Some(false),
                    _ => None,
                }),
                category_id: category.with(|c| c.parse().ok()),
                low_stock: stock.with(|s| s == "low"),
            }
        },
        |s, filter, from, count| async move {
            let page = api::sale::product_list(&s, filter, from, count).await?;
            Ok((page.rows, page.total))
        },
    );
    // A scan finds its product.
    store.take_scans(move |code| query.set(code));

    let filtered = move || {
        settled.with(|q| !q.trim().is_empty())
            || status.with(|s| s != "active")
            || stock.with(|s| s != "any")
            || category.with(|c| !c.is_empty())
    };
    ui::page(
        Command::Products.mark(),
        || t!("common.products"),
        actions(store, adding),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .px(ui::edge)
                    .py_3()
                    .child(camera::beside(ui::search(
                        || t!("catalog.filter_by_name_sku_or_barcode"),
                        query,
                    )))
                    .child(ui::filter(
                        || t!("common.status"),
                        || {
                            vec![
                                ("active".into(), t!("catalog.active")),
                                ("archived".into(), t!("catalog.archived")),
                                ("all".into(), t!("common.all")),
                            ]
                        },
                        move || status.get(),
                        move |v| status.set(v),
                    ))
                    .child(ui::filter(
                        || t!("common.stock"),
                        || {
                            vec![
                                ("any".into(), t!("common.all")),
                                ("low".into(), t!("catalog.low_stock")),
                                ("tracked".into(), t!("catalog.tracked")),
                                ("untracked".into(), t!("catalog.not_tracked")),
                            ]
                        },
                        move || stock.get(),
                        move |v| stock.set(v),
                    ))
                    .child(when(
                        move || categories.with(|c| c.iter().any(|c| !c.archived)),
                        move || {
                            ui::filter(
                                || t!("catalog.category"),
                                move || {
                                    let mut all = vec![(String::new(), t!("common.all"))];
                                    all.extend(categories.with(|c| choices(c)));
                                    all
                                },
                                move || category.get(),
                                move |v| category.set(v),
                            )
                        },
                    )),
            )
            .child(
                ui::table(
                    || t!("common.products"),
                    list,
                    vec![
                        ui::column(|| t!("common.name"), 220.0, |p: &ProductRowDto| p.name.clone())
                            .grow()
                            .leads()
                            .marked(|p| Mark::Product(p.look))
                            .on_mark(
                                move |p| {
                                    if untracked(|| store.manages()) {
                                        dressing.set(Some(p.clone()))
                                    }
                                },
                                |p| t!("catalog.change_the_picture_of_name", name = p.name.clone()),
                            ),
                        ui::column(
                            || "SKU".into(),
                            150.0,
                            |p: &ProductRowDto| p.sku.clone().unwrap_or_default(),
                        ),
                        ui::column(|| t!("common.price"), 150.0, move |p| price(store, p)).figures(),
                        ui::column(|| t!("common.on_hand"), 100.0, on_hand).figures(),
                        ui::column(
                            || t!("common.status"),
                            150.0,
                            |p| state(p).map(|s| s.1).unwrap_or_default(),
                        )
                        .state(|p| state(p).map(|s| s.0).unwrap_or_default()),
                        ui::column(
                            || t!("catalog.variants"),
                            90.0,
                            |p: &ProductRowDto| {
                                Some(p.variant_count)
                                    .filter(|n| *n > 1)
                                    .map(|n| n.to_string())
                                    .unwrap_or_default()
                            },
                        )
                        .figures()
                        .only_when(|| window().width.0 > 1100.0),
                        ui::column(
                            || t!("catalog.barcodes"),
                            90.0,
                            |p: &ProductRowDto| p.barcode_count.to_string(),
                        )
                        .figures()
                        .only_when(|| window().width.0 > 1100.0),
                    ],
                    move |p| Brief {
                        mark: Some(Mark::Product(p.look)),
                        title: p.name.clone(),
                        detail: [p.sku.clone().unwrap_or_default(), left(p)]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · "),
                        value: price(store, p),
                        state: state(p),
                    },
                )
                .empty(move || {
                    ui::empty(
                        icons::PACKAGE,
                        move || {
                            if filtered() {
                                t!("catalog.no_products_match")
                            } else {
                                t!("catalog.no_products_yet")
                            }
                        },
                        move || {
                            if filtered() {
                                t!("catalog.try_other_words_or_filters")
                            } else {
                                t!("catalog.add_one_or_bring_them_in")
                            }
                        },
                    )
                })
                .on_open(move |p| {
                    store.go(Screen::Editor {
                        product: Some(p.product_id),
                        barcode: None,
                        approval: None,
                        back: Return::Products,
                    });
                })
                .show(),
            )
            .child(footer(move || list.total()))
            .child(when(adding, move || {
                many::many(move || {
                    adding.set(false);
                    changes.update(|n| *n += 1);
                })
            }))
            .child(dynamic(move || {
                dressing.get().map(|p| {
                    untracked(|| {
                        look::quick(p, move || {
                            dressing.set(None);
                            changes.update(|n| *n += 1);
                        })
                    })
                    .into_element()
                })
            })),
    )
}

/// How many there are, under a list.
fn footer(total: impl Fn() -> Option<usize> + 'static) -> impl IntoElement {
    view()
        .px(ui::edge)
        .py_2()
        .child(ui::caption(move || match total() {
            None => String::new(),
            Some(1) => t!("catalog.n_product", n = 1),
            Some(n) => t!("catalog.n_products", n = n),
        }))
}

fn actions(store: Till, adding: Signal<bool>) -> impl IntoElement {
    when(
        move || store.manages(),
        move || {
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(ui::minor_button(
                    icons::FOLDER_TREE,
                    || t!("common.categories"),
                    move || store.go(Screen::Categories),
                ))
                .child(ui::minor_button(
                    icons::BADGE_PERCENT,
                    || t!("common.deals"),
                    move || store.go(Screen::Deals),
                ))
                .child(ui::minor_button(
                    icons::TAG,
                    || t!("labels.price_labels"),
                    move || {
                        store.go(Screen::Labels {
                            of: Vec::new(),
                            back: Return::Products,
                        });
                    },
                ))
                .child(ui::minor_button(
                    icons::IMAGES,
                    || t!("catalog.add_photos"),
                    move || adding.set(true),
                ))
                .child(ui::minor_button(
                    icons::FILE_SPREADSHEET,
                    || t!("catalog.import_csv"),
                    move || store.go(Screen::Import),
                ))
                .child(ui::icon_button(
                    Kind::Primary,
                    icons::PLUS,
                    || t!("catalog.new_product"),
                    move || {
                        store.go(Screen::Editor {
                            product: None,
                            barcode: None,
                            approval: None,
                            back: Return::Products,
                        });
                    },
                ))
        },
    )
}

/// One price, or from the lowest to the highest.
fn price(store: Till, p: &ProductRowDto) -> String {
    let low = store.money(p.price_min);
    if p.price_min == p.price_max {
        low
    } else {
        format!("{low} – {}", store.money(p.price_max))
    }
}

fn on_hand(p: &ProductRowDto) -> String {
    p.on_hand.map_or_else(|| "–".into(), money::quantity)
}

fn left(p: &ProductRowDto) -> String {
    p.on_hand.map_or_else(
        || t!("catalog.not_tracked"),
        |q| t!("catalog.n_on_hand", n = money::quantity(q)),
    )
}

/// The one thing about a product that needs attention first.
fn state(p: &ProductRowDto) -> Option<(Tone, String)> {
    if p.sync_conflict {
        Some((Tone::Warning, t!("catalog.sync_conflict")))
    } else if p.archived {
        Some((Tone::Neutral, t!("catalog.archived")))
    } else if p.negative_stock {
        Some((Tone::Danger, t!("catalog.negative_stock")))
    } else if p.low_stock {
        Some((Tone::Warning, t!("catalog.low_stock")))
    } else {
        None
    }
}
