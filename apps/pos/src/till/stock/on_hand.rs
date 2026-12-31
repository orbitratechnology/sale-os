//! What is on hand of every item whose stock is counted (E11-T05). The figures come from the
//! recorded movements, which the screen says plainly.

use crate::clock;
use crate::till::camera;
use crate::till::record::{Record, Trail};
use crate::till::records::{settled, whole};
use crate::till::shell::Command;
use crate::till::state::Till;
use crate::till::{money, words};
use crate::ui::{self, Brief, Tone, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::StockRowDto;

#[derive(Debug, Clone, PartialEq, Default)]
struct Asked {
    query: String,
    which: Which,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Which {
    #[default]
    All,
    /// Low or below zero.
    Low,
    /// Sold more than there was: somebody has to count.
    BelowZero,
}

impl Which {
    const EVERY: [Which; 3] = [Which::All, Which::Low, Which::BelowZero];

    fn id(self) -> &'static str {
        match self {
            Which::All => "",
            Which::Low => "low",
            Which::BelowZero => "below",
        }
    }

    fn name(self) -> String {
        match self {
            Which::All => t!("common.all"),
            Which::Low => t!("common.low_and_negative_only"),
            Which::BelowZero => t!("stock.below_zero"),
        }
    }
}

pub fn on_hand(store: Till, tabs: impl IntoElement) -> impl IntoElement {
    let asked: Asked = store.recall();
    let query = signal(asked.query);
    let which = signal(asked.which);
    let calm = settled(query);
    let now = computed(move || Asked {
        query: calm.get(),
        which: which.get(),
    });
    effect(move || store.remember(now.get()));
    let trail = Trail::new();
    let list = whole(
        store,
        move || {
            trail.changes();
            now.get()
        },
        |s, asked| async move {
            let report = api::sale::stock_overview(&s, asked.which != Which::All).await?;
            let wanted = asked.query.trim().to_lowercase();
            Ok(report
                .rows
                .into_iter()
                .filter(|r| {
                    let sku = r.sku.as_deref().unwrap_or_default().to_lowercase();
                    let shelf = r.shelf.as_deref().unwrap_or_default().to_lowercase();
                    (asked.which != Which::BelowZero || r.sellable.is_negative())
                        && (named(r).to_lowercase().contains(&wanted)
                            || sku.contains(&wanted)
                            || shelf.contains(&wanted))
                })
                .collect::<Vec<_>>())
        },
    );
    // A scan opens its item's history.
    store.take_scans(move |code| {
        spawn(async move {
            let found = store
                .ask(|s| async move { api::sale::catalog_lookup_code(&s, code).await })
                .await;
            match found {
                Ok(Some(hit)) => {
                    trail.show(Record::History(
                        hit.variant_id,
                        words::item(&hit.name, &hit.label),
                    ));
                }
                Ok(None) => store.notices.problem(t!("catalog.no_products_match")),
                Err(e) => store.report(&e),
            }
        });
    });
    let crowded = move || trail.any() && window().width.0 < 1500.0;
    let page = ui::page(
        Command::Stock.mark(),
        || t!("common.stock"),
        tabs,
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
                        || t!("stock.filter_by_name_or_sku"),
                        query,
                    )))
                    .child(ui::filter(
                        || t!("common.status"),
                        || {
                            Which::EVERY
                                .iter()
                                .map(|w| (w.id().to_owned(), w.name()))
                                .collect()
                        },
                        move || which.get().id().to_owned(),
                        move |v| {
                            if let Some(w) = Which::EVERY.into_iter().find(|w| w.id() == v) {
                                which.set(w);
                            }
                        },
                    )),
            )
            .child(
                ui::table(
                    || t!("common.stock_on_hand"),
                    list,
                    vec![
                        ui::column(|| t!("common.item"), 200.0, named)
                            .grow()
                            .leads()
                            .marked(|r| ui::Mark::Product(r.look)),
                        ui::column(
                            || "SKU".into(),
                            150.0,
                            |r: &StockRowDto| r.sku.clone().unwrap_or_default(),
                        )
                        .only_when(move || !crowded() && list.any(|r| r.sku.is_some())),
                        ui::column(
                            || t!("catalog.shelf"),
                            110.0,
                            |r: &StockRowDto| r.shelf.clone().unwrap_or_default(),
                        )
                        // A shop that names no shelves has no empty column for them.
                        .only_when(move || !crowded() && list.any(|r| r.shelf.is_some())),
                        ui::column(
                            || t!("common.on_hand"),
                            100.0,
                            |r: &StockRowDto| money::quantity(r.sellable),
                        )
                        .figures()
                        .tone(|r| {
                            if r.status == "negative" {
                                Tone::Danger
                            } else {
                                Tone::Neutral
                            }
                        }),
                        ui::column(
                            || t!("common.damaged"),
                            90.0,
                            |r: &StockRowDto| {
                                Some(r.damaged)
                                    .filter(|d| !d.is_zero())
                                    .map(money::quantity)
                                    .unwrap_or_default()
                            },
                        )
                        .figures(),
                        ui::column(
                            || t!("common.low_at"),
                            80.0,
                            |r: &StockRowDto| r.low_stock_threshold.map(money::quantity).unwrap_or_default(),
                        )
                        .figures()
                        .only_when(move || !crowded()),
                        ui::column(|| t!("common.status"), 110.0, |r| state(r).1).state(|r| state(r).0),
                        ui::column(
                            || t!("stock.last_movement"),
                            150.0,
                            |r: &StockRowDto| {
                                r.last_movement_at.map_or_else(|| t!("stock.never"), clock::when)
                            },
                        )
                        .only_when(move || !crowded()),
                    ],
                    |r| Brief {
                        mark: Some(ui::Mark::Product(r.look)),
                        title: named(r),
                        detail: words::joined([
                            r.sku.clone().unwrap_or_default(),
                            r.shelf.clone().unwrap_or_default(),
                        ]),
                        value: money::quantity(r.sellable),
                        state: (r.status != "ok").then(|| state(r)),
                    },
                )
                .empty(move || {
                    ui::empty(
                        icons::BOXES,
                        || t!("common.nothing_to_show"),
                        || t!("stock.items_whose_stock_is_counted"),
                    )
                })
                .on_escape(move || store.back())
                .on_open(move |r| trail.show(Record::History(r.variant_id, named(r))))
                .show(),
            )
            .child(
                view()
                    .px(ui::edge)
                    .py_2()
                    .child(ui::caption(|| t!("common.stock_on_hand_is_calculated_from"))),
            ),
    );
    trail.beside(store, page)
}

fn named(r: &StockRowDto) -> String {
    words::item(&r.name, &r.label)
}

fn state(r: &StockRowDto) -> (Tone, String) {
    match r.status.as_str() {
        "low" => (Tone::Warning, t!("common.low")),
        "negative" => (Tone::Danger, t!("common.negative")),
        _ if r.sellable.is_zero() => (Tone::Neutral, t!("common.ok")),
        _ => (Tone::Good, t!("common.ok")),
    }
}
