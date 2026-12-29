//! The products as the cloud has them. They are changed on the tills.

use super::shell::page;
use super::state::{Page, office};
use crate::money;
use crate::ui::{self, Brief, Need, Rows, Tone, icons};
use nsh_core::prelude::*;
use pos_cloud_client::{self as cloud, PAGE_SIZE, Product};
use pos_domain::Money;
use std::time::Duration;

/// Long enough that a word typed is one question.
const PAUSE: Duration = Duration::from_millis(250);

pub fn products() -> impl IntoElement {
    let office = office();
    let query = signal(String::new());
    let rows = Rows::<Product>::new();
    let total = signal(None::<u32>);
    // The next page to read. An answer to an older question is dropped with its number.
    let (next, turn) = (stored(1_u32), stored(0_u64));
    let read = move |first: bool, pause: Duration| {
        let Some(shop) = office.open() else { return };
        let q = query.get_untracked();
        let mine = turn.with(|t| {
            *t += 1;
            *t
        });
        let number = if first { 1 } else { next.with(|n| *n) };
        rows.asking();
        spawn(async move {
            if !pause.is_zero() {
                timer(pause).await;
                if turn.with(|t| *t) != mine {
                    return;
                }
            }
            let answer = office.ask(cloud::products(shop, &q, number)).await;
            if turn.with(|t| *t) != mine {
                return;
            }
            match answer {
                Ok(page) => {
                    let more = number.saturating_mul(PAGE_SIZE) < page.total;
                    next.with(|n| *n = number.saturating_add(1));
                    batch(|| {
                        total.set(Some(page.total));
                        rows.page(first, page.items, more);
                    });
                }
                Err(e) => rows.failed(e.says()),
            }
        });
    };
    let typed = stored(false);
    effect(move || {
        query.get();
        office.open();
        office.round();
        // What is there at first is asked for at once.
        let pause = if typed.with(|t| std::mem::replace(t, true)) {
            PAUSE
        } else {
            Duration::ZERO
        };
        untracked(|| {
            // Not inside the effect itself: it would write what it might read.
            spawn(async move { read(true, pause) });
        });
    });
    rows.on_need(move |need| {
        if need == Need::More {
            read(false, Duration::ZERO);
        }
    });
    page(
        Page::Products,
        view(),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::row()
                    .gap_4()
                    .px(ui::edge)
                    .py_3()
                    .child(ui::search(|| t!("shell.search_products"), query))
                    .child(ui::muted(move || {
                        total
                            .get()
                            .map(|n| t!("office.products_n", n = n))
                            .unwrap_or_default()
                    })),
            )
            .child(
                ui::table(
                    || t!("common.products"),
                    rows,
                    vec![
                        ui::column(|| t!("common.product"), 240.0, |p: &Product| p.name.clone())
                            .grow()
                            .leads()
                            .marked(|p| ui::Mark::Product(p.look())),
                        ui::column(|| "SKU".into(), 160.0, sku),
                        ui::column(
                            || t!("common.price"),
                            180.0,
                            move |p: &Product| price(p, exponent(office)),
                        )
                        .figures(),
                        ui::column(|| t!("common.status"), 120.0, state).tone(|_| Tone::Neutral),
                    ],
                    move |p| Brief {
                        mark: Some(ui::Mark::Product(p.look())),
                        title: p.name.clone(),
                        detail: sku(p),
                        value: price(p, exponent(office)),
                        state: p.archived.then(|| (Tone::Neutral, state(p))),
                    },
                )
                .empty(move || {
                    if untracked(|| query.with(|q| q.trim().is_empty())) {
                        ui::empty(
                            icons::PACKAGE,
                            || t!("office.no_products"),
                            || t!("office.no_products_help"),
                        )
                    } else {
                        ui::empty(
                            icons::PACKAGE_SEARCH,
                            || t!("office.no_product_matches"),
                            || t!("office.no_product_matches_help"),
                        )
                    }
                })
                .show(),
            ),
    )
}

fn exponent(office: super::state::Office) -> u8 {
    untracked(|| office.business()).map_or(2, |b| b.currency_exponent)
}

fn sku(p: &Product) -> String {
    match p.variants.as_slice() {
        [only] => only.sku.clone().unwrap_or_default(),
        many => t!("catalog.variants_n", n = many.len()),
    }
}

/// What it costs, or from the cheapest variant to the dearest.
fn price(p: &Product, exponent: u8) -> String {
    let on_sale = || {
        p.variants
            .iter()
            .filter(|v| !v.archived || p.archived)
            .map(|v| v.price)
    };
    let says = |minor: i64| money::amount(Money::from_minor(minor), exponent);
    match (on_sale().min(), on_sale().max()) {
        (Some(low), Some(high)) if low != high => format!("{} – {}", says(low), says(high)),
        (Some(low), _) => says(low),
        _ => String::new(),
    }
}

fn state(p: &Product) -> String {
    if p.archived {
        t!("catalog.archived")
    } else {
        String::new()
    }
}
