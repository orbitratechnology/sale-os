//! Net sales by day, as bars. The table below it says the same in figures, so the chart only has
//! to show how the days compare.

use crate::clock;
use crate::money;
use crate::ui::{self, Lifts};
use chrono::NaiveDate;
use nsh_base::plot::{
    AxisPlacement, BandScale, BarCornerRadii, Scale, TickFormat, TooltipPlacement, bar, grid, plot, plot_axis,
};
use nsh_base::theme;
use nsh_core::element::{RowAccessor, Rows};
use nsh_core::prelude::*;
use pos_cloud_client::SalesReport;
use pos_domain::Money;
use std::rc::Rc;

/// More days than this are read from the table.
const MOST: i64 = 366;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Day {
    date: NaiveDate,
    /// Minor units.
    net: i64,
    sales: i64,
}

/// Every day of the report until `today`; a day without sales is one of nothing.
fn days(report: &SalesReport, today: NaiveDate) -> Vec<Day> {
    let (Ok(from), Ok(to)) = (report.from.parse::<NaiveDate>(), report.to.parse::<NaiveDate>()) else {
        return Vec::new();
    };
    let to = to.min(today);
    if (to - from).num_days() > MOST {
        return Vec::new();
    }
    from.iter_days()
        .take_while(|d| *d <= to)
        .map(|date| {
            let key = date.to_string();
            let row = report.rows.iter().find(|r| r.key == key);
            Day {
                date,
                net: row.map_or(0, |r| r.net_minor),
                sales: row.map_or(0, |r| r.sales_count),
            }
        })
        .collect()
}

/// For drawing only: every figure in words comes from the minor units.
#[expect(clippy::cast_precision_loss, reason = "a bar is not that exact")]
fn drawn(minor: i64, exponent: u8) -> f64 {
    minor as f64 / 10_f64.powi(i32::from(exponent))
}

/// A tick of the scale, without decimals that say nothing.
#[expect(clippy::cast_possible_truncation, reason = "ticks are round and small")]
fn tick(value: f64, exponent: u8) -> String {
    let minor = (value * 10_f64.powi(i32::from(exponent))).round() as i64;
    let text = money::amount(Money::from_minor(minor), exponent);
    match text.split_once('.') {
        Some((whole, rest)) if rest.bytes().all(|b| b == b'0') => whole.to_owned(),
        _ => text,
    }
}

