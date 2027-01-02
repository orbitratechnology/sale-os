//! First run: business, region, tax, owner, review. Enter moves on. Nothing is written until the
//! last step; the runtime then creates everything at once, and the owner is signed in with the
//! PIN they just chose.

use super::centred;
use super::sign_in::{is_pin, pin_field};
use crate::brand;
use crate::places;
use crate::till::checkout::layout;
use crate::till::errors::describe;
use crate::till::join;
use crate::till::money::{percent_to_ppm, ppm_to_percent};
use crate::till::shell::phone;
use crate::till::shop::{profile, shop_name};
use crate::till::state::till;
use crate::ui::{self, Holds, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::{Glyph, Tint};
use pos_domain::geo;
use pos_runtime::api;
use pos_runtime::api::setup_file::{self, SetupAnswerDto, SetupOfferDto, SetupShopDto};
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
/// A setup file knows the country and the taxes.
const WITH_A_FILE: [Step; 3] = [Step::Business, Step::Owner, Step::Review];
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
    /// Its field.
    named: ElementRef,
    /// What kind of shop it is; the checkout is laid out for it.
    kind: Signal<&'static str>,
    /// The shop's colour: everything is shown in it from then on. It is what suits the kind of shop
    /// until one is picked.
    colour: Signal<String>,
    picked: Signal<bool>,
    /// The shop starts with the usual categories of its kind.
    categories: Signal<bool>,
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
    /// What the chosen setup file brings, if there is one.
    file: Signal<Option<SetupShopDto>>,
}

fn trimmed(s: Signal<String>) -> String {
    s.with(|s| s.trim().to_owned())
}

impl Draft {
    /// Country, time zone and currency start as what follows from where the device is.
    fn new() -> Self {
        let (country, zone) = places::of_this_device();
        let there = geo::country(country);
        let currency = there.map_or("", |c| c.currency);
        // A computer that keeps the time of no country in particular says nothing about the shop.
        let zone = there
            .filter(|c| !c.zones.contains(&zone.as_str()))
            .and_then(|c| c.zones.first())
            .map_or(zone, |first| (*first).to_owned());
        let empty = || signal(String::new());
        Self {
            business: empty(),
            named: element_ref(),
            kind: signal("other"),
            colour: signal("blue".to_owned()),
            picked: signal(false),
            categories: signal(true),
            address: empty(),
            phone: empty(),
            email: empty(),
            currency: signal(currency.to_owned()),
            country: signal(country.to_owned()),
            timezone: signal(zone),
            prices_include_tax: signal(true),
            rates: signal(vec![Rate {
                id: 0,
                name: empty(),
                percent: empty(),
            }]),
            owner: empty(),
            pin: empty(),
            pin_again: empty(),
            file: signal(None),
        }
    }

