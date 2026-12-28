//! What all registers sold: the headline figures, the days beside each other, and a table by day,
//! register or payment. It always says how complete that is.

use super::chart;
use super::shell::{page, phone, shown};
use super::state::office;
use crate::ui::{self, Brief, Period, Tone, icons};
use crate::{clock, marks, money, words};
use nsh_core::prelude::*;
use pos_cloud_client::{self as cloud, GroupBy, RegisterCompleteness, SalesReport, SalesReportRow};
use pos_domain::Money;
use pos_domain::catalog::Tint;

/// How the table can split the figures.
const WAYS: [GroupBy; 3] = [GroupBy::Day, GroupBy::Register, GroupBy::Tender];

pub fn sales() -> impl IntoElement {
    let office = office();
    let period = signal(week());
    let by = signal(GroupBy::Day);
    let asked = move || {
        let (from, to) = period.get().texts();
        let from = from?;
        // A period picked by its first day alone is that day.
        Some((office.open()?, to.unwrap_or_else(|| from.clone()), from))
    };
    let days = office.load(asked, |(shop, to, from)| {
        cloud::sales(shop, &from, &to, GroupBy::Day)
    });
    // By day it is the same report.
    let split = office.load(
        move || {
            (by.get() != GroupBy::Day)
                .then(asked)
                .flatten()
                .map(|a| (a, by.get()))
        },
        |((shop, to, from), by)| cloud::sales(shop, &from, &to, by),
    );
    page(
        super::state::Page::Sales,
        ui::period(
            || t!("reports.dates"),
            false,
            move || period.get(),
            move |p: Period| {
                if !p.is_any() {
                    period.set(p);
                }
            },
        ),
        ui::scroller()
            .flex_1()
            .child(view().p_5().child(shown(days, move |r| {
                view()
                    .gap_5()
                    .child(ui::banner(Tone::Neutral, complete(r)))
                    .child(headlines(r))
                    .children(chart::by_day(r))
                    .child(table_of(by, r, split))
                    .children((!r.completeness.registers.is_empty()).then(|| {
                        ui::part(
                            || t!("reports.registers"),
                            ui::card().px_4().py_1().child(ui::lines(
                                || t!("reports.registers"),
                                r.completeness.registers.iter().map(register).collect(),
                            )),
                        )
                        .max_w(px(560.0))
                    }))
                    .child(ui::muted(|| t!("reports.live_sales_only_refunds_are_of")))
            }))),
    )
}

fn week() -> Period {
    let today = clock::today();
    let first = today.checked_sub_days(chrono::Days::new(6)).unwrap_or(today);
    Period::days(first, today)
}

fn amount(minor: i64, exponent: u8) -> String {
    money::amount(Money::from_minor(minor), exponent)
}

fn off(minor: i64, exponent: u8) -> String {
    let says = amount(minor, exponent);
    if minor == 0 { says } else { words::less(&says) }
}

/// The rows added up.
fn total(rows: &[SalesReportRow]) -> SalesReportRow {
    let sum = |of: fn(&SalesReportRow) -> i64| rows.iter().map(of).fold(0_i64, i64::saturating_add);
    SalesReportRow {
        key: String::new(),
        label: String::new(),
        sales_count: sum(|r| r.sales_count),
        gross_minor: sum(|r| r.gross_minor),
        tax_minor: sum(|r| r.tax_minor),
        discount_minor: sum(|r| r.discount_minor),
        returns_count: sum(|r| r.returns_count),
        refunds_minor: sum(|r| r.refunds_minor),
        net_minor: sum(|r| r.net_minor),
    }
}

/// `sum` shared among `count`, to the nearest minor unit.
fn average(sum: i64, count: i64) -> Option<i64> {
    let half = count.checked_div(2)?;
    sum.checked_add(half)?.checked_div(count)
}

fn headlines(r: &SalesReport) -> View {
    let (all, e) = (total(&r.rows), r.currency_exponent);
    let card = |name: String, value: String, detail: String| {
        let spoken = format!("{name} {value}");
        ui::card()
            .flex_1()
            .min_w(px(160.0))
            .p_4()
            .gap_1()
            .accessible(true)
            .label(SharedString::from(spoken))
            .child(ui::muted(name))
            .child(ui::figure(value).text_2xl().font_weight(FontWeight::SEMIBOLD))
            .child(ui::caption(detail))
    };
    ui::row()
        .flex_wrap()
        .items_stretch()
        .gap_3()
        .child(card(
            format!("{} ({})", t!("reports.net"), r.currency_code),
            amount(all.net_minor, e),
            t!("office.after_refunds"),
        ))
        .child(card(
            t!("common.sales"),
            all.sales_count.to_string(),
            amount(all.gross_minor, e),
        ))
        .child(card(
            t!("office.average_sale"),
            average(all.gross_minor, all.sales_count).map_or_else(|| "–".to_owned(), |a| amount(a, e)),
            t!("office.before_refunds"),
        ))
        .child(card(
            t!("common.refunds"),
            off(all.refunds_minor, e),
            t!("office.returns_n", n = all.returns_count),
        ))
}

