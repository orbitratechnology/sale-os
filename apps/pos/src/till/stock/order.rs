//! What to order (INV-012): what sells, how long it lasts and how many to buy, worked out from the
//! recorded movements. The list goes on paper or in a file; Sale OS orders nothing by itself.

use crate::till::receipts::{failure, save_file};
use crate::till::record::{Record, Trail};
use crate::till::records::whole_with;
use crate::till::shell::Command;
use crate::till::state::Till;
use crate::till::{errors::describe, money, words};
use crate::ui::{self, Brief, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_runtime::api::device::PrintedDto;
use pos_runtime::api::report::{self, ListFileDto, OrderForDto};
use pos_runtime::dto::ToOrderRowDto;

/// The weeks people look back, and order for.
const BACK: [u32; 4] = [2, 4, 8, 12];
const COVER: [u32; 4] = [1, 2, 4, 8];

#[derive(Debug, Clone, PartialEq)]
struct Asked(OrderForDto);

impl Default for Asked {
    fn default() -> Self {
        Self(OrderForDto {
            look_back_weeks: 4,
            cover_weeks: 2,
            supplier: None,
        })
    }
}

/// What holds for the whole list.
#[derive(Debug, Clone, PartialEq)]
struct Whole {
    suppliers: Vec<String>,
    cost: Option<Money>,
}

pub fn order(store: Till, tabs: impl IntoElement) -> impl IntoElement {
    let asked = signal(store.recall::<Asked>());
    effect(move || store.remember(asked.get()));
    let trail = Trail::new();
    let (list, about) = whole_with(
        store,
        move || {
            trail.changes();
            asked.get().0
        },
        |s, what| async move {
            let list = report::reports_to_order(&s, what).await?;
            let whole = Whole {
                suppliers: list.suppliers,
                cost: list.cost,
            };
            Ok((list.rows, whole))
        },
    );
    let weeks = |n: u32| {
        if n == 1 {
            t!("stock.1_week")
        } else {
            t!("stock.n_weeks", n = n)
        }
    };
    let choice = move |name: fn() -> String,
                       all: [u32; 4],
                       now: fn(&OrderForDto) -> u32,
                       set: fn(&mut OrderForDto, u32)| {
        ui::filter(
            name,
            move || all.iter().map(|n| (n.to_string(), weeks(*n))).collect(),
            move || asked.with(|a| now(&a.0)).to_string(),
            move |v| {
                if let Ok(n) = v.parse() {
                    asked.update(|a| set(&mut a.0, n));
                }
            },
        )
    };
    let suppliers =
        computed(move || about.with(|a| a.as_ref().map(|a| a.suppliers.clone()).unwrap_or_default()));
    let crowded = move || trail.any() && window().width.0 < 1500.0;
    let filters = ui::row()
        .flex_wrap()
        .gap_2()
        .px(ui::edge)
        .py_3()
        .child(choice(
            || t!("stock.enough_for"),
            COVER,
            |a| a.cover_weeks,
            |a, n| a.cover_weeks = n,
        ))
        .child(choice(
            || t!("stock.from_what_sold_in"),
            BACK,
            |a| a.look_back_weeks,
            |a, n| a.look_back_weeks = n,
        ))
        .child(when(
            move || !suppliers.with(Vec::is_empty) || asked.with(|a| a.0.supplier.is_some()),
            move || {
                ui::filter(
                    || t!("stock.supplier"),
                    move || {
                        std::iter::once((String::new(), t!("common.all")))
                            .chain(suppliers.get().into_iter().map(|s| (s.clone(), s)))
                            .collect()
                    },
                    move || asked.with(|a| a.0.supplier.clone().unwrap_or_default()),
                    move |v| asked.update(|a| a.0.supplier = Some(v).filter(|v| !v.is_empty())),
                )
            },
        ))
        .child(ui::spacer())
        .child(when(
            move || list.total().is_some_and(|n| n > 0),
            move || take_along(store, asked),
        ));
    let page = ui::page(
        Command::Stock.mark(),
        || t!("common.stock"),
        tabs,
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(filters)
            .child(
                ui::table(
                    || t!("stock.what_to_order"),
                    list,
                    vec![
                        ui::column(|| t!("common.item"), 200.0, named)
                            .grow()
                            .leads()
                            .marked(|r| ui::Mark::Product(r.look)),
                        ui::column(
                            || t!("stock.supplier"),
                            190.0,
                            |r: &ToOrderRowDto| r.supplier.clone().unwrap_or_default(),
                        )
                        .only_when(move || !crowded() && list.any(|r| r.supplier.is_some())),
                        ui::column(
                            || t!("catalog.shelf"),
                            90.0,
                            |r: &ToOrderRowDto| r.shelf.clone().unwrap_or_default(),
                        )
                        .only_when(move || !crowded() && list.any(|r| r.shelf.is_some())),
                        ui::column(
                            || t!("stock.sold_a_week"),
                            110.0,
                            |r: &ToOrderRowDto| r.a_week.clone(),
                        )
                        .figures(),
                        ui::column(
                            || t!("common.on_hand"),
                            115.0,
                            |r: &ToOrderRowDto| money::quantity(r.on_hand),
                        )
                        .figures(),
                        ui::column(|| t!("stock.lasts"), 130.0, lasts).state(urgency),
                        ui::column(|| t!("stock.order"), 100.0, many).figures().leads(),
                        ui::column(
                            || t!("stock.costs_about"),
                            135.0,
                            move |r: &ToOrderRowDto| r.cost.map(|c| store.money(c)).unwrap_or_default(),
                        )
                        .figures()
                        .only_when(move || !crowded() && list.any(|r| r.cost.is_some())),
                    ],
                    |r| Brief {
                        mark: Some(ui::Mark::Product(r.look)),
                        title: named(r),
                        detail: words::joined([
                            t!("reports.n_left", n = money::quantity(r.on_hand)),
                            t!("stock.n_a_week", n = r.a_week),
                            r.supplier.clone().unwrap_or_default(),
                        ]),
                        value: t!("stock.order_n", n = many(r)),
                        state: Some((urgency(r), lasts(r))),
                    },
                )
                .empty(|| {
                    ui::empty(
                        icons::TRUCK,
                        || t!("stock.nothing_to_order"),
                        || t!("stock.nothing_to_order_help"),
                    )
                })
                .on_escape(move || store.back())
                .on_open(move |r| trail.show(Record::History(r.variant_id, named(r))))
                .show(),
            )
            .child(view().px(ui::edge).py_2().child(ui::caption(move || {
                let cost = about.with(|a| a.as_ref().and_then(|a| a.cost));
                let suggests = t!("stock.a_suggestion_from_what_sold");
                match cost {
                    Some(c) => {
                        let costs = t!("stock.all_of_it_costs_about", amount = store.money(c));
                        format!("{costs} {suggests}")
                    }
                    None => suggests,
                }
            }))),
    );
    trail.beside(store, page)
}

/// The list on paper or as a file.
fn take_along(store: Till, asked: Signal<Asked>) -> impl IntoElement {
    let save = move |file: ListFileDto| {
        let what = asked.get_untracked().0;
        save_file(store, move |s| async move {
            report::to_order_save(&s, what, file).await
        });
    };
    let print = move || {
        let what = asked.get_untracked().0;
        store.start(async move {
            match store
                .ask(move |s| async move { report::to_order_print(&s, what).await })
                .await
            {
                Ok(PrintedDto::Printed) => store.notices.done(t!("stock.the_list_was_printed")),
                Ok(PrintedDto::Failed { why }) => store.notices.problem(failure(Some(&why))),
                Ok(PrintedDto::Uncertain) => store.notices.problem(t!("stock.the_printer_did_not_say")),
                Err(e) => store.notices.problem(describe(&e)),
            }
        });
    };
    ui::named_menu(icons::CLIPBOARD_LIST, || t!("stock.take_the_list_along"))
        .child(ui::menu_action(
            icons::PRINTER,
            || t!("stock.on_the_receipt_printer"),
            || false,
            print,
        ))
        .child(ui::menu_action(
            icons::FILE_DOWN,
            || t!("stock.save_as_pdf"),
            || false,
            move || save(ListFileDto::Pdf),
        ))
        .child(ui::menu_action(
            icons::FILE_SPREADSHEET,
            || t!("stock.save_as_csv"),
            || false,
            move || save(ListFileDto::Csv),
        ))
}

fn named(r: &ToOrderRowDto) -> String {
    words::item(&r.name, &r.label)
}

fn many(r: &ToOrderRowDto) -> String {
    money::quantity(r.order)
}

/// How long there is some left.
fn lasts(r: &ToOrderRowDto) -> String {
    match r.days_left {
        None => t!("common.low"),
        Some(0) => t!("stock.all_gone"),
        Some(1) => t!("stock.1_day"),
        Some(n) => t!("stock.n_days", n = n),
    }
}

fn urgency(r: &ToOrderRowDto) -> Tone {
    match r.days_left {
        Some(0) => Tone::Danger,
        Some(1..=7) => Tone::Warning,
        _ => Tone::Neutral,
    }
}
