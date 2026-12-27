//! What is on hand of every item whose stock is counted (E11-T05). The figures come from the
//! recorded movements, which the screen says plainly.

use crate::clock;
use crate::till::camera;
use crate::till::record::{Record, Trail};
use crate::till::records::{settled, whole};
use crate::till::state::Till;
use crate::till::{money, words};
use crate::ui::{self, Brief, Tone, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::StockRowDto;

#[derive(Debug, Clone, PartialEq, Default)]
struct Asked {
    query: String,
    low: bool,
}

pub fn on_hand(store: Till, tabs: impl IntoElement) -> impl IntoElement {
    let asked: Asked = store.recall();
    let query = signal(asked.query);
    let low = signal(asked.low);
    let calm = settled(query);
    let now = computed(move || Asked {
        query: calm.get(),
        low: low.get(),
    });
    effect(move || store.remember(now.get()));
    let trail = Trail::new();
    let list = whole(
        store,
        move || now.get(),
        |s, asked| async move {
            let report = api::sale::stock_overview(&s, asked.low).await?;
            let wanted = asked.query.trim().to_lowercase();
            Ok(report
                .rows
                .into_iter()
                .filter(|r| {
                    let sku = r.sku.as_deref().unwrap_or_default().to_lowercase();
                    named(r).to_lowercase().contains(&wanted) || sku.contains(&wanted)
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
        || t!("common.stock"),
        tabs,
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .px_5()
                    .py_3()
                    .child(camera::beside(ui::search(
                        || t!("stock.filter_by_name_or_sku"),
                        query,
                    )))
                    .child(ui::filter(
                        || t!("common.status"),
                        || {
                            vec![
                                (String::new(), t!("common.all")),
                                ("low".into(), t!("common.low_and_negative_only")),
                            ]
                        },
                        move || if low.get() { "low".into() } else { String::new() },
                        move |v| low.set(!v.is_empty()),
                    )),
            )
            .child(
                ui::table(
                    || t!("common.stock_on_hand"),
                    list,
                    vec![
                        ui::column(|| t!("common.item"), 200.0, named).grow(),
                        ui::column(
                            || "SKU".into(),
                            110.0,
                            |r: &StockRowDto| r.sku.clone().unwrap_or_default(),
                        )
                        .only_when(move || !crowded()),
                        ui::column(
                            || t!("common.on_hand"),
                            100.0,
                            |r: &StockRowDto| money::quantity(&r.sellable_milli),
                        )
                        .figures(),
                        ui::column(
                            || t!("common.damaged"),
                            90.0,
                            |r: &StockRowDto| {
                                Some(&r.damaged_milli)
                                    .filter(|d| *d != "0")
                                    .map(|d| money::quantity(d))
                                    .unwrap_or_default()
                            },
                        )
                        .figures(),
                        ui::column(
                            || t!("common.low_at"),
                            80.0,
                            |r: &StockRowDto| {
                                r.low_stock_threshold_milli
                                    .as_deref()
                                    .map(money::quantity)
                                    .unwrap_or_default()
                            },
                        )
                        .figures()
                        .only_when(move || !crowded()),
                        ui::column(|| t!("common.status"), 110.0, |r| state(r).1).tone(|r| state(r).0),
                        ui::column(
                            || t!("stock.last_movement"),
                            150.0,
                            |r: &StockRowDto| {
                                r.last_movement_ms
                                    .as_deref()
                                    .map_or_else(|| t!("stock.never"), clock::when)
                            },
                        )
                        .only_when(move || !crowded()),
                    ],
                    |r| Brief {
                        title: named(r),
                        detail: r.sku.clone().unwrap_or_default(),
                        value: money::quantity(&r.sellable_milli),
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
                    .px_5()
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
        _ => (Tone::Neutral, t!("common.ok")),
    }
}