/// Nothing for a single day or a period without sales.
pub fn by_day(report: &SalesReport) -> Option<View> {
    let days = Rc::new(days(report, clock::today()));
    if days.len() < 2 || days.iter().all(|d| d.net == 0) {
        return None;
    }
    let exponent = report.currency_exponent;
    let says = move |d: &Day| money::amount(Money::from_minor(d.net), exponent);
    let best = days.iter().max_by_key(|d| d.net).map(|d| {
        let (day, amount) = (d.date.to_string(), says(d));
        t!("office.highest_on", day = day, amount = amount)
    });
    let rows = Rows::from_columns(
        days.len(),
        [(
            "net".into(),
            days.iter().map(|d| drawn(d.net, exponent)).collect::<Vec<_>>(),
        )],
    );
    let hovered = signal(None::<u32>);
    let (at, named) = (days.clone(), days.clone());
    let pointed = computed(move || {
        hovered
            .get()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| at.get(i).cloned())
    });
    let spoken = best.clone().unwrap_or_default();
    // As wide as the longest amount on it.
    let longest = days.iter().map(|d| says(d).len()).max().unwrap_or(0);
    let left = px(f32::from(u8::try_from(longest).unwrap_or(16)) * 6.5 + 4.0);
    let count = days.len();
    let ticks = computed(move || {
        let fit = if crate::ui::phone() { 4 } else { 8 };
        let step = count.div_ceil(fit).max(1);
        (0..count)
            .step_by(step)
            .filter_map(|i| u32::try_from(i).ok().map(f64::from))
            .collect::<Vec<_>>()
    });
    let mut bands = BandScale::default();
    bands.padding_inner = Percentage(0.25);
    bands.padding_outer = Percentage(0.125);
    bands.max_band_width = Some(px(48.0));
    let mut tips = BarCornerRadii::default();
    tips.top_left = px(4.0);
    tips.top_right = px(4.0);
    let chart = plot()
        .data(rows)
        .y(RowAccessor::key("net"))
        .x_scale(Some(Scale::Band(bands)))
        .h(px(200.0))
        .accessibility_label(move || {
            Some(SharedString::from(format!(
                "{}. {spoken}",
                t!("office.net_by_day")
            )))
        })
        .on_hover_change(move |index: &Option<u32>| hovered.set(*index))
        .tooltip_placement(TooltipPlacement::Pointer)
        .tooltip_offset(px(12.0))
        .tooltip_content(
            view()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .lift(ui::Lift::Floating)
                .px_3()
                .py_2()
                .child(ui::caption(move || {
                    pointed.get().map(|d| d.date.to_string()).unwrap_or_default()
                }))
                .child(
                    ui::figure(move || pointed.get().map(|d| says(&d)).unwrap_or_default())
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::caption(move || {
                    let n = pointed.get().map_or(0, |d| d.sales);
                    t!("common.sales_n", n = n)
                })),
        )
        .child(grid().ticks(Some(4)).stroke_color(move || theme().border))
        .child(
            bar()
                .fill_color(move || theme().chart_2)
                .corner_radii(tips)
                .inactive_opacity(Some(Percentage(0.45))),
        )
        .child(
            plot_axis()
                .placement(AxisPlacement::Left)
                .ticks(Some(4))
                .format(Some(TickFormat::from_fn(move |v, _| tick(v, exponent).into())))
                .label_class("pr-2 text-xs text-muted-foreground tabular-nums"),
        )
        .child(
            plot_axis()
                .tick_values(move || Some(ticks.get()))
                .format(Some(TickFormat::from_fn(move |v, _| {
                    named
                        .iter()
                        .zip(0_u32..)
                        .find(|(_, i)| (f64::from(*i) - v).abs() < 0.5)
                        .map(|(d, _)| d.date.format("%m-%d").to_string())
                        .unwrap_or_default()
                        .into()
                })))
                .label_class("pt-2 text-xs text-muted-foreground tabular-nums"),
        );
    Some(
        ui::card()
            .p_4()
            .gap_4()
            .child(
                view()
                    .child(ui::strong(|| t!("office.net_by_day")))
                    .children(best.map(ui::caption)),
            )
            .child(view().pl(left).pb(px(24.0)).child(chart)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_cloud_client::{GroupBy, SalesReportRow};

    fn report(from: &str, to: &str, sold: &[(&str, i64)]) -> SalesReport {
        SalesReport {
            group_by: GroupBy::Day,
            from: from.into(),
            to: to.into(),
            currency_code: "LKR".into(),
            currency_exponent: 2,
            rows: sold
                .iter()
                .map(|(day, net)| SalesReportRow {
                    key: (*day).into(),
                    label: (*day).into(),
                    sales_count: 1,
                    gross_minor: *net,
                    tax_minor: 0,
                    discount_minor: 0,
                    returns_count: 0,
                    refunds_minor: 0,
                    net_minor: *net,
                })
                .collect(),
            as_of: String::new(),
            completeness: serde_json::from_str(r#"{"registers":[]}"#).unwrap(),
        }
    }

    #[test]
    fn days_without_sales_are_there_and_days_to_come_are_not() {
        let r = report("2026-12-01", "2026-12-31", &[("2026-12-02", 500)]);
        let days = days(&r, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap());
        assert_eq!(days.iter().map(|d| d.net).collect::<Vec<_>>(), [0, 500, 0]);
    }

    #[test]
    fn ticks_have_decimals_only_when_they_say_something() {
        assert_eq!(tick(1_250_000.0, 2), "1,250,000");
        assert_eq!(tick(0.5, 2), "0.50");
        assert_eq!(tick(-2000.0, 0), "-2,000");
    }
}
