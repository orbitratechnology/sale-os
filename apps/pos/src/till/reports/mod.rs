//! Reports (E14-T03). Every figure comes from the runtime and is defined in
//! `docs/reporting-definitions.md`. A report says where its numbers come from: this register
//! only, or every register from the cloud (E14-T05) and how complete those are. Stock has its
//! own screen; here it is one of the exports.

mod cloud;
mod overview;
mod vat;

use super::errors::describe;
use super::native::native;
use super::records::{Loaded, load};
use super::state::{Till, till};
use super::{marks, money, words};
use crate::clock;
use crate::till::shell::Command;
use crate::ui::{self, Brief, Kind, Period, icons};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::catalog::Tint;
use pos_domain::sale::SaleCharges;
use pos_runtime::api;
use pos_runtime::dto::{
    DateRangeDto, DayFiguresDto, ExportDatasetDto, ReportScopeDto, SalesFiguresDto, SalesSummaryDto,
    TenderMixDto, TenderMixRowDto, TopByDto, TopProductDto, TopProductsDto,
};
use std::rc::Rc;

/// How many products the top list names.
const TOP: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Report {
    #[default]
    Overview,
    Sales,
    Payments,
    Top,
    Vat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    report: Report,
    period: Period,
    everywhere: bool,
}

type Named<T> = (T, Box<dyn Fn() -> String>);

pub fn reports() -> impl IntoElement {
    screen(false)
}

/// The same in a window of its own.
pub fn apart() -> impl IntoElement {
    screen(true)
}

fn screen(apart: bool) -> impl IntoElement {
    let store = till();
    let before: Option<Asked> = store.recall();
    let before = before.unwrap_or(Asked {
        report: Report::Overview,
        period: Period::today(),
        everywhere: false,
    });
    let report = signal(before.report);
    let period = signal(before.period);
    let everywhere = signal(before.everywhere);
    effect(move || {
        store.remember(Some(Asked {
            report: report.get(),
            period: period.get(),
            everywhere: everywhere.get(),
        }));
    });
    let linked = load(
        store,
        || (),
        |s, ()| async move {
            let now = api::sync::sync_status(&s).await?;
            Ok(now.cloud_configured && now.link_state == "linked")
        },
    );
    let linked = computed(move || linked.get().is_some_and(|l| *l));
    let cloud = computed(move || linked.get() && everywhere.get());
    let days = Rc::new(move || {
        ui::period(
            || t!("reports.dates"),
            false,
            move || period.get(),
            move |p: Period| {
                // A report is always of some days.
                if !p.is_any() {
                    period.set(p);
                }
            },
        )
    });
    ui::page(
        Command::Reports.mark(),
        || t!("common.reports"),
        ui::row()
            .gap_2()
            .child(when(
                move || linked.get(),
                move || {
                    let parts: Vec<Named<bool>> = vec![
                        (false, Box::new(|| t!("reports.this_register"))),
                        (true, Box::new(|| t!("reports.all_registers_cloud"))),
                    ];
                    ui::segmented(move || everywhere.get(), parts, move |e| everywhere.set(e))
                },
            ))
            .child(when(move || !cloud.get(), move || exports(store, report, period)))
            .child(when(
                move || !apart && os().is_desktop(),
                || {
                    ui::icon_button(
                        Kind::Ghost,
                        icons::EXTERNAL_LINK,
                        || t!("reports.open_in_a_window"),
                        || native().show_reports(),
                    )
                },
            )),
        view().flex_1().min_h(px(0.0)).child(dynamic(move || {
            let cloud = cloud.get();
            let days = days.clone();
            Some(untracked(|| {
                if cloud {
                    cloud::everywhere(store, period, days()).into_element()
                } else {
                    here(store, report, period, days()).into_element()
                }
            }))
        })),
    )
}

/// What the runtime is asked for. A period picked by its first day alone is that day.
fn range(p: Period) -> DateRangeDto {
    let (from, to) = p.texts();
    let from = from.unwrap_or_default();
    DateRangeDto {
        to: to.unwrap_or_else(|| from.clone()),
        from,
    }
}

/// The page under the filters.
fn body(filters: impl IntoElement, content: impl IntoElement) -> impl IntoElement {
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(view().px(ui::edge).py_3().child(filters))
        .child(
            ui::scroller()
                .flex_1()
                .child(view().px(ui::edge).pb_5().gap_5().child(content)),
        )
}

