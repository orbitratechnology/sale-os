//! A span of days, for lists and reports: one control instead of two date fields.

use super::icons::{self, quiet_icon};
use super::tokens::{self, Lift, Lifts};
use super::typography::{body, caption, muted, strong};
use crate::clock;
use chrono::{Datelike, Days, NaiveDate};
use nsh_base::{
    CalendarEntry, CalendarItemKind, DatePickerElement, DateRangePreset, DateTime, PickedDate, date_picker,
    theme,
};
use nsh_core::prelude::*;

/// Both ends are included. No ends: any day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Period {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

impl Period {
    pub fn days(from: NaiveDate, to: NaiveDate) -> Self {
        Self {
            from: Some(from),
            to: Some(to),
        }
    }

    pub fn today() -> Self {
        let today = clock::today();
        Self::days(today, today)
    }

    pub fn is_any(self) -> bool {
        self == Self::default()
    }

    /// The ends as the runtime reads them, `2026-12-27`.
    pub fn texts(self) -> (Option<String>, Option<String>) {
        let text = |d: Option<NaiveDate>| d.map(|d| d.to_string());
        (text(self.from), text(self.to))
    }

    /// Its name, or its days.
    fn says(self, any: bool, today: NaiveDate) -> String {
        if let Some((name, _)) = named(any, today).into_iter().find(|(_, p)| *p == self) {
            return name;
        }
        match (self.from, self.to) {
            (Some(a), Some(b)) if a == b => a.to_string(),
            (Some(a), Some(b)) => format!("{a} – {b}"),
            (Some(a), None) | (None, Some(a)) => a.to_string(),
            (None, None) => t!("common.any"),
        }
    }
}

/// The spans people ask for most.
fn spans(today: NaiveDate) -> [Period; 5] {
    let back = |days| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    let first = |day: NaiveDate| day.with_day(1).unwrap_or(day);
    let before = first(today).pred_opt().unwrap_or(today);
    [
        Period::days(today, today),
        Period::days(back(1), back(1)),
        Period::days(back(6), today),
        Period::days(first(today), today),
        Period::days(first(before), before),
    ]
}

fn named(any: bool, today: NaiveDate) -> Vec<(String, Period)> {
    let names = [
        t!("reports.today"),
        t!("reports.yesterday"),
        t!("reports.last_7_days"),
        t!("reports.this_month"),
        t!("reports.last_month"),
    ];
    let mut all: Vec<_> = names.into_iter().zip(spans(today)).collect();
    if any {
        all.insert(0, (t!("common.any"), Period::default()));
    }
    all
}

/// One thing in the calendar: an arrow, a month, a weekday or a day.
fn entry(item: &CalendarEntry) -> AnyElement {
    let nth = |list: String, n: i32| {
        usize::try_from(n)
            .ok()
            .and_then(|n| list.split(' ').nth(n).map(str::to_owned))
            .unwrap_or_default()
    };
    match item.kind {
        CalendarItemKind::Previous => quiet_icon(icons::CHEVRON_LEFT).into_element(),
        CalendarItemKind::Next => quiet_icon(icons::CHEVRON_RIGHT).into_element(),
        CalendarItemKind::Weekday => caption(nth(t!("ui.weekdays"), item.value)).into_element(),
        CalendarItemKind::MonthToggle | CalendarItemKind::Month => view()
            .px_2()
            .child(strong(nth(t!("ui.months"), item.value - 1)))
            .into_element(),
        CalendarItemKind::YearToggle | CalendarItemKind::Year => {
            view().px_2().child(strong(item.value.to_string())).into_element()
        }
        // The day takes its colour from the item: it differs in a range and at its ends.
        _ => text(item.value.to_string()).tabular_nums().into_element(),
    }
}

