//! First run: business, region, tax, owner, review. Enter moves on. Nothing is written until the
//! last step; the runtime then creates everything at once, and the owner is signed in with the
//! PIN they just chose.

use super::centred;
use super::sign_in::{is_pin, pin_field};
use crate::till::checkout::layout;
use crate::till::errors::describe;
use crate::till::join;
use crate::till::money::percent_to_ppm;
use crate::till::shell::phone;
use crate::till::state::till;
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::api;
use pos_runtime::dto::{CreateWorkspaceInput, TaxRateInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Business,
    Region,
    Tax,
    Owner,
    Review,
}

const STEPS: [Step; 5] = [Step::Business, Step::Region, Step::Tax, Step::Owner, Step::Review];
const MOST_RATES: usize = 3;

impl Step {
    fn name(self) -> String {
        match self {
            Step::Business => t!("common.business"),
            Step::Region => t!("setup.region"),
            Step::Tax => t!("common.tax"),
            Step::Owner => t!("common.owner"),
            Step::Review => t!("setup.review"),
        }
    }

    fn icon(self) -> ImageAsset {
        match self {
            Step::Business => icons::STORE,
            Step::Region => icons::MAP_PIN,
            Step::Tax => icons::PERCENT,
            Step::Owner => icons::USER,
            Step::Review => icons::CLIPBOARD_LIST,
        }
    }

    fn at(self) -> usize {
        STEPS.iter().position(|s| *s == self).unwrap_or_default()
    }
}

/// A tax rate being typed.
#[derive(Clone, Copy, PartialEq)]
struct Rate {
    id: usize,
    name: Signal<String>,
    percent: Signal<String>,
}

/// What was typed so far.
#[derive(Clone, Copy)]
struct Draft {
    business: Signal<String>,
    /// What kind of shop it is; the checkout is laid out for it.
    kind: Signal<&'static str>,
    address: Signal<String>,
    phone: Signal<String>,
    email: Signal<String>,
    country: Signal<String>,
    timezone: Signal<String>,
    currency: Signal<String>,
    prices_include_tax: Signal<bool>,
    rates: Signal<Vec<Rate>>,
    owner: Signal<String>,
    pin: Signal<String>,
    pin_again: Signal<String>,
}

fn trimmed(s: Signal<String>) -> String {
    s.with(|s| s.trim().to_owned())
}

fn letters(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_alphabetic())
}

impl Draft {
    /// Region, time zone and currency start as the device's.
    fn new() -> Self {
        let device = locale_settings();
        let country = locale().region().unwrap_or_default().to_ascii_uppercase();
        let empty = || signal(String::new());
        Self {
            business: empty(),
            kind: signal("other"),
            address: empty(),
            phone: empty(),
            email: empty(),
            currency: signal(currency_of(&country).to_owned()),
            country: signal(country),
            timezone: signal(device.time_zone.as_str().to_owned()),
            prices_include_tax: signal(true),
            rates: signal(vec![Rate {
                id: 0,
                name: signal("Standard".to_owned()),
                percent: empty(),
            }]),
            owner: empty(),
            pin: empty(),
            pin_again: empty(),
        }
    }

    /// What is still wrong with a step.
    fn check(self, step: Step) -> Option<String> {
        match step {
            Step::Business => trimmed(self.business)
                .is_empty()
                .then(|| t!("setup.enter_the_business_name")),
            Step::Region => {
                if !letters(&trimmed(self.country), 2) {
                    Some(t!("setup.enter_a_two_letter_country_code"))
                } else if trimmed(self.timezone).is_empty() {
                    Some(t!("setup.enter_a_time_zone_e_g"))
                } else {
                    (!letters(&trimmed(self.currency), 3))
                        .then(|| t!("setup.enter_a_three_letter_currency_code"))
                }
            }
            Step::Tax => self.check_rates(),
            Step::Owner => {
                if trimmed(self.owner).is_empty() {
                    Some(t!("setup.enter_the_owners_name"))
                } else if !self.pin.with(|p| is_pin(p)) {
                    Some(t!("setup.the_pin_must_be_4_to"))
                } else {
                    (self.pin.get() != self.pin_again.get()).then(|| t!("setup.the_two_pins_do_not_match"))
                }
            }
            Step::Review => None,
        }
    }

    /// The rates someone filled in, even half.
    fn typed_rates(self) -> Vec<(String, String)> {
        self.rates
            .get()
            .into_iter()
            .map(|r| (trimmed(r.name), trimmed(r.percent)))
            // The suggested name alone is not a rate yet.
            .filter(|(name, percent)| !percent.is_empty() || !(name.is_empty() || name == "Standard"))
            .collect()
    }

