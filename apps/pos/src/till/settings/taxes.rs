//! Tax rates with the days they apply, and the tax categories products belong to, exactly one of
//! them the default. A rate that changes on a day is a new rate from that day, and the old one
//! ends on it.

use super::{Desk, fault, general};
use crate::till::errors::describe;
use crate::till::money;
use crate::till::records::{self, Loaded};
use crate::ui::{self, Holds, Kind, Tone, Width, icons, part, stack};
use chrono::NaiveDate;
use nsh_core::prelude::*;
use pos_domain::{ErrorCode, TaxRateId};
use pos_runtime::ApiError;
use pos_runtime::api::config;
use pos_runtime::dto::{TaxCategoryConfigDto, TaxConfigDto, TaxRateConfigDto};

#[derive(Clone, PartialEq)]
enum Open {
    Rate(Option<TaxRateConfigDto>),
    Category(Option<TaxCategoryConfigDto>),
}

#[derive(Clone, Copy)]
struct Taxes {
    desk: Desk,
    all: Loaded<TaxConfigDto>,
    open: Signal<Option<Open>>,
}

impl Taxes {
    fn show(self, what: Option<Open>) {
        batch(|| {
            self.desk.problem.set(None);
            self.open.set(what);
        });
    }

    fn done<T>(self, answer: Result<T, ApiError>) {
        match answer {
            Ok(_) => {
                self.show(None);
                self.all.again();
            }
            Err(e) if e.code == ErrorCode::ConflictVersion => {
                self.show(None);
                self.desk
                    .till
                    .notices
                    .problem(t!("settings.it_was_changed_meanwhile_the_current"));
                self.all.again();
            }
            Err(e) => self.desk.problem.set(Some(explain(&e))),
        }
    }
}

fn explain(e: &ApiError) -> String {
    if e.code != ErrorCode::ValidationFailed {
        return describe(e);
    }
    match fault(e) {
        (Some("categories"), name) => t!(
            "settings.still_used_by_name_take_it",
            name = name.map_or_else(|| t!("settings.a_tax_category"), str::to_owned)
        ),
        (Some("name"), Some(name)) => {
            t!("settings.another_active_rate_called_name_covers", name = name)
        }
        (Some("name"), None) => t!("common.enter_a_name"),
        (Some("period"), _) => t!("settings.the_end_date_must_be_after"),
        (Some("default"), _) => t!("settings.one_tax_category_must_stay_the"),
        _ => describe(e),
    }
}

/// `20%`, and the days it applies.
fn rate_says(r: &TaxRateConfigDto) -> (String, Option<String>) {
    let days = match (&r.from, &r.to) {
        (None, None) => None,
        (Some(from), None) => Some(t!("settings.from_day", day = from)),
        (None, Some(to)) => Some(t!("settings.until_day", day = to)),
        (Some(from), Some(to)) => Some(t!("settings.from_day_until_day", from = from, to = to)),
    };
    (format!("{}%", money::ppm_to_percent(r.rate_ppm)), days)
}

pub(super) fn taxes() -> impl IntoElement {
    let desk = Desk::new();
    let taxes = Taxes {
        desk,
        all: records::load(
            desk.till,
            || (),
            |s, ()| async move { config::tax_config_get(&s).await },
        ),
        open: signal(None),
    };
    view()
        .gap_5()
        .child(general::group(&["Taxes"]))
        .child(taxes.all.show(move |all| lists(taxes, all)))
        .child(dynamic(move || {
            taxes.open.get().map(|what| {
                untracked(|| match what {
                    Open::Rate(r) => edit_rate(taxes, r).into_element(),
                    Open::Category(c) => edit_category(taxes, c).into_element(),
                })
            })
        }))
}