fn here(
    store: Till,
    report: Signal<Report>,
    period: Signal<Period>,
    days: impl IntoElement,
) -> impl IntoElement {
    let by = signal(TopByDto::Value);
    let parts: Vec<Named<Report>> = vec![
        (Report::Overview, Box::new(|| t!("reports.overview"))),
        (Report::Sales, Box::new(|| t!("reports.daily_sales"))),
        (Report::Payments, Box::new(|| t!("reports.payments"))),
        (Report::Top, Box::new(|| t!("reports.top_products"))),
        (Report::Vat, Box::new(|| "VAT".into())),
    ];
    let filters = ui::row()
        .flex_wrap()
        .gap_2()
        .child(
            // A phone is not wide enough for all of them.
            scroll()
                .horizontal()
                .scrollbar(false)
                .flex_grow(0.0)
                .flex_shrink(1.0)
                .max_w(relative(1.0))
                .child(ui::segmented(move || report.get(), parts, move |r| report.set(r))),
        )
        .child(days)
        .child(when(
            move || report.get() == Report::Top,
            move || {
                ui::filter(
                    || t!("reports.rank_by"),
                    || {
                        vec![
                            ("value".into(), t!("reports.value")),
                            ("quantity".into(), t!("common.quantity")),
                        ]
                    },
                    move || {
                        if by.get() == TopByDto::Value {
                            "value".into()
                        } else {
                            "quantity".into()
                        }
                    },
                    move |v| {
                        by.set(if v == "value" {
                            TopByDto::Value
                        } else {
                            TopByDto::Quantity
                        });
                    },
                )
            },
        ));
    body(
        filters,
        dynamic(move || {
            let which = report.get();
            Some(untracked(|| match which {
                Report::Overview => overview::overview(store, period),
                Report::Sales => daily(load(
                    store,
                    move || range(period.get()),
                    |s, r| async move { api::report::reports_sales_summary(&s, r).await },
                )),
                Report::Payments => payments(
                    store,
                    load(
                        store,
                        move || range(period.get()),
                        |s, r| async move { api::report::reports_tender_mix(&s, r).await },
                    ),
                ),
                Report::Vat => vat::vat(load(
                    store,
                    move || range(period.get()),
                    |s, r| async move { api::report::reports_vat(&s, r).await },
                )),
                Report::Top => top(
                    store,
                    load(
                        store,
                        move || (range(period.get()), by.get()),
                        |s, (r, by)| async move { api::report::reports_top_products(&s, r, by, TOP).await },
                    ),
                ),
            }))
        }),
    )
}

/// Whose figures these are, and of when.
fn scope(s: &ReportScopeDto) -> impl IntoElement {
    let time = clock::when(s.as_of);
    let time = time.rsplit(' ').next().unwrap_or_default().to_owned();
    ui::caption(if s.scope == "device" {
        t!("reports.this_device_only_as_of_time", time = time)
    } else {
        t!("reports.scope_as_of_time", scope = s.scope, time = time)
    })
}

/// A figure people look for first.
/// Taken off, unless it is nothing.
fn off(taken: Money, exponent: u8) -> String {
    let amount = money::amount(taken, exponent);
    if taken.is_zero() {
        amount
    } else {
        words::less(&amount)
    }
}

fn nothing(what: String) -> View {
    ui::empty(
        icons::CHART_COLUMN,
        move || what.clone(),
        // Practice sales are listed under Sales, so their absence here needs a word.
        || {
            if till().sandbox() {
                t!("reports.practice_sales_are_not_counted")
            } else {
                t!("reports.choose_other_dates")
            }
        },
    )
}

fn daily(summary: Loaded<SalesSummaryDto>) -> AnyElement {
    summary
        .show(|s| {
            let e = s.currency_exponent;
            let t = &s.total;
            if s.days.is_empty() {
                return view()
                    .child(nothing(t!("reports.no_sales_in_this_period")))
                    .child(scope(&s.scope));
            }
            view()
                .gap_6()
                .child(
                    ui::row()
                        .flex_wrap()
                        .items_stretch()
                        .gap_3()
                        .child(ui::headline(
                            ui::Mark::Icon(icons::CHART_COLUMN, Tint::Teal),
                            t!("reports.net_sales_incl_tax"),
                            money::amount(t.net_incl_tax, e),
                            format!(
                                "{} {}",
                                t!("reports.net_sales_excl_tax"),
                                money::amount(t.net_excl_tax, e)
                            ),
                        ))
                        .child(ui::headline(
                            ui::Mark::Icon(icons::RECEIPT, Tint::Blue),
                            t!("common.sales_n", n = t.sales_count),
                            money::amount(t.sales_total, e),
                            String::new(),
                        ))
                        .child(ui::headline(
                            ui::Mark::Icon(icons::UNDO_2, Tint::Violet),
                            t!("reports.refunds_n_returns", n = t.returns_count),
                            off(t.refunds, e),
                            String::new(),
                        )),
                )
                .child(ui::short_table(
                    || t!("reports.by_day"),
                    s.days.clone(),
                    vec![
                        ui::column(|| t!("reports.day"), 110.0, |d: &DayFiguresDto| d.date.clone()).grow(),
                        ui::column(
                            || t!("common.sales"),
                            150.0,
                            move |d: &DayFiguresDto| sold(&d.figures, e),
                        )
                        .figures(),
                        ui::column(
                            || t!("reports.discounts"),
                            120.0,
                            move |d: &DayFiguresDto| off(d.figures.discounts, e),
                        )
                        .figures(),
                        ui::column(
                            || t!("common.tax"),
                            120.0,
                            move |d: &DayFiguresDto| money::amount(d.figures.tax, e),
                        )
                        .figures(),
                        ui::column(
                            || t!("common.refunds"),
                            120.0,
                            move |d: &DayFiguresDto| off(d.figures.refunds, e),
                        )
                        .figures(),
                        ui::column(
                            || t!("reports.net_incl_tax"),
                            130.0,
                            move |d: &DayFiguresDto| money::amount(d.figures.net_incl_tax, e),
                        )
                        .figures(),
                    ],
                    move |d| Brief {
                        mark: None,
                        title: d.date.clone(),
                        detail: words::joined([
                            sold(&d.figures, e),
                            format!("{} {}", t!("common.refunds"), off(d.figures.refunds, e)),
                        ]),
                        value: money::amount(d.figures.net_incl_tax, e),
                        state: None,
                    },
                    false,
                ))
                .child(totals(s, &till().workspace().currency_code, e))
                .child(scope(&s.scope))
        })
        .into_element()
}