    fn check_rates(self) -> Option<String> {
        let rates = self.typed_rates();
        for (name, percent) in &rates {
            if name.is_empty() {
                return Some(t!("setup.give_every_tax_rate_a_name"));
            }
            if percent_to_ppm(percent).is_none() {
                return Some(t!("setup.enter_the_rate_for_name_as", name = name));
            }
        }
        let mut names: Vec<String> = rates.iter().map(|(n, _)| n.to_lowercase()).collect();
        names.sort();
        names.dedup();
        (names.len() != rates.len()).then(|| t!("setup.tax_rate_names_must_be_different"))
    }

    fn input(self) -> CreateWorkspaceInput {
        let some = |s: String| (!s.is_empty()).then_some(s);
        CreateWorkspaceInput {
            business_name: trimmed(self.business),
            legal_name: None,
            address_lines: self.address.with(|a| {
                a.lines()
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect()
            }),
            phone: some(trimmed(self.phone)),
            email: some(trimmed(self.email)),
            country_code: trimmed(self.country).to_uppercase(),
            timezone: trimmed(self.timezone),
            currency_code: trimmed(self.currency).to_uppercase(),
            prices_include_tax: self.prices_include_tax.get(),
            location_name: "Main".into(),
            register_name: "Till 1".into(),
            shop_kind: Some(self.kind.get().to_owned()),
            owner_name: trimmed(self.owner),
            owner_pin: self.pin.get(),
            tax_rates: self
                .typed_rates()
                .into_iter()
                .filter_map(|(name, percent)| {
                    Some(TaxRateInput {
                        name,
                        rate_ppm: percent_to_ppm(&percent)?,
                    })
                })
                .collect(),
        }
    }
}

fn currency_of(country: &str) -> &'static str {
    match country {
        "LK" => "LKR",
        "GB" => "GBP",
        "US" => "USD",
        "CA" => "CAD",
        "AU" => "AUD",
        "NZ" => "NZD",
        "IE" | "DE" | "FR" | "ES" | "IT" | "NL" | "BE" | "AT" | "PT" | "FI" => "EUR",
        "NG" => "NGN",
        "GH" => "GHS",
        "KE" => "KES",
        "ZA" => "ZAR",
        "IN" => "INR",
        "AE" => "AED",
        "SA" => "SAR",
        "JP" => "JPY",
        "KW" => "KWD",
        "SG" => "SGD",
        "MY" => "MYR",
        "PH" => "PHP",
        _ => "",
    }
}

