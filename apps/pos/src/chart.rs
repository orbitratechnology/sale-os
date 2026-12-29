//! Net sales by day as bars, and how a sum is made up as a ring. The same in the till's reports
//! and in the back office. The figures stand beside them in words, so a chart only has to show
//! how things compare.

use crate::money;
use crate::ui::{self, Lifts};
use chrono::NaiveDate;
use nsh_base::plot::{
    AxisPlacement, BandScale, BarCornerRadii, Scale, SliceClass, TickFormat, TooltipPlacement, bar, grid,
    pie, plot, plot_axis,
};
use nsh_base::theme;
use nsh_core::element::{RowAccessor, Rows};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::settlement::TenderKind;
use std::rc::Rc;

/// More days than this are read from the table.
const MOST: i64 = 366;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    date: NaiveDate,
    /// Minor units.
    net: i64,
    sales: i64,
}

/// Every day from the first to the last or until `today`; a day without sales is one of nothing.
/// `sold` says the net and the number of sales of a day.
pub fn days(
    from: NaiveDate,
    to: NaiveDate,
    today: NaiveDate,
    sold: impl Fn(&str) -> Option<(i64, i64)>,
) -> Vec<Day> {
    let to = to.min(today);
    if (to - from).num_days() > MOST {
        return Vec::new();
    }
    from.iter_days()
        .take_while(|d| *d <= to)
        .map(|date| {
            let (net, sales) = sold(&date.to_string()).unwrap_or_default();
            Day { date, net, sales }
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
pub fn by_day(days: Vec<Day>, exponent: u8) -> Option<View> {
    let days = Rc::new(days);
    if days.len() < 2 || days.iter().all(|d| d.net == 0) {
        return None;
    }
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
    bands.max_band_width = Some(px(44.0));
    let mut tips = BarCornerRadii::default();
    tips.top_left = px(8.0);
    tips.top_right = px(8.0);
    let chart = plot()
        .data(rows)
        .y(RowAccessor::key("net"))
        .x_scale(Some(Scale::Band(bands)))
        .h(px(230.0))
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
                .fill_color(move || theme().chart_1)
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
            .p_5()
            .gap_5()
            .child(
                view()
                    .gap(px(2.0))
                    .child(ui::heading(|| t!("office.net_by_day")))
                    .children(best.map(ui::caption)),
            )
            .child(view().pl(left).pb(px(24.0)).child(chart)),
    )
}

/// One part of a whole. `hue` is its place among the chart colours, the same wherever it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub minor: i64,
    pub hue: usize,
}

impl Part {
    /// What was paid one way, which has one colour on every screen.
    pub fn paid(kind: TenderKind, name: String, amount: Money) -> Self {
        Self {
            name,
            minor: amount.minor(),
            hue: match kind {
                TenderKind::CardExternal => 0,
                TenderKind::Cash => 1,
                TenderKind::QrExternal => 2,
                TenderKind::BankTransferExternal => 3,
                TenderKind::OtherExternal => 4,
            },
        }
    }
}

fn hue(at: usize) -> AdaptiveColor {
    match at {
        0 => theme().chart_1,
        1 => theme().chart_2,
        2 => theme().chart_3,
        3 => theme().chart_4,
        _ => theme().chart_5,
    }
}

/// In tenths of a percent. A part of nothing is nothing.
fn share(part: i64, whole: i64) -> i64 {
    part.checked_mul(1000)
        .and_then(|p| p.checked_div(whole))
        .unwrap_or_default()
}

/// Tenths of a percent in words: `12.5 %`.
pub fn percent(tenths: i64) -> String {
    let (whole, rest) = (tenths / 10, (tenths % 10).abs());
    if rest == 0 {
        format!("{whole} %")
    } else {
        format!("{whole}.{rest} %")
    }
}

/// What a sum is made up of: a ring, and beside every part its name, its share and its amount.
pub fn made_of(name: fn() -> String, parts: &[Part], exponent: u8) -> View {
    let parts: Vec<Part> = parts.iter().filter(|p| p.minor > 0).cloned().collect();
    let whole = parts.iter().map(|p| p.minor).fold(0_i64, i64::saturating_add);
    let amount = move |minor: i64| money::amount(Money::from_minor(minor), exponent);
    let spoken = parts
        .iter()
        .map(|p| format!("{} {}", p.name, percent(share(p.minor, whole))))
        .collect::<Vec<_>>()
        .join(", ");
    let rows = Rows::from_columns(
        parts.len(),
        [(
            "worth".into(),
            parts.iter().map(|p| drawn(p.minor, exponent)).collect::<Vec<_>>(),
        )],
    );
    let hues: Vec<usize> = parts.iter().map(|p| p.hue.min(4)).collect();
    let ring = plot()
        .data(rows)
        .size(px(168.0))
        .accessibility_label(move || Some(SharedString::from(spoken.clone())))
        .child(
            pie()
                .value(RowAccessor::key("worth"))
                .inner_radius(relative(0.68))
                .corner_radius(px(5.0))
                .pad_angle(Radians(0.035))
                .slice_class(SliceClass::from_fn(move |i| {
                    format!("fill-chart-{}", hues.get(i).copied().unwrap_or(4) + 1).into()
                })),
        );
    ui::card()
        .p_5()
        .gap_5()
        .child(ui::heading(name))
        .child(
            view().items_center().child(
                view().size(px(168.0)).child(ring).child(
                    view()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .pointer_events(PointerEvents::None)
                        .child(ui::caption(|| t!("common.total")))
                        .child(ui::sized(ui::figure(amount(whole)), 17.0).font_weight(FontWeight::BOLD)),
                ),
            ),
        )
        .child(view().gap_3().children(parts.into_iter().map(move |p| {
            let at = p.hue;
            ui::row()
                .gap_2()
                .child(view().size(px(10.0)).rounded_full().bg(move || hue(at)))
                .child(ui::body(p.name).flex_1().number_of_lines(1))
                .child(ui::muted(percent(share(p.minor, whole))))
                .child(
                    ui::figure(amount(p.minor))
                        .min_w(px(92.0))
                        .text_right()
                        .font_weight(FontWeight::SEMIBOLD),
                )
        })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_without_sales_are_there_and_days_to_come_are_not() {
        let on = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        let sold = |day: &str| (day == "2026-12-02").then_some((500, 1));
        let days = days(on(1), on(31), on(3), sold);
        assert_eq!(days.iter().map(|d| d.net).collect::<Vec<_>>(), [0, 500, 0]);
    }

    #[test]
    fn shares_are_in_tenths_of_a_percent() {
        assert_eq!(percent(share(1, 3)), "33.3 %");
        assert_eq!(percent(share(1, 2)), "50 %");
        assert_eq!(percent(-125), "-12.5 %");
        assert_eq!(share(5, 0), 0);
    }

    #[test]
    fn ticks_have_decimals_only_when_they_say_something() {
        assert_eq!(tick(1_250_000.0, 2), "1,250,000");
        assert_eq!(tick(0.5, 2), "0.50");
        assert_eq!(tick(-2000.0, 0), "-2,000");
    }
}
