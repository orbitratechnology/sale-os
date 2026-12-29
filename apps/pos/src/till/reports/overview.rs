//! How the shop does, at a glance: the figures with how they moved, the days, how people paid,
//! what sells best and what runs low. The other reports say the same in full.

use super::{nothing, off, range, scope};
use crate::chart::{self, Part};
use crate::clock;
use crate::till::records::load;
use crate::till::state::{Screen, Till};
use crate::till::{money, words};
use crate::ui::{self, Brief, Kind, Mark, Period, Tone, icons};
use chrono::{Days, NaiveDate};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::api;
use pos_runtime::dto::{
    DateRangeDto, SalesFiguresDto, SalesSummaryDto, StockRowDto, TenderMixDto, TopByDto, TopProductsDto,
};

/// How many products each list names.
const FEW: usize = 5;
/// Fewer days than this are drawn with the days before them.
const WEEK: u64 = 7;

#[derive(PartialEq)]
struct Seen {
    now: SalesSummaryDto,
    before: SalesSummaryDto,
    /// The days of the chart.
    days: SalesSummaryDto,
    drawn: (NaiveDate, NaiveDate),
    one_day: bool,
    mix: TenderMixDto,
    best: TopProductsDto,
    low: Vec<StockRowDto>,
}

fn of(from: NaiveDate, to: NaiveDate) -> DateRangeDto {
    range(Period::days(from, to))
}

pub(super) fn overview(store: Till, period: Signal<Period>) -> AnyElement {
    load(
        store,
        move || {
            let p = period.get();
            let from = p.from.or(p.to).unwrap_or_else(clock::today);
            (from, p.to.unwrap_or(from))
        },
        |s, (from, to)| async move {
            let length = to.signed_duration_since(from).num_days().unsigned_abs() + 1;
            let back = |day: NaiveDate, days: u64| day.checked_sub_days(Days::new(days)).unwrap_or(day);
            let first = if length < WEEK { back(to, WEEK - 1) } else { from };
            Ok(Seen {
                now: api::report::reports_sales_summary(&s, of(from, to)).await?,
                before: api::report::reports_sales_summary(&s, of(back(from, length), back(from, 1))).await?,
                days: api::report::reports_sales_summary(&s, of(first, to)).await?,
                drawn: (first, to),
                one_day: length == 1,
                mix: api::report::reports_tender_mix(&s, of(from, to)).await?,
                best: api::report::reports_top_products(&s, of(from, to), TopByDto::Value, 5).await?,
                low: api::report::reports_stock(&s, true).await?.rows,
            })
        },
    )
    .show(move |seen| shown(store, seen))
    .into_element()
}

fn shown(store: Till, seen: &Seen) -> View {
    let e = seen.now.currency_exponent;
    let sold = |day: &str| {
        seen.days
            .days
            .iter()
            .find(|d| d.date == day)
            .map(|d| (d.figures.net_incl_tax.minor(), i64::from(d.figures.sales_count)))
    };
    let (from, to) = seen.drawn;
    let bars = chart::by_day(chart::days(from, to, clock::today(), sold), e);
    let quiet = seen.now.days.is_empty();
    if quiet && bars.is_none() {
        return view()
            .child(nothing(t!("reports.no_sales_in_this_period")))
            .child(scope(&seen.now.scope));
    }
    let paid: Vec<Part> = seen
        .mix
        .rows
        .iter()
        .map(|r| Part::paid(r.kind, words::tender(r.kind), r.net))
        .collect();
    let pair = || ui::row().flex_wrap().items_stretch().gap_4();
    view()
        .gap_4()
        .child(figures(seen, e))
        .child(
            pair()
                .children(bars.map(|b| b.flex_grow(2.0).basis(px(480.0)).flex_shrink(1.0)))
                .children(
                    paid.iter()
                        .any(|p| p.minor > 0)
                        .then(|| chart::made_of(|| t!("reports.payment_mix"), &paid, e))
                        .map(|c| c.flex_grow(1.0).basis(px(300.0)).flex_shrink(1.0)),
                ),
        )
        .child(
            pair()
                .children((!seen.best.rows.is_empty()).then(|| best(seen, e)))
                .child(low(store, &seen.low)),
        )
        .child(scope(&seen.now.scope))
}