#[component]
pub fn Setup() -> impl IntoElement {
    let store = till();
    let draft = Draft::new();
    let step = signal(Step::Business);
    let problem = signal(None::<String>);
    let busy = signal(false);
    let forward = element_ref();
    // A till that has a backup can come back here instead.
    let ways = signal(api::recover::RecoverWaysDto::default());
    let restoring = signal(false);
    // Or the shop is on another till already.
    let joining = signal(false);
    store.start(async move {
        let found = store
            .ask(|s| async move { api::recover::recover_ways(&s).await })
            .await;
        ways.set(found.unwrap_or_default());
    });
    // The review has no field to type in: Enter creates the shop.
    effect(move || {
        if step.get() == Step::Review {
            forward.focus();
        }
    });

    let create = move || {
        let input = draft.input();
        let pin = draft.pin.get_untracked();
        busy.set(true);
        store.start(async move {
            let answer = store
                .ask(move |s| async move {
                    let made = api::app::setup_create_workspace(&s, input).await?;
                    // A real, audited sign-in. If it fails, the sign-in screen is next anyway.
                    if let Err(e) = api::app::auth_login(&s, made.owner_user_id, pin).await {
                        tracing::warn!(code = e.code.as_str(), "sign-in after setup failed");
                    }
                    Ok(())
                })
                .await;
            match answer {
                Ok(()) => store.setup_done(),
                Err(e) => batch(|| {
                    busy.set(false);
                    problem.set(Some(describe(&e)));
                }),
            }
        });
    };
    let next = move || {
        if busy.get_untracked() {
            return;
        }
        let now = step.get_untracked();
        let wrong = untracked(|| draft.check(now));
        problem.set(wrong.clone());
        if wrong.is_some() {
            return;
        }
        match STEPS.get(now.at() + 1) {
            Some(s) => step.set(*s),
            None => create(),
        }
    };
    let back = move || {
        batch(|| {
            problem.set(None);
            if let Some(s) = step
                .get_untracked()
                .at()
                .checked_sub(1)
                .and_then(|i| STEPS.get(i))
            {
                step.set(*s);
            }
        });
    };

    when(restoring, move || {
        super::back::back(ways.get_untracked(), move || restoring.set(false))
    })
    .otherwise(move || {
        let leave = move || joining.set(false);
        when(joining, move || {
            centred(view().w(relative(1.0)).max_w(px(560.0)).child(join::card(leave)))
        })
        .otherwise(move || {
            centred(
                view()
                    .w(relative(1.0))
                    .max_w(px(640.0))
                    .gap_6()
                    .child(
                        view()
                            .gap_3()
                            .child(ui::title(|| t!("setup.set_up_sale_os")).text_2xl())
                            .child(ui::muted(|| {
                                t!(
                                    "setup.not_linked_to_the_cloud_everything",
                                    mode = t!("setup.sandbox_mode")
                                )
                            }))
                            // Whose backups are still here most likely wants them, not a new shop.
                            .child(when(
                                move || ways.get().here,
                                || ui::banner(Tone::Good, || t!("recover.backups_are_still_here")),
                            ))
                            .child(
                                ui::row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(when(
                                        move || ways.get().possible,
                                        move || {
                                            ui::icon_button(
                                                Kind::Secondary,
                                                icons::HISTORY,
                                                || t!("recover.bring_a_till_back"),
                                                move || restoring.set(true),
                                            )
                                            .flex_shrink(1.0)
                                        },
                                    ))
                                    .child(
                                        ui::icon_button(
                                            Kind::Secondary,
                                            icons::MONITOR_SMARTPHONE,
                                            || t!("tills.join_another_till_of_your_shop"),
                                            move || joining.set(true),
                                        )
                                        .flex_shrink(1.0),
                                    ),
                            ),
                    )
                    .child(steps(step))
                    .child(
                        ui::card()
                            .p_6()
                            .gap_4()
                            .child(dynamic(move || {
                                let now = step.get();
                                Some(
                                    ui::marked(now.icon(), Tint::Blue, ui::heading(now.name()))
                                        .into_element(),
                                )
                            }))
                            .child(dynamic(move || {
                                let now = step.get();
                                Some(untracked(|| fields(draft, now, next)))
                            }))
                            .child(when(
                                move || problem.with(Option::is_some),
                                move || ui::banner(Tone::Danger, move || problem.get().unwrap_or_default()),
                            ))
                            .child(
                                ui::row()
                                    .justify_end()
                                    .gap_2()
                                    .child(when(
                                        move || step.get() != Step::Business,
                                        move || {
                                            ui::button(Kind::Secondary, || t!("common.back"), back)
                                                .disabled(busy)
                                        },
                                    ))
                                    .child(
                                        ui::button(
                                            Kind::Primary,
                                            move || {
                                                if busy.get() {
                                                    t!("setup.creating")
                                                } else if step.get() == Step::Review {
                                                    t!("setup.create_and_sign_in")
                                                } else {
                                                    t!("common.next")
                                                }
                                            },
                                            next,
                                        )
                                        .element_ref(&forward)
                                        .disabled(busy),
                                    ),
                            ),
                    )
                    .child(view().items_center().child(ui::language_picker())),
            )
        })
    })
}

/// Where setup is up to: a bar per step, filled as they are done.
fn steps(step: Signal<Step>) -> impl IntoElement {
    let bars = ui::row()
        .gap_2()
        .accessible(true)
        .label(move || SharedString::from(t!("setup.step_n_of_m", n = step.get().at() + 1, m = STEPS.len())))
        .children(STEPS.into_iter().map(move |s| {
            view()
                .flex_1()
                .gap_1()
                .child(
                    view()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(move || theme().border)
                        .style_when(
                            move || s.at() <= step.get().at(),
                            |s| s.bg(move || theme().primary),
                        ),
                )
                // A phone has no room for five names beside each other.
                .child(when(|| !phone(), move || ui::caption(move || s.name())))
        }));
    view()
        .gap_1()
        .child(bars)
        .child(when(phone, move || ui::caption(move || step.get().name())))
}