    fn steps(self) -> &'static [Step] {
        if self.file.with(Option::is_some) {
            &WITH_A_FILE
        } else {
            &STEPS
        }
    }

    /// Where a step stands.
    fn at(self, step: Step) -> usize {
        self.steps().iter().position(|s| *s == step).unwrap_or_default()
    }

    /// The shop starts as the file says; its name and its owner are still typed.
    fn takes(self, shop: SetupShopDto) {
        batch(|| {
            if let Some(colour) = &shop.colour {
                brand::show(colour);
                self.colour.set(colour.clone());
                self.picked.set(true);
            }
            self.country.set(shop.country_code.clone());
            self.timezone.set(shop.timezone.clone());
            self.currency.set(shop.currency_code.clone());
            self.prices_include_tax.set(shop.prices_include_tax);
            self.file.set(Some(shop));
        });
    }

    /// What is still wrong with a step.
    fn check(self, step: Step) -> Option<String> {
        match step {
            Step::Business => trimmed(self.business)
                .is_empty()
                .then(|| t!("setup.enter_the_business_name"))
                .or_else(|| self.phone.with(|p| Holds::Phone.wrong(p)))
                .or_else(|| self.email.with(|e| Holds::Email.wrong(e))),
            Step::Region => {
                let none = |s: Signal<String>| s.with(String::is_empty);
                none(self.country)
                    .then(|| t!("setup.choose_the_country"))
                    .or_else(|| none(self.timezone).then(|| t!("setup.choose_the_time_zone")))
                    .or_else(|| none(self.currency).then(|| t!("setup.choose_the_currency")))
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
            .filter(|(name, percent)| !percent.is_empty() || !name.is_empty())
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
            from_setup_file: self.file.with(Option::is_some),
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
            country_code: trimmed(self.country),
            timezone: trimmed(self.timezone),
            currency_code: trimmed(self.currency),
            prices_include_tax: self.prices_include_tax.get(),
            location_name: "Main".into(),
            register_name: "Till 1".into(),
            shop_kind: Some(self.kind.get().to_owned()),
            colour: Some(self.colour.get()),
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

/// What the tax on sales is called in a country and what it is, where that is the same for most
/// goods.
fn usual_tax(country: &str) -> Option<(&'static str, &'static str)> {
    Some(match country {
        "LK" => ("VAT", "18"),
        "GB" => ("VAT", "20"),
        "AE" => ("VAT", "5"),
        "SA" => ("VAT", "15"),
        "ZA" => ("VAT", "15"),
        "KE" => ("VAT", "16"),
        "SG" => ("GST", "9"),
        "AU" => ("GST", "10"),
        "NZ" => ("GST", "15"),
        _ => return None,
    })
}

#[component]
pub fn Setup() -> impl IntoElement {
    let store = till();
    let draft = Draft::new();
    let step = signal(Step::Business);
    let problem = signal(None::<String>);
    let busy = signal(false);
    let forward = element_ref();
    // What a phone number looks like there.
    effect(move || draft.country.with(|c| ui::phones_of(c)));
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
    // These have no field to type in: Enter goes on, and creates the shop in the end.
    effect(move || {
        if matches!(step.get(), Step::Region | Step::Review) {
            forward.focus();
        }
    });

    let create = move || {
        let input = draft.input();
        let first: Vec<(String, Glyph)> = untracked(|| {
            let all = profile(draft.kind.get()).categories;
            let wanted = if draft.categories.get() && draft.file.with(Option::is_none) {
                all
            } else {
                &[]
            };
            wanted.iter().map(|(name, glyph)| (t!(*name), *glyph)).collect()
        });
        let pin = draft.pin.get_untracked();
        busy.set(true);
        store.start(async move {
            let answer = store
                .ask(move |s| async move {
                    let made = api::app::setup_create_workspace(&s, input).await?;
                    // A real, audited sign-in. If it fails, the sign-in screen is next anyway.
                    if let Err(e) = api::app::auth_login(&s, made.owner_user_id, pin).await {
                        tracing::warn!(code = e.code.as_str(), "sign-in after setup failed");
                        return Ok(());
                    }
                    for (name, glyph) in first {
                        let icon = Some(glyph);
                        let colour = Some(glyph.tint());
                        // The shop is there without them too.
                        if let Err(e) =
                            api::config::category_save(&s, None, name, None, icon, colour, None).await
                        {
                            tracing::warn!(code = e.code.as_str(), "a first category was not made");
                            break;
                        }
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
        match untracked(|| draft.steps().get(draft.at(now) + 1)) {
            Some(s) => step.set(*s),
            None => create(),
        }
    };
    let back = move || {
        batch(|| {
            problem.set(None);
            let before = untracked(|| {
                let at = draft.at(step.get()).checked_sub(1)?;
                draft.steps().get(at)
            });
            if let Some(s) = before {
                step.set(*s);
            }
        });
    };

    // How another shop is set up, from its file.
    let reading = signal(false);
    let choose_file = move || {
        if reading.get_untracked() || busy.get_untracked() {
            return;
        }
        batch(|| {
            problem.set(None);
            reading.set(true);
        });
        store.start(async move {
            let answer = store
                .ask(|s| async move { setup_file::shop_setup_open(&s).await })
                .await;
            let chosen = matches!(&answer, Ok(Some(offer)) if offer.shop.is_some());
            batch(|| {
                reading.set(false);
                match answer {
                    Ok(None) => {}
                    Ok(Some(SetupOfferDto { shop: Some(shop), .. })) => {
                        draft.takes(shop);
                        step.set(Step::Business);
                    }
                    Ok(Some(SetupOfferDto { answer, .. })) => problem.set(Some(not_used(answer))),
                    Err(e) => problem.set(Some(describe(&e))),
                }
            });
            if chosen {
                // The system's dialog gives the keyboard back to what had it, and that field is gone.
                next_frame().await;
                next_frame().await;
                draft.named.focus();
            }
        });
    };
    let without_file = move || {
        batch(|| {
            draft.file.set(None);
            step.set(Step::Business);
        });
        store.start(async move {
            let gone = store
                .ask(|s| async move { setup_file::shop_setup_forget(&s).await })
                .await;
            if let Err(e) = gone {
                tracing::warn!(code = e.code.as_str(), "the setup file is still held");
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
                                    )
                                    .child(
                                        ui::icon_button(
                                            Kind::Secondary,
                                            icons::FILE_TEXT,
                                            || t!("setup_file.start_from_it"),
                                            choose_file,
                                        )
                                        .flex_shrink(1.0),
                                    ),
                            )
                            .child(when(reading, || ui::muted(|| t!("setup_file.reading_it")))),
                    )
                    .child(dynamic(move || {
                        let shop = draft.file.get()?;
                        Some(untracked(|| brings(&shop, without_file)).into_element())
                    }))
                    .child(dynamic(move || {
                        // Another row of steps with a file.
                        draft.file.with(Option::is_some);
                        Some(untracked(|| steps(draft, step)).into_element())
                    }))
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
                                // With a file they are others, and the first one takes the keyboard.
                                draft.file.with(Option::is_some);
                                // Made anew: the first field of a step takes the keyboard as it appears.
                                Some(untracked(|| {
                                    ui::anew().child(fields(draft, now, next)).into_element()
                                }))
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
fn steps(draft: Draft, step: Signal<Step>) -> impl IntoElement {
    let all = draft.steps();
    let bars = ui::row()
        .gap_2()
        .accessible(true)
        .label(move || {
            SharedString::from(t!(
                "setup.step_n_of_m",
                n = draft.at(step.get()) + 1,
                m = all.len()
            ))
        })
        .children(all.iter().copied().map(move |s| {
            view()
                .flex_1()
                .gap_1()
                .child(
                    view()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(move || theme().border)
                        .style_when(
                            move || draft.at(s) <= draft.at(step.get()),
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

/// Why a file is not used, and what to do.
fn not_used(answer: SetupAnswerDto) -> String {
    match answer {
        SetupAnswerDto::NotOurs => t!(
            "setup_file.not_a_setup_file",
            save = t!("setup_file.save_this_setup")
        ),
        SetupAnswerDto::Newer => t!("setup_file.it_is_newer"),
        SetupAnswerDto::TooLarge => t!("setup_file.it_is_too_large"),
        SetupAnswerDto::Damaged | SetupAnswerDto::Ready => t!("setup_file.it_is_damaged"),
    }
}

/// What comes from the setup file, before anything is made.
fn brings(shop: &SetupShopDto, without: impl Fn() + 'static) -> impl IntoElement {
    // Only what there is any of.
    let counted = |name: fn() -> String, n: u32| (n > 0).then(|| ui::fact(name, n.to_string()));
    let kind = shop.shop_kind.clone().filter(|kind| kind != "other");
    ui::card()
        .p_4()
        .gap_3()
        .child(ui::marked(
            icons::FILE_TEXT,
            Tint::Green,
            ui::heading(|| t!("setup_file.from_the_file")).text_base(),
        ))
        .child(
            view()
                .children(
                    kind.map(|kind| ui::fact(|| t!("setup_file.kind_of_shop"), move || shop_name(&kind))),
                )
                .children(counted(|| t!("common.products"), shop.products))
                .children(counted(|| t!("setup_file.photos"), shop.photos))
                .children(counted(|| t!("common.categories"), shop.categories))
                .children(counted(|| t!("common.deals"), shop.deals)),
        )
        .child(ui::muted(|| t!("setup_file.the_rest_comes_too")))
        .child(ui::button(Kind::Ghost, || t!("setup_file.start_without_it"), without).self_start())
}

/// What the kind of shop usually sells, to start with.
fn first_categories(draft: Draft) -> impl IntoElement {
    let names = move || {
        profile(draft.kind.get())
            .categories
            .iter()
            .map(|(name, _)| t!(*name))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    ui::inset().px_4().py_2().gap_1().child(ui::toggle_row(
        || t!("shops.start_with_these_categories"),
        move || format!("{}\n{}", names(), t!("shops.start_with_these_categories_help")),
        move || draft.categories.get(),
        move |on| draft.categories.set(on),
    ))
}

/// What kind of shop it is, what it starts with and its colour; a setup file knows them.
fn kind_and_colour(draft: Draft) -> impl IntoElement {
    view()
        .gap_4()
        .child(
            view()
                .gap_2()
                .child(ui::strong(|| t!("setup.kind_of_shop")))
                .child(layout::shops(
                    move || draft.kind.get().to_owned(),
                    move |kind| {
                        draft.kind.set(kind);
                        if !draft.picked.get_untracked() {
                            let colour = profile(kind).colour;
                            brand::show(colour);
                            draft.colour.set(colour.to_owned());
                        }
                    },
                ))
                .child(when(
                    move || !profile(draft.kind.get()).categories.is_empty(),
                    move || first_categories(draft),
                )),
        )
        .child(
            view()
                .gap_2()
                .child(ui::strong(|| t!("branding.colour")))
                .child(ui::swatches(
                    move || draft.colour.get(),
                    move |colour| {
                        brand::show(colour);
                        draft.picked.set(true);
                        draft.colour.set(colour.to_owned());
                    },
                )),
        )
}

fn fields(draft: Draft, step: Step, next: impl Fn() + Copy + 'static) -> View {
    let side_by_side = || view().flex_row().flex_wrap().gap_3();
    let wide = |e: ui::Entry| e.show().flex_1().min_w(px(180.0));
    let body = view().gap_4();
    match step {
        Step::Business => body
            .child(
                ui::entry(|| t!("common.business_name"), Holds::Name(80), draft.business)
                    .example(|| t!("setup.eg_business"))
                    .first(true)
                    .held(&draft.named)
                    .go(next),
            )
            .child(when(
                move || draft.file.with(Option::is_none),
                move || kind_and_colour(draft),
            ))
            .child(ui::field(
                || t!("setup.address_printed_on_receipts_one_line"),
                ui::none,
                ui::none,
                ui::text_input(
                    || t!("setup.address_printed_on_receipts_one_line"),
                    Holds::Lines(4, 80),
                    draft.address,
                )
                .placeholder(|| t!("setup.eg_address"))
                .min_h(|| px(76.0)),
            ))
            .child(
                side_by_side()
                    .child(wide(
                        ui::entry(|| t!("setup.phone_optional"), Holds::Phone, draft.phone).go(next),
                    ))
                    .child(wide(
                        ui::entry(|| t!("setup.email_optional"), Holds::Email, draft.email).go(next),
                    )),
            ),
        Step::Region => {
            // The rest follows from the country, and can still be another.
            let moved = move |code: String| {
                batch(|| {
                    if let Some(c) = geo::country(&code) {
                        draft.currency.set(c.currency.to_owned());
                        if let Some(first) = c.zones.first() {
                            draft.timezone.set((*first).to_owned());
                        }
                    }
                    draft.country.set(code);
                });
            };
            body.child(ui::field(
                || t!("settings.country"),
                ui::none,
                ui::none,
                ui::choice_of(
                    || t!("settings.country"),
                    places::countries,
                    move || draft.country.get(),
                    moved,
                ),
            ))
            .child(
                side_by_side()
                    .child(
                        ui::field(
                            || t!("common.currency"),
                            ui::none,
                            ui::none,
                            ui::choice_of(
                                || t!("common.currency"),
                                places::currencies,
                                move || draft.currency.get(),
                                move |c| draft.currency.set(c),
                            ),
                        )
                        .flex_1()
                        .min_w(px(220.0)),
                    )
                    .child(
                        ui::field(
                            || t!("common.time_zone"),
                            ui::none,
                            ui::none,
                            ui::choice_of(
                                || t!("common.time_zone"),
                                move || draft.country.with(|c| places::zones(c)),
                                move || draft.timezone.get(),
                                move |z| draft.timezone.set(z),
                            ),
                        )
                        .flex_1()
                        .min_w(px(220.0)),
                    ),
            )
        }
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
            .child(dynamic(move || {
                // One press where nothing is typed yet.
                let (name, percent) = draft.country.with(|c| usual_tax(c))?;
                let first = draft.rates.with(|r| r.first().copied())?;
                let empty = first.percent.with(String::is_empty) && first.name.with(String::is_empty);
                empty.then(|| {
                    ui::icon_button(
                        Kind::Soft,
                        icons::PERCENT,
                        t!("setup.use_the_usual_rate", name = name, percent = percent),
                        move || {
                            batch(|| {
                                first.name.set(name.to_owned());
                                first.percent.set(percent.to_owned());
                            });
                        },
                    )
                    .self_start()
                    .into_element()
                })
            }))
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
                                ui::text_input(name_label, Holds::Name(80), name)
                                    .placeholder(|| t!("setup.eg_tax"))
                                    .on_submit(ui::entered(move |_| next())),
                            )
                            .flex_1(),
                        )
                        .child(
                            ui::field(
                                rate_label,
                                ui::none,
                                ui::none,
                                ui::text_input(rate_label, Holds::Percent, percent)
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
            .child(
                ui::entry(|| t!("setup.owners_name"), Holds::Person, draft.owner)
                    .example(|| t!("setup.eg_person"))
                    .first(true)
                    .go(next),
            )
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
            match draft.file.get() {
                Some(shop) => tax.extend(shop.tax_rates.iter().map(|r| match r.name.contains('%') {
                    // "VAT 18%" says it already.
                    true => r.name.clone(),
                    false => format!("{} {}%", r.name, ppm_to_percent(r.rate_ppm)),
                })),
                None => tax.extend(draft.typed_rates().into_iter().map(|(n, p)| format!("{n} {p}%"))),
            }
            body.child(line(|| t!("common.business"), trimmed(draft.business)))
                .child(line(
                    || t!("setup.region"),
                    [
                        places::country(&trimmed(draft.country)),
                        places::zone(&trimmed(draft.timezone)),
                        places::currency(&trimmed(draft.currency)),
                    ]
                    .join(" · "),
                ))
                .child(line(|| t!("common.tax"), tax.join(" · ")))
                .child(line(|| t!("common.owner"), trimmed(draft.owner)))
        }
    }
}