fn table_of(
    by: Signal<GroupBy>,
    days: &SalesReport,
    split: super::state::Loaded<SalesReport>,
) -> impl IntoElement + use<> {
    let name = |by: GroupBy| match by {
        GroupBy::Day => t!("reports.by_day"),
        GroupBy::Register => t!("reports.by_register"),
        GroupBy::Tender => t!("reports.by_payment"),
    };
    // Three names do not fit beside each other on a phone in every language.
    let menu = move || {
        ui::choice(
            || t!("reports.group_by"),
            move || {
                (0..)
                    .zip(WAYS)
                    .map(|(i, w): (usize, _)| (i.to_string(), name(w)))
                    .collect()
            },
            move || {
                let now = by.get();
                WAYS.iter().position(|w| *w == now).unwrap_or(0).to_string()
            },
            move |i| {
                if let Some(way) = i.parse::<usize>().ok().and_then(|i| WAYS.get(i)) {
                    by.set(*way);
                }
            },
        )
    };
    let tabs = move || {
        let parts = WAYS.map(|w| (w, Box::new(move || name(w)) as Box<dyn Fn() -> String>));
        ui::row().child(ui::segmented(move || by.get(), parts.into(), move |b| by.set(b)))
    };
    let days = days.clone();
    view().gap_3().child(when(phone, menu).otherwise(tabs)).child(
        when(move || by.get() == GroupBy::Day, {
            let days = days.clone();
            move || table(&days)
        })
        .otherwise(move || shown(split, table)),
    )
}

fn table(r: &SalesReport) -> View {
    let e = r.currency_exponent;
    let tender = r.group_by == GroupBy::Tender;
    if r.rows.is_empty() {
        return ui::empty(
            icons::CHART_COLUMN,
            || t!("reports.no_sales_from_any_register_in"),
            || t!("reports.choose_other_dates"),
        );
    }
    let paid = move |x: &SalesReportRow| words::TENDERS.into_iter().find(|k| tender && k.as_str() == x.key);
    let named = move |x: &SalesReportRow| {
        if x.key.is_empty() {
            return t!("common.total");
        }
        paid(x).map_or_else(|| x.label.clone(), words::tender)
    };
    let sold = move |x: &SalesReportRow| format!("{} ({})", amount(x.gross_minor, e), x.sales_count);
    let back = move |x: &SalesReportRow| {
        if x.returns_count == 0 {
            off(x.refunds_minor, e)
        } else {
            format!("{} ({})", off(x.refunds_minor, e), x.returns_count)
        }
    };
    let (name, first) = match r.group_by {
        GroupBy::Register => (t!("reports.all_registers_by_register"), t!("reports.register")),
        GroupBy::Tender => (t!("reports.all_registers_by_payment"), t!("common.payment")),
        GroupBy::Day => (t!("reports.all_registers_by_day"), t!("reports.day")),
    };
    let mut rows = r.rows.clone();
    // The latest day first, as in every other list.
    if r.group_by == GroupBy::Day {
        rows.reverse();
    }
    rows.push(total(&r.rows));
    let mut first_column = ui::column(move || first.clone(), 120.0, named).grow();
    if tender {
        // The total is of all ways together.
        first_column = first_column
            .marked(move |x| paid(x).map_or(ui::Mark::Icon(icons::LAYERS, Tint::Slate), marks::tender));
    }
    ui::short_table(
        move || name.clone(),
        rows,
        vec![
            first_column,
            ui::column(
                move || {
                    if tender {
                        t!("reports.taken")
                    } else {
                        t!("common.sales")
                    }
                },
                160.0,
                sold,
            )
            .figures(),
            ui::column(
                || t!("reports.discounts"),
                120.0,
                move |x: &SalesReportRow| off(x.discount_minor, e),
            )
            .figures()
            .only_when(move || !tender),
            ui::column(
                || t!("common.tax"),
                120.0,
                move |x: &SalesReportRow| amount(x.tax_minor, e),
            )
            .figures()
            .only_when(move || !tender),
            ui::column(|| t!("common.refunds"), 150.0, back).figures(),
            ui::column(
                || t!("reports.net"),
                140.0,
                move |x: &SalesReportRow| amount(x.net_minor, e),
            )
            .figures(),
        ],
        move |x| Brief {
            mark: paid(x).map(marks::tender),
            title: named(x),
            detail: words::joined([sold(x), back(x)]),
            value: amount(x.net_minor, e),
            state: None,
        },
        true,
    )
}

/// How far the figures can be trusted (PRD §15).
fn complete(r: &SalesReport) -> String {
    let missing = match r.completeness.unsynced() {
        0 => return t!("reports.fully_synchronized"),
        1 => t!("reports.1_register_has_unsynced_data"),
        n => t!("reports.n_registers_have_unsynced_data", n = n),
    };
    match r.completeness.last_synced() {
        Some(at) => t!(
            "reports.last_synced_time_registers",
            time = clock::moment(at),
            registers = missing
        ),
        None => missing,
    }
}

fn register(g: &RegisterCompleteness) -> Brief {
    let (tone, says) = if g.current {
        (Tone::Good, t!("reports.up_to_date"))
    } else if g.pending_known {
        (Tone::Warning, t!("reports.has_data_not_yet_sent"))
    } else if let Some(at) = &g.last_ack_at {
        let time = clock::moment(at);
        (Tone::Neutral, t!("reports.last_heard_from_time", time = time))
    } else {
        (Tone::Neutral, t!("reports.not_heard_from_yet"))
    };
    Brief {
        mark: Some(ui::Mark::Icon(icons::STORE, pos_domain::catalog::Tint::Slate)),
        title: g.code.clone(),
        detail: g.name.clone(),
        value: String::new(),
        state: Some((tone, says)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_average_is_to_the_nearest_and_of_something() {
        assert_eq!(average(1000, 3), Some(333));
        assert_eq!(average(1001, 2), Some(501));
        assert_eq!(average(0, 0), None);
    }
}