/// How every calendar looks, and what it is called.
fn dressed(picker: DatePickerElement, name: impl Fn() -> String + 'static) -> DatePickerElement {
    picker
        .first_day_of_week(1_u32)
        .accessibility_label(move || Some(SharedString::from(name())))
        .previous_accessibility_label(|| Some(SharedString::from(t!("ui.earlier"))))
        .next_accessibility_label(|| Some(SharedString::from(t!("ui.later"))))
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_4()
                .rounded(px(20.0))
                .bg(move || theme().popover)
                .text_color(move || theme().popover_foreground)
                .lift(Lift::Floating)
        })
        .backdrop_style(|s| s.bg(tokens::scrim))
        .content_class("flex-row gap-3")
        .presets_class("gap-0.5 min-w-28")
        .preset_class("rounded-[10px] px-3 py-2 text-sm hover:bg-accent focus-visible:bg-accent")
        .header_class("flex-row items-center justify-between pb-1")
        .row_class("flex-row justify-between")
        .item_class(
            "group h-9 min-w-9 items-center justify-center rounded-[10px] text-sm hover:bg-accent \
             focus-visible:ring-2 focus-visible:ring-ring data-today:font-semibold \
             data-outside:text-muted-foreground selected:bg-primary \
             selected:text-primary-foreground data-range-middle:rounded-none \
             data-range-middle:bg-accent data-range-middle:text-accent-foreground \
             data-range-preview-middle:rounded-none data-range-preview-middle:bg-accent",
        )
        .render_item(entry)
}

/// What opens a calendar.
fn face(inside: impl IntoIterator<Item = AnyElement>) -> View {
    view()
        .min_h(tokens::control_height)
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(14.0))
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().card)
        .hover(|s| s.bg(move || theme().accent))
        .child(quiet_icon(icons::CALENDAR))
        .children(inside)
}

/// Picks one day in a form; `none` is what no day is called.
pub fn day(
    name: impl Fn() -> String + Clone + 'static,
    none: impl Fn() -> String + Clone + 'static,
    value: Signal<Option<NaiveDate>>,
) -> impl IntoElement {
    let empty = none.clone();
    dressed(
        date_picker()
            .value(move || DateTime::Single(value.get().map(|d| d.and_time(chrono::NaiveTime::MIN))))
            .on_change(move |next: &PickedDate| value.set(next.value.start().map(|d| d.date())))
            .presets(move || vec![DateRangePreset::date_time(empty(), DateTime::Single(None))]),
        name,
    )
    .trigger(face([
        body(move || value.get().map_or_else(&none, |d| d.to_string()))
            .flex_1()
            .number_of_lines(1)
            .into_element(),
        quiet_icon(icons::CHEVRON_DOWN).into_element(),
    ]))
}

/// Picks a period: a name such as "Today", or a first and a last day. `any` offers no limit too.
pub fn period(
    name: impl Fn() -> String + Clone + 'static,
    any: bool,
    value: impl Fn() -> Period + Clone + 'static,
    on_change: impl Fn(Period) + 'static,
) -> impl IntoElement {
    let today = clock::today;
    let (spoken, shown) = (name.clone(), value.clone());
    dressed(
        date_picker()
            .range(true)
            .value(move || {
                let p = value();
                DateTime::Range(
                    p.from.map(|d| d.and_time(chrono::NaiveTime::MIN)),
                    p.to.map(|d| d.and_time(chrono::NaiveTime::MIN)),
                )
            })
            .on_change(move |next: &PickedDate| {
                on_change(Period {
                    from: next.value.start().map(|d| d.date()),
                    to: next.value.end().map(|d| d.date()),
                });
            })
            .presets(move || {
                named(any, today())
                    .into_iter()
                    .map(|(name, p)| match (p.from, p.to) {
                        (Some(a), Some(b)) => DateRangePreset::range(name, a, b),
                        _ => DateRangePreset::date_time(name, DateTime::Range(None, None)),
                    })
                    .collect::<Vec<_>>()
            }),
        spoken,
    )
    .trigger(face([
        muted(name).into_element(),
        body(move || shown().says(any, today()))
            .number_of_lines(1)
            .into_element(),
        quiet_icon(icons::CHEVRON_DOWN).into_element(),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_end_today_and_the_month_starts_on_its_first() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        let [today, yesterday, week, month, last] = spans(day(3, 1));
        assert_eq!(today, Period::days(day(3, 1), day(3, 1)));
        assert_eq!(yesterday, Period::days(day(2, 28), day(2, 28)));
        assert_eq!(week, Period::days(day(2, 23), day(3, 1)));
        assert_eq!(month, Period::days(day(3, 1), day(3, 1)));
        assert_eq!(last, Period::days(day(2, 1), day(2, 28)));
        assert_eq!(
            week.texts(),
            (Some("2026-02-23".into()), Some("2026-03-01".into()))
        );
    }
}