fn lists(taxes: Taxes, all: &TaxConfigDto) -> View {
    let rates: Vec<_> = all.rates.iter().filter(|r| !r.archived).cloned().collect();
    let names = |c: &TaxCategoryConfigDto| {
        rates
            .iter()
            .filter(|r| c.rate_ids.contains(&r.tax_rate_id))
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let none = rates.is_empty();
    let categories: Vec<_> = all
        .categories
        .iter()
        .filter(|c| !c.archived)
        .map(|c| {
            let (has, what) = (names(c), c.clone());
            line(
                c.name.clone(),
                move || {
                    if has.is_empty() {
                        t!("settings.no_tax")
                    } else {
                        has.clone()
                    }
                },
                c.is_default
                    .then(|| ui::badge(Tone::Neutral, || t!("settings.default"))),
                move || taxes.show(Some(Open::Category(Some(what.clone())))),
            )
        })
        .collect();
    let rates: Vec<_> = rates
        .iter()
        .map(|r| {
            let (percent, what) = (rate_says(r).0, r.clone());
            let days = r.clone();
            line(
                r.name.clone(),
                move || rate_says(&days).1.unwrap_or_else(|| t!("settings.always")),
                Some(view().child(ui::figure(percent))),
                move || taxes.show(Some(Open::Rate(Some(what.clone())))),
            )
        })
        .collect();
    view()
        .gap_5()
        .child(headed(
            || t!("settings.rates"),
            || t!("settings.add_a_rate"),
            move || taxes.show(Some(Open::Rate(None))),
            if none {
                ui::muted(|| t!("settings.no_rates_yet")).into_element()
            } else {
                stack(rates).into_element()
            },
        ))
        .child(headed(
            || t!("settings.tax_categories"),
            || t!("settings.add_a_tax_category"),
            move || taxes.show(Some(Open::Category(None))),
            view()
                .gap_2()
                .child(ui::caption(|| t!("settings.each_product_belongs_to_one_tax")))
                .child(stack(categories))
                .into_element(),
        ))
}

/// A part with a way to add to it.
fn headed(
    name: fn() -> String,
    add: fn() -> String,
    on_add: impl Fn() + 'static,
    content: AnyElement,
) -> View {
    part(
        name,
        view()
            .gap_2()
            .child(content)
            .child(ui::row().child(ui::icon_button(Kind::Secondary, icons::PLUS, add, on_add))),
    )
}

/// A thing of the list; pressing it opens it.
fn line(
    name: String,
    detail: impl Fn() -> String + 'static,
    end: Option<View>,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let spoken = name.clone();
    nsh_base::button()
        .on_press(on_press)
        .accessibility_label(move || Some(SharedString::from(spoken.clone())))
        .flex_row()
        .items_center()
        .gap_3()
        .px_5()
        .py_2()
        .min_h(px(48.0))
        .rounded(px(10.0))
        .hover(|s| s.bg(move || nsh_base::theme().accent))
        .focus_visible(|s| s.bg(move || nsh_base::theme().accent))
        .child(
            view()
                .flex_1()
                .child(ui::strong(name).number_of_lines(1))
                .child(ui::caption(detail).number_of_lines(2)),
        )
        .children(end)
        .child(ui::quiet_icon(icons::CHEVRON_RIGHT))
        .into_element()
}

fn actions(taxes: Taxes, archive: Option<Box<dyn Fn()>>, save: impl Fn() + 'static) -> View {
    let busy = move || taxes.desk.busy.get();
    ui::row()
        .gap_2()
        .children(archive.map(|a| ui::button(Kind::Ghost, || t!("common.archive"), a).disabled(busy)))
        .child(ui::spacer())
        .child(ui::button(
            Kind::Secondary,
            || t!("common.cancel"),
            move || taxes.show(None),
        ))
        .child(ui::button(Kind::Primary, || t!("common.save"), save).disabled(busy))
}

fn edit_rate(taxes: Taxes, rate: Option<TaxRateConfigDto>) -> impl IntoElement {
    let was = rate.is_some();
    let name = signal(rate.as_ref().map(|r| r.name.clone()).unwrap_or_default());
    let percent = signal(
        rate.as_ref()
            .map(|r| money::ppm_to_percent(r.rate_ppm))
            .unwrap_or_default(),
    );
    let day = |d: Option<&String>| signal(d.and_then(|d| d.parse::<NaiveDate>().ok()));
    let from = day(rate.as_ref().and_then(|r| r.from.as_ref()));
    let to = day(rate.as_ref().and_then(|r| r.to.as_ref()));
    let id = rate.as_ref().map(|r| (r.tax_rate_id, r.version));
    let save = move || {
        let Some(ppm) = money::percent_to_ppm(percent.get_untracked().trim().trim_end_matches('%')) else {
            taxes
                .desk
                .problem
                .set(Some(t!("settings.enter_the_rate_as_a_percentage")));
            return;
        };
        let named = name.get_untracked().trim().to_owned();
        let iso = |d: Signal<Option<NaiveDate>>| d.get_untracked().map(|d| d.to_string());
        let (from, to) = (iso(from), iso(to));
        taxes.desk.run(
            move |s| async move {
                config::tax_rate_save(&s, id.map(|i| i.0), named, ppm, from, to, id.map(|i| i.1)).await
            },
            move |answer| taxes.done(answer),
        );
    };
    let archive = id.map(|(id, version)| {
        Box::new(move || {
            taxes.desk.run(
                move |s| async move { config::tax_rate_archive(&s, id, version).await },
                move |answer| taxes.done(answer),
            );
        }) as Box<dyn Fn()>
    });
    let days = move |label: fn() -> String, none: fn() -> String, value| {
        ui::field(label, ui::none, ui::none, ui::day(label, none, value)).flex_1()
    };
    ui::modal(
        move || {
            if was {
                t!("settings.change_a_rate")
            } else {
                t!("settings.add_a_rate")
            }
        },
        Width::Medium,
        move || taxes.show(None),
        view()
            .gap_4()
            .child(taxes.desk.trouble())
            .child(ui::field(
                || t!("common.name"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("common.name"), Holds::Name(80), name)
                    .auto_focus(true)
                    .placeholder(|| t!("settings.e_g_vat_20_percent"))
                    .on_submit(ui::entered(move |_| save())),
            ))
            .child(ui::field(
                || t!("settings.rate_percent"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("settings.rate_percent"), Holds::Percent, percent)
                    .w(px(120.0))
                    .on_submit(ui::entered(move |_| save())),
            ))
            .child(
                view()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .gap_3()
                            .child(days(|| t!("common.from"), || t!("settings.always"), from))
                            .child(days(
                                || t!("settings.until_not_including"),
                                || t!("settings.no_end"),
                                to,
                            )),
                    )
                    .child(ui::caption(|| t!("settings.leave_the_dates_empty_for_a"))),
            )
            .child(actions(taxes, archive, save)),
    )
}

