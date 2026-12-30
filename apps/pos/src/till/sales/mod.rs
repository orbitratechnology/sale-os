//! Sales history (E12-T03): newest first, found by receipt, day, person or payment.

mod correct;
pub mod sale;
mod tax_invoice;

use super::record::{Record, Trail};
use super::records::{load, paged, settled};
use super::state::{Till, till};
use super::{marks, money, words};
use crate::till::camera;
use crate::till::shell::Command;
use crate::ui::{self, Brief, Period, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::settlement::TenderKind;
use pos_runtime::api;
use pos_runtime::dto::{SaleRowDto, SalesFilterDto};

/// What the list was asked, kept while another screen is open.
#[derive(Debug, Clone, PartialEq, Default)]
struct Asked {
    receipt: String,
    period: Period,
    cashier: String,
    tender: Option<TenderKind>,
}

pub fn sales() -> impl IntoElement {
    let store = till();
    let asked: Asked = store.recall();
    let receipt = signal(asked.receipt);
    let period = signal(asked.period);
    let cashier = signal(asked.cashier);
    let tender = signal(asked.tender);
    let settled = settled(receipt);
    let now = computed(move || Asked {
        receipt: settled.get(),
        period: period.get(),
        cashier: cashier.get(),
        tender: tender.get(),
    });
    effect(move || store.remember(now.get()));
    let trail = Trail::new();
    let list = paged(
        store,
        move || {
            let (from, to) = now.with(|a| a.period.texts());
            now.with(|a| SalesFilterDto {
                from,
                to,
                receipt: Some(a.receipt.trim().to_owned()).filter(|r| !r.is_empty()),
                cashier_user_id: a.cashier.parse().ok(),
                tender: a.tender,
            })
        },
        |s, filter, after| async move {
            let page = api::sale::sales_list(&s, filter, after, None).await?;
            Ok((page.rows, page.next))
        },
    );
    // A scanned receipt opens its sale.
    store.take_scans(move |code| {
        receipt.set(code.clone());
        open_scanned(store, trail, code);
    });
    let crowded = move || trail.any() && window().width.0 < 1500.0;
    let page = ui::page(
        Command::Sales.mark(),
        || t!("common.sales"),
        view(),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .px(ui::edge)
                    .py_3()
                    .role(AccessibilityRole::Search)
                    .label(|| SharedString::from(t!("sales.filter_sales")))
                    .child(camera::beside(ui::search(
                        || t!("common.receipt_number"),
                        receipt,
                    )))
                    .child(ui::period(
                        || t!("reports.dates"),
                        true,
                        move || period.get(),
                        move |p| period.set(p),
                    ))
                    .child(people(store, || t!("common.cashier"), cashier))
                    .child(ui::filter(
                        || t!("common.payment"),
                        || {
                            let mut all = vec![(String::new(), t!("common.any"))];
                            all.extend(
                                words::TENDERS
                                    .iter()
                                    .map(|k| (k.as_str().to_owned(), words::tender(*k))),
                            );
                            all
                        },
                        move || tender.get().map(|k| k.as_str().to_owned()).unwrap_or_default(),
                        move |v| tender.set(words::TENDERS.into_iter().find(|k| k.as_str() == v)),
                    )),
            )
            .child(
                ui::table(
                    || t!("sales.sales_list"),
                    list,
                    vec![
                        ui::column(|| t!("sales.time"), 150.0, |r: &SaleRowDto| r.local_time.clone()),
                        ui::column(|| t!("common.receipt"), 130.0, number).grow().leads(),
                        ui::column(
                            || t!("common.cashier"),
                            180.0,
                            |r: &SaleRowDto| r.cashier_name.clone(),
                        )
                        .person()
                        .only_when(move || !crowded()),
                        ui::column(
                            || t!("common.items"),
                            70.0,
                            |r: &SaleRowDto| money::quantity(r.item_count),
                        )
                        .figures()
                        .only_when(move || !crowded()),
                        ui::column(
                            || t!("common.payment"),
                            150.0,
                            |r: &SaleRowDto| words::tenders(&r.tenders),
                        )
                        .marked(|r| marks::tenders(&r.tenders)),
                        ui::column(
                            || t!("common.total"),
                            120.0,
                            |r: &SaleRowDto| money::amount(r.total, r.currency_exponent),
                        )
                        .figures()
                        .leads(),
                        ui::column(
                            || t!("common.refunded"),
                            110.0,
                            |r| refunded(r).unwrap_or_default(),
                        )
                        .figures()
                        .tone(|_| Tone::Danger),
                    ],
                    |r| Brief {
                        mark: Some(marks::tenders(&r.tenders)),
                        title: number(r),
                        detail: words::joined([
                            r.local_time.clone(),
                            r.cashier_name.clone(),
                            words::tenders(&r.tenders),
                        ]),
                        value: money::amount(r.total, r.currency_exponent),
                        state: refunded(r).map(|r| (Tone::Danger, r)),
                    },
                )
                .empty(move || {
                    ui::empty(
                        icons::RECEIPT,
                        || t!("sales.no_sales_match"),
                        move || {
                            if now.with(|a| *a == Asked::default()) {
                                t!("sales.sales_you_make_are_listed_here")
                            } else {
                                t!("catalog.try_other_words_or_filters")
                            }
                        },
                    )
                })
                .on_escape(move || store.back())
                .on_open(move |r| trail.show(Record::Sale(r.sale_id)))
                .show(),
            ),
    );
    trail.beside(store, page)
}

fn open_scanned(store: Till, trail: Trail, code: String) {
    spawn(async move {
        let filter = SalesFilterDto {
            from: None,
            to: None,
            receipt: Some(code.clone()),
            cashier_user_id: None,
            tender: None,
        };
        let found = store
            .ask(|s| async move { api::sale::sales_list(&s, filter, None, Some(2)).await })
            .await;
        if let Ok(page) = found
            && let Some(row) = page
                .rows
                .iter()
                .find(|r| r.receipt_number.eq_ignore_ascii_case(&code))
        {
            trail.show(Record::Sale(row.sale_id));
        }
    });
}

/// A filter by who did it.
pub fn people(
    store: Till,
    name: impl Fn() -> String + Clone + 'static,
    chosen: Signal<String>,
) -> impl IntoElement {
    let users = load(
        store,
        || (),
        |s, ()| async move {
            let users = api::app::auth_list_users(&s).await?;
            Ok(users
                .into_iter()
                .map(|u| (u.user_id.to_string(), u.display_name))
                .collect::<Vec<_>>())
        },
    );
    ui::filter(
        name,
        move || {
            let mut all = vec![(String::new(), t!("common.anyone"))];
            if let Some(users) = users.get() {
                all.extend(users.iter().cloned());
            }
            all
        },
        move || chosen.get(),
        move |v| chosen.set(v),
    )
}

fn number(r: &SaleRowDto) -> String {
    if r.mode == "sandbox" {
        format!("{} · {}", r.receipt_number, t!("common.sandbox_2"))
    } else {
        r.receipt_number.clone()
    }
}

fn refunded(r: &SaleRowDto) -> Option<String> {
    (!r.refunded.is_zero()).then(|| words::less(&money::amount(r.refunded, r.currency_exponent)))
}