fn fields(draft: Draft, step: Step, next: impl Fn() + Copy + 'static) -> View {
    let entry = move |label: fn() -> String, value: Signal<String>, first: bool| {
        ui::field(
            label,
            ui::none,
            ui::none,
            ui::text_input(label, value)
                .auto_focus(first)
                .on_submit(ui::entered(move |_| next())),
        )
        .flex_1()
        .min_w(px(180.0))
    };
    let side_by_side = || view().flex_row().flex_wrap().gap_3();
    let body = view().gap_4();
    match step {
        Step::Business => body
            .child(entry(|| t!("common.business_name"), draft.business, true))
            .child(
                view()
                    .gap_2()
                    .child(ui::strong(|| t!("setup.kind_of_shop")))
                    .child(layout::shops(
                        move || draft.kind.get().to_owned(),
                        move |kind| draft.kind.set(kind),
                    )),
            )
            .child(ui::field(
                || t!("setup.address_printed_on_receipts_one_line"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("setup.address_printed_on_receipts_one_line"), draft.address)
                    .multiline(true)
                    .min_h(|| px(76.0)),
            ))
            .child(
                side_by_side()
                    .child(entry(|| t!("setup.phone_optional"), draft.phone, false))
                    .child(entry(|| t!("setup.email_optional"), draft.email, false)),
            ),
        Step::Region => body.child(
            side_by_side()
                .child(entry(|| t!("setup.country_code"), draft.country, true))
                .child(entry(|| t!("common.time_zone"), draft.timezone, false))
                .child(entry(|| t!("common.currency"), draft.currency, false)),
        ),
        Step::Tax => body
            .child(ui::toggle_row(
                || t!("setup.prices_include_tax"),
                move || {
                    if draft.prices_include_tax.get() {
                        t!("setup.include_tax_common_for_vat_and")
                    } else {
                        t!("setup.exclude_tax_tax_is_added_at")
                    }
                },
                move || draft.prices_include_tax.get(),
                move |on| draft.prices_include_tax.set(on),
            ))
            .child(ui::muted(|| t!("setup.up_to_n_rates_now_more", n = MOST_RATES)))
            .child(each(
                draft.rates,
                |r| r.id,
                move |rate, at| {
                    let Rate { name, percent, .. } = untracked(|| rate.get());
                    let (name_label, rate_label) = (
                        move || t!("setup.rate_n_name", n = at.get() + 1),
                        move || t!("setup.rate_n_percent", n = at.get() + 1),
                    );
                    side_by_side()
                        .child(
                            ui::field(
                                name_label,
                                ui::none,
                                ui::none,
                                ui::text_input(name_label, name).on_submit(ui::entered(move |_| next())),
                            )
                            .flex_1(),
                        )
                        .child(
                            ui::field(
                                rate_label,
                                ui::none,
                                ui::none,
                                ui::number_text(rate_label, percent)
                                    .auto_focus(move || at.get() == 0)
                                    .on_submit(ui::entered(move |_| next())),
                            )
                            .w(px(120.0)),
                        )
                },
            ))
            .child(when(
                move || draft.rates.with(|r| r.len() < MOST_RATES),
                move || {
                    ui::icon_button(
                        Kind::Ghost,
                        icons::PLUS,
                        || t!("setup.add_another_rate"),
                        move || {
                            draft.rates.update(|r| {
                                r.push(Rate {
                                    id: r.len(),
                                    name: signal(String::new()),
                                    percent: signal(String::new()),
                                });
                            });
                        },
                    )
                    .self_start()
                },
            )),
        Step::Owner => body
            .child(entry(|| t!("setup.owners_name"), draft.owner, true))
            .child(
                side_by_side()
                    .child(
                        pin_field(|| t!("setup.pin_4_to_8_digits"), draft.pin, ui::none, false, next)
                            .flex_1(),
                    )
                    .child(
                        pin_field(|| t!("common.pin_again"), draft.pin_again, ui::none, false, next).flex_1(),
                    ),
            )
            .child(ui::muted(|| t!("setup.the_owner_can_add_cashiers_and"))),
        Step::Review => {
            let line = |label: fn() -> String, value: String| {
                view()
                    .flex_row()
                    .gap_4()
                    .child(ui::muted(label).w(px(96.0)))
                    .child(ui::body(value).flex_1())
            };
            let mut tax = vec![if draft.prices_include_tax.get() {
                t!("setup.prices_include_tax")
            } else {
                t!("setup.tax_added_at_the_till")
            }];
            tax.extend(draft.typed_rates().into_iter().map(|(n, p)| format!("{n} {p}%")));
            body.child(line(|| t!("common.business"), trimmed(draft.business)))
                .child(line(
                    || t!("setup.region"),
                    format!(
                        "{} · {} · {}",
                        trimmed(draft.country).to_uppercase(),
                        trimmed(draft.timezone),
                        trimmed(draft.currency).to_uppercase()
                    ),
                ))
                .child(line(|| t!("common.tax"), tax.join(" · ")))
                .child(line(|| t!("common.owner"), trimmed(draft.owner)))
        }
    }
}