fn sold(f: &SalesFiguresDto, exponent: u8) -> String {
    format!("{} ({})", money::amount(f.sales_total, exponent), f.sales_count)
}

/// How the net comes about, line by line.
fn totals(s: &SalesSummaryDto, currency: &str, e: u8) -> View {
    let t = &s.total;
    let gross = if s.prices_include_tax {
        t!("reports.gross_sales_incl_tax")
    } else {
        t!("reports.gross_sales_excl_tax")
    };
    view()
        .max_w(px(460.0))
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("reports.totals_for_the_period")))
        .child(ui::heading(|| t!("reports.totals_for_the_period")).pb_1())
        .child(ui::fact(gross, money::amount(t.gross, e)))
        .child(ui::fact(|| t!("common.line_discounts"), off(t.line_discounts, e)))
        .child(ui::fact(
            || t!("reports.order_discounts"),
            off(t.order_discounts, e),
        ))
        .children((!t.service_charge.is_zero()).then(|| {
            ui::fact(
                || t!("checkout.service_charge"),
                money::amount(t.service_charge, e),
            )
        }))
        .children((!t.levy.is_zero()).then(|| {
            let name = SaleCharges::levy_name(currency);
            ui::fact(name, money::amount(t.levy, e))
        }))
        .child(ui::fact(|| t!("common.tax"), money::amount(t.tax, e)))
        .children(
            (!t.rounding.is_zero())
                .then(|| ui::fact(|| t!("reports.cash_rounding"), money::amount(t.rounding, e))),
        )
        .child(ui::fact(
            t!("common.sales_n", n = t.sales_count),
            money::amount(t.sales_total, e),
        ))
        .child(ui::fact(
            t!("reports.refunds_n_returns", n = t.returns_count),
            off(t.refunds, e),
        ))
        .child(ui::rule().my_2())
        .child(ui::sum(
            || t!("reports.net_sales_incl_tax"),
            money::amount(t.net_incl_tax, e),
        ))
        .child(ui::sum(
            || t!("reports.net_sales_excl_tax"),
            money::amount(t.net_excl_tax, e),
        ))
}

fn payments(store: Till, mix: Loaded<TenderMixDto>) -> AnyElement {
    let e = untracked(|| store.workspace().currency_exponent);
    let by = |r: &TenderMixRowDto| {
        if r.confirmation_source == "provider" {
            t!("reports.payment_provider")
        } else {
            t!("reports.recorded_by_staff")
        }
    };
    let taken = move |r: &TenderMixRowDto| format!("{} ({})", money::amount(r.taken, e), r.count);
    let back = move |r: &TenderMixRowDto| {
        if r.refund_count == 0 {
            String::new()
        } else {
            format!("{} ({})", off(r.refunded, e), r.refund_count)
        }
    };
    mix.show(move |m| {
        if m.rows.is_empty() {
            return view()
                .child(nothing(t!("reports.no_payments_in_this_period")))
                .child(scope(&m.scope));
        }
        view()
            .gap_4()
            .child(ui::short_table(
                || t!("reports.payment_mix"),
                m.rows.clone(),
                vec![
                    ui::column(
                        || t!("common.payment"),
                        140.0,
                        |r: &TenderMixRowDto| words::tender(r.kind),
                    )
                    .marked(|r| marks::tender(r.kind))
                    .grow(),
                    ui::column(|| t!("reports.confirmed_by"), 170.0, by),
                    ui::column(|| t!("reports.taken"), 160.0, taken).figures(),
                    ui::column(|| t!("common.refunded"), 160.0, back).figures(),
                    ui::column(
                        || t!("reports.net"),
                        140.0,
                        move |r: &TenderMixRowDto| money::amount(r.net, e),
                    )
                    .figures(),
                ],
                move |r| Brief {
                    mark: Some(marks::tender(r.kind)),
                    title: words::tender(r.kind),
                    detail: words::joined([by(r), taken(r), back(r)]),
                    value: money::amount(r.net, e),
                    state: None,
                },
                false,
            ))
            .child(ui::muted(|| t!("reports.cash_is_what_was_kept_handed")))
            .child(scope(&m.scope))
    })
    .into_element()
}