/// A sale on average, to the nearest minor unit.
fn average(f: &SalesFiguresDto) -> i64 {
    let n = i64::from(f.sales_count);
    f.sales_total
        .minor()
        .checked_add(n / 2)
        .and_then(|sum| sum.checked_div(n))
        .unwrap_or_default()
}

fn figures(seen: &Seen, e: u8) -> View {
    let (now, before) = (&seen.now.total, &seen.before.total);
    let one_day = seen.one_day;
    // More than nothing is not a share of it.
    let moved = move |now: i64, before: i64| {
        let tenths = now.checked_sub(before)?.checked_mul(1000)?.checked_div(before)?;
        // A day that has only begun is not a bad one.
        (now > 0 && before > 0).then(|| {
            let against = if one_day {
                t!("reports.than_the_day_before")
            } else {
                t!("reports.than_the_days_before")
            };
            ui::trend(tenths, chart::percent(tenths.abs()), against)
        })
    };
    let average_of = |f: &SalesFiguresDto| average(f);
    ui::row()
        .flex_wrap()
        .items_stretch()
        .gap_4()
        .child(
            ui::headline(
                Mark::Icon(icons::CHART_COLUMN, Tint::Blue),
                t!("reports.net_sales_incl_tax"),
                money::amount(now.net_incl_tax, e),
                String::new(),
            )
            .children(moved(now.net_incl_tax.minor(), before.net_incl_tax.minor())),
        )
        .child(
            ui::headline(
                Mark::Icon(icons::RECEIPT, Tint::Teal),
                t!("common.sales"),
                now.sales_count.to_string(),
                String::new(),
            )
            .children(moved(i64::from(now.sales_count), i64::from(before.sales_count))),
        )
        .child(
            ui::headline(
                Mark::Icon(icons::SHOPPING_CART, Tint::Amber),
                t!("office.average_sale"),
                money::amount(pos_domain::Money::from_minor(average_of(now)), e),
                String::new(),
            )
            .children(moved(average_of(now), average_of(before))),
        )
        .child(
            ui::headline(
                Mark::Icon(icons::UNDO_2, Tint::Violet),
                t!("common.refunds"),
                off(now.refunds, e),
                String::new(),
            )
            .child(ui::caption(t!("office.returns_n", n = now.returns_count)).pt_1()),
        )
}

fn list(name: fn() -> String, act: Option<AnyElement>, content: impl IntoElement) -> View {
    ui::card()
        .flex_1()
        .basis(px(380.0))
        .p_5()
        .gap_3()
        .child(ui::row().justify_between().child(ui::heading(name)).children(act))
        .child(content)
}

fn best(seen: &Seen, e: u8) -> View {
    let rows = seen.best.rows.iter().map(|r| Brief {
        mark: Some(Mark::Product(r.look)),
        title: words::item(&r.name, &r.label),
        detail: t!("reports.n_sold", n = money::quantity(r.quantity)),
        value: money::amount(r.value, e),
        state: None,
    });
    list(
        || t!("reports.top_products"),
        None,
        ui::lines(|| t!("reports.top_products"), rows.collect()),
    )
}

fn low(store: Till, rows: &[StockRowDto]) -> View {
    let go = ui::button(
        Kind::Ghost,
        || t!("common.stock"),
        move || store.go(Screen::Stock),
    );
    let content = if rows.is_empty() {
        ui::empty(
            icons::CIRCLE_CHECK,
            || t!("reports.nothing_runs_low"),
            || t!("reports.low_stock_shows_here"),
        )
    } else {
        ui::lines(
            || t!("reports.running_low"),
            rows.iter()
                .take(FEW)
                .map(|r| Brief {
                    mark: Some(Mark::Product(r.look)),
                    title: words::item(&r.name, &r.label),
                    detail: r.sku.clone().unwrap_or_default(),
                    value: String::new(),
                    state: Some(if money::none_left(r.sellable) {
                        (Tone::Danger, t!("checkout.none_in_stock"))
                    } else {
                        (
                            Tone::Warning,
                            t!("reports.n_left", n = money::quantity(r.sellable)),
                        )
                    }),
                })
                .collect(),
        )
    };
    list(|| t!("reports.running_low"), Some(go.into_element()), content)
}