fn edit_category(taxes: Taxes, category: Option<TaxCategoryConfigDto>) -> impl IntoElement {
    let was = category.is_some();
    let name = signal(category.as_ref().map(|c| c.name.clone()).unwrap_or_default());
    let rates = signal(category.as_ref().map(|c| c.rate_ids.clone()).unwrap_or_default());
    let first = category.as_ref().is_some_and(|c| c.is_default);
    let default = signal(first);
    let id = category.as_ref().map(|c| (c.tax_category_id, c.version));
    let save = move || {
        let named = name.get_untracked().trim().to_owned();
        if named.is_empty() {
            taxes.desk.problem.set(Some(t!("common.enter_a_name")));
            return;
        }
        let (rates, default) = (rates.get_untracked(), default.get_untracked());
        taxes.desk.run(
            move |s| async move {
                config::tax_category_save(&s, id.map(|i| i.0), named, rates, default, id.map(|i| i.1)).await
            },
            move |answer| taxes.done(answer),
        );
    };
    let offered: Vec<TaxRateConfigDto> = untracked(|| taxes.all.get())
        .map(|all| all.rates.iter().filter(|r| !r.archived).cloned().collect())
        .unwrap_or_default();
    let choose = move |id: TaxRateId, on: bool| {
        rates.update(|r| {
            r.retain(|x| *x != id);
            if on {
                r.push(id);
            }
        });
    };
    ui::modal(
        move || {
            if was {
                t!("settings.change_a_tax_category")
            } else {
                t!("settings.add_a_tax_category")
            }
        },
        Width::Small,
        move || taxes.show(None),
        view()
            .gap_4()
            .child(taxes.desk.trouble())
            .child(ui::field(
                || t!("common.name"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("common.name"), Holds::Name(80), name)
                    .auto_focus(true)
                    .placeholder(|| t!("settings.e_g_zero_rated"))
                    .on_submit(ui::entered(move |_| save())),
            ))
            .child(ui::usual(
                name,
                [
                    t!("usual.zero_rated"),
                    t!("usual.exempt"),
                    t!("usual.reduced_rate"),
                ],
            ))
            .child(
                view()
                    .gap_1()
                    .child(ui::strong(|| t!("settings.rates")))
                    .children(offered.into_iter().map(|r| {
                        let id = r.tax_rate_id;
                        let says = move || {
                            let (percent, days) = rate_says(&r);
                            match days {
                                Some(days) => format!("{} · {percent} · {days}", r.name),
                                None => format!("{} · {percent}", r.name),
                            }
                        };
                        ui::tick(
                            says,
                            move || rates.with(|r| r.contains(&id)),
                            move |on| choose(id, on),
                        )
                    }))
                    .child(ui::caption(|| t!("settings.rates_you_tick_are_added_up"))),
            )
            // The default stays one until another category becomes it.
            .children((!first).then(|| {
                ui::toggle_row(
                    || t!("settings.use_for_new_products"),
                    || t!("settings.one_category_is_the_default"),
                    move || default.get(),
                    move |on| default.set(on),
                )
            }))
            .child(actions(taxes, None, save)),
    )
}