fn top(store: Till, best: Loaded<TopProductsDto>) -> AnyElement {
    let e = untracked(|| store.workspace().currency_exponent);
    let named = |r: &(usize, TopProductDto)| words::item(&r.1.name, &r.1.label);
    best.show(move |t| {
        if t.rows.is_empty() {
            return view()
                .child(nothing(t!("reports.no_sales_in_this_period")))
                .child(scope(&t.scope));
        }
        let rows: Vec<_> = t.rows.iter().cloned().enumerate().collect();
        view()
            .gap_4()
            .child(ui::short_table(
                || t!("reports.top_products"),
                rows,
                vec![
                    ui::column(
                        || "#".into(),
                        48.0,
                        |r: &(usize, TopProductDto)| (r.0 + 1).to_string(),
                    ),
                    ui::column(|| t!("common.item"), 200.0, named)
                        .grow()
                        .marked(|r| ui::Mark::Product(r.1.look)),
                    ui::column(
                        || t!("common.quantity"),
                        120.0,
                        |r: &(usize, TopProductDto)| money::quantity(r.1.quantity),
                    )
                    .figures(),
                    ui::column(
                        || t!("reports.value"),
                        150.0,
                        move |r: &(usize, TopProductDto)| money::amount(r.1.value, e),
                    )
                    .figures(),
                ],
                move |r| Brief {
                    mark: Some(ui::Mark::Product(r.1.look)),
                    title: format!("{}. {}", r.0 + 1, named(r)),
                    detail: money::quantity(r.1.quantity),
                    value: money::amount(r.1.value, e),
                    state: None,
                },
                false,
            ))
            .child(ui::muted(|| t!("reports.returns_made_in_the_period_are")))
            .child(scope(&t.scope))
    })
    .into_element()
}

/// CSV files: this report, or the records behind it.
fn exports(store: Till, report: Signal<Report>, period: Signal<Period>) -> impl IntoElement {
    let save = move |what: ExportDatasetDto| {
        let dated = !matches!(what, ExportDatasetDto::Products | ExportDatasetDto::Stock);
        let range = dated.then(|| range(period.get_untracked()));
        store.start(async move {
            let answer = store
                .ask(move |s| async move { api::report::export_csv(&s, what, range).await })
                .await;
            match answer {
                Ok(Some(file)) => store.notices.done(if file.rows == 1 {
                    t!("reports.saved_1_row_to_path", path = file.path)
                } else {
                    t!("reports.saved_n_rows_to_path", n = file.rows, path = file.path)
                }),
                Ok(None) => {} // changed their mind
                Err(e) => store.notices.problem(describe(&e)),
            }
        });
    };
    let record = move |name: fn() -> String, what: ExportDatasetDto| {
        ui::menu_action(icons::FILE_SPREADSHEET, name, || false, move || save(what))
    };
    ui::named_menu(icons::DOWNLOAD, || t!("reports.export_csv"))
        .child(ui::menu_action(
            icons::CHART_COLUMN,
            || t!("reports.this_report"),
            || false,
            move || {
                save(match report.get_untracked() {
                    Report::Overview | Report::Sales => ExportDatasetDto::SalesSummary,
                    Report::Payments => ExportDatasetDto::TenderMix,
                    Report::Top => ExportDatasetDto::TopProducts,
                    Report::Vat => ExportDatasetDto::Vat,
                });
            },
        ))
        .child(ui::menu_section(|| t!("reports.records_for_these_dates")))
        .child(record(
            || t!("reports.sale_lines"),
            ExportDatasetDto::Transactions,
        ))
        .child(record(|| t!("reports.payments"), ExportDatasetDto::Tenders))
        .child(record(|| t!("common.returns"), ExportDatasetDto::Returns))
        .child(record(
            || t!("reports.tax_invoices"),
            ExportDatasetDto::TaxInvoices,
        ))
        .child(ui::menu_section(|| t!("reports.as_they_are_now")))
        .child(record(|| t!("common.products"), ExportDatasetDto::Products))
        .child(record(|| t!("common.stock_on_hand"), ExportDatasetDto::Stock))
}
