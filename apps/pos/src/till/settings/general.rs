//! Settings that are one value each, as the runtime lists them. A switch or a choice is kept at
//! once; what is typed, when it is saved.

use super::{Desk, categories};
use crate::till::checkout::layout;
use crate::till::errors::describe;
use crate::till::money;
use crate::till::records::{self, Loaded};
use crate::till::state::{Till, till};
use crate::ui::{self, Holds, Kind, stack};
use chrono::NaiveDate;
use nsh_core::prelude::*;
use pos_domain::{ErrorCode, Money};
use pos_runtime::api::{app, config};
use pos_runtime::dto::{SettingDto, SettingKindDto};
use serde_json::{Value, json};

type All = Loaded<Vec<SettingDto>>;

/// Every setting of these groups of the runtime's.
pub(super) fn group(names: &'static [&'static str]) -> impl IntoElement {
    let desk = Desk::new();
    let all = records::load(
        desk.till,
        || (),
        |s, ()| async move { app::settings_get(&s).await },
    );
    all.show(move |settings| {
        stack(
            names
                .iter()
                .flat_map(|name| settings.iter().filter(move |s| s.group == **name))
                // It is picked from swatches, on a page of its own.
                .filter(|s| !matches!(s.kind, SettingKindDto::Colour))
                .map(|s| row(desk, all, s.clone())),
        )
    })
}

const ORDERS: &str = "orders.mode";

/// Tables, notes, extras and the kitchen; with it off, only the way to switch it on.
pub(super) fn orders() -> impl IntoElement {
    view().gap_3().child(some_of(|s| s.key == ORDERS)).child(when(
        move || till().reads(|p| p.orders),
        || some_of(|s| s.group == "Orders" && s.key != ORDERS),
    ))
}

fn some_of(which: fn(&SettingDto) -> bool) -> impl IntoElement {
    let desk = Desk::new();
    let all = records::load(
        desk.till,
        || (),
        |s, ()| async move { app::settings_get(&s).await },
    );
    all.show(move |settings| {
        stack(
            settings
                .iter()
                .filter(|s| which(s))
                .map(|s| row(desk, all, s.clone())),
        )
    })
}

/// One setting, for a page that shows it its own way.
pub(super) fn one_of(key: &'static str, show: impl Fn(One) -> AnyElement + 'static) -> impl IntoElement {
    let desk = Desk::new();
    let all = records::load(
        desk.till,
        || (),
        |s, ()| async move { app::settings_get(&s).await },
    );
    all.show(move |settings| {
        let setting = settings.iter().find(|s| s.key == key);
        view().children(setting.cloned().map(|setting| {
            let one = One {
                desk,
                all,
                now: signal(setting),
                problem: signal(None),
            };
            view().child(show(one)).child(complaint(one))
        }))
    })
}

/// What kind of shop it is. The runtime lists it with the others; here it is chosen by picture.
pub(super) fn kind_of_shop() -> impl IntoElement {
    one_of(SHOP_KIND, |one| {
        layout::shops(
            move || one.value().as_str().unwrap_or_default().to_owned(),
            move |kind| one.save(Value::from(kind), false),
        )
        .into_element()
    })
}

#[derive(Clone, Copy)]
pub(super) struct One {
    desk: Desk,
    all: All,
    now: Signal<SettingDto>,
    problem: Signal<Option<String>>,
}

impl One {
    pub(super) fn till(self) -> Till {
        self.desk.till
    }

    pub(super) fn value(self) -> Value {
        self.now.with(|s| s.value.clone())
    }

    pub(super) fn save(self, value: Value, said: bool) {
        let (key, version) = self.now.with_untracked(|s| (s.key.clone(), s.version));
        let key_of_charges = key.starts_with("charges.");
        let of_the_brand = key.starts_with("brand.") || key.starts_with("display.");
        self.desk.run(
            move |s| async move { app::settings_update(&s, key, value, version).await },
            move |answer| match answer {
                Ok(next) => {
                    batch(|| {
                        self.now.set(next);
                        self.problem.set(None);
                    });
                    // One rate can change what is planned for it, and the other way round.
                    if key_of_charges {
                        self.all.again();
                    }
                    self.desk.till.load_preferences();
                    if of_the_brand {
                        self.desk.till.read_brand();
                    }
                    if said {
                        self.desk.till.notices.done(t!("settings.saved"));
                    }
                }
                Err(e) if e.code == ErrorCode::ConflictVersion => {
                    self.desk
                        .till
                        .notices
                        .problem(t!("settings.someone_changed_this_meanwhile_the_current"));
                    self.all.again();
                }
                Err(e) => self.problem.set(Some(describe(&e))),
            },
        );
    }
}

fn row(desk: Desk, all: All, setting: SettingDto) -> AnyElement {
    let kind = setting.kind.clone();
    let key = setting.key.clone();
    let texts = says(&key);
    let (label, help) = (setting.label.clone(), setting.help.clone());
    let name = move || texts.map_or_else(|| label.clone(), |(name, _)| t!(name));
    let about = move || texts.map_or_else(|| help.clone(), |(_, help)| t!(help));
    let one = One {
        desk,
        all,
        now: signal(setting),
        problem: signal(None),
    };
    match kind {
        SettingKindDto::Bool => view()
            .px_5()
            .py_2()
            .child(ui::toggle_row(
                name,
                about,
                move || one.value().as_bool().unwrap_or(false),
                move |on| one.save(Value::from(on), false),
            ))
            .into_element(),
        SettingKindDto::Choice { options } => pick(one, name, about, move || options.clone()),
        SettingKindDto::Int { .. } if key == LOCK => pick(one, name, about, move || {
            // A time someone set elsewhere is offered too.
            let mut all: Vec<u64> = LOCKS.to_vec();
            all.extend(one.value().as_u64().filter(|s| !LOCKS.contains(s)));
            all.into_iter().map(Value::from).collect()
        }),
        SettingKindDto::Int { .. } if key == PACE => pick(one, name, about, move || {
            let mut all: Vec<u64> = PACES.to_vec();
            all.extend(one.value().as_u64().filter(|ms| !PACES.contains(ms)));
            all.into_iter().map(Value::from).collect()
        }),
        SettingKindDto::Lines { max_lines, max_chars } if key == SCALE_LABELS => {
            scale_labels(one, name, about, max_lines, max_chars)
        }
        SettingKindDto::Int { min, max } => typed(
            one,
            name,
            about,
            (Holds::Count(max.unsigned_abs()), String::new),
            |v| v.as_i64().map(|n| n.to_string()).unwrap_or_default(),
            move |typed| match typed.trim().parse::<i32>() {
                Ok(n) if (min..=max).contains(&n) => Ok(Value::from(n)),
                _ => Err(t!("settings.enter_a_whole_number_from_min", min = min, max = max)),
            },
        ),
        SettingKindDto::Ppm => typed(
            one,
            name,
            about,
            (Holds::Percent, || "%".to_owned()),
            |v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(money::ppm_to_percent)
                    .unwrap_or_default()
            },
            |typed| {
                money::percent_to_ppm(typed.trim().trim_end_matches('%'))
                    .map(Value::from)
                    .ok_or_else(|| t!("settings.enter_a_percentage_from_0_to"))
            },
        ),
        // It has a page part of its own.
        SettingKindDto::PaymentCode | SettingKindDto::Products | SettingKindDto::Colour => {
            view().into_element()
        }
        SettingKindDto::Category => category(one, name, about),
        SettingKindDto::RateChange => rate_from(one, name, about),
        SettingKindDto::Lines { max_lines, max_chars } => lines(one, name, about, max_lines, max_chars),
    }
}

const SHOP_KIND: &str = "business.kind";
const ROUNDING: &str = "cash.rounding_increment";
const LOCK: &str = "security.lock_timeout_secs";
const LOCKS: [u64; 8] = [0, 60, 120, 300, 600, 900, 1800, 3600];
const PACE: &str = "scanner.max_key_gap_ms";
/// Scanners with a cable, those without one, and very old ones.
const PACES: [u64; 3] = [35, 60, 100];
const SCALE_LABELS: &str = "scanner.variable_measure_rules";

/// What shop scales print, as the runtime reads it. The first digits of such a code are kept for
/// this all over the world.
const LABELS: [(&str, &[&str]); 5] = [
    ("none", &[]),
    ("weight", &["20-29 PPIIIIIVVVVVC weight 3"]),
    ("price", &["20-29 PPIIIIIVVVVVC price 2"]),
    (
        "both",
        &["20-24 PPIIIIIVVVVVC price 2", "25-29 PPIIIIIVVVVVC weight 3"],
    ),
    ("us", &["2 PIIIIIXVVVVC price 2"]),
];

/// What the labels of the shop's own scale say. Who has others writes the rule.
fn scale_labels(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
    most: u32,
    longest: u32,
) -> AnyElement {
    let now = computed(move || {
        let kept = one.value();
        LABELS
            .iter()
            .find(|(_, rules)| json!(rules) == kept)
            .map_or("own", |(id, _)| *id)
    });
    let by_hand = signal(now.get_untracked() == "own");
    let spoken = name.clone();
    view()
        .child(ui::setting(
            name.clone(),
            about,
            ui::choice(
                spoken,
                || {
                    [
                        ("none", t!("scales.prints_no_labels")),
                        ("weight", t!("scales.the_weight")),
                        ("price", t!("scales.the_price")),
                        ("both", t!("scales.price_or_weight")),
                        ("us", t!("scales.the_price_american")),
                        ("own", t!("scales.something_else")),
                    ]
                    .map(|(id, says)| (id.to_owned(), says))
                    .to_vec()
                },
                move || if by_hand.get() { "own" } else { now.get() }.to_owned(),
                move |id| {
                    by_hand.set(id == "own");
                    if let Some((_, rules)) = LABELS.iter().find(|(l, _)| *l == id) {
                        one.save(json!(rules), false);
                    }
                },
            )
            .w(px(260.0)),
        ))
        .child(when(by_hand, move || {
            lines(
                one,
                || t!("scales.how_the_code_is_made"),
                || t!("scales.one_line_for_each_kind"),
                most,
                longest,
            )
        }))
        .into_element()
}

pub(super) fn pick(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
    options: impl Fn() -> Vec<Value> + Clone + 'static,
) -> AnyElement {
    let (spoken, choices) = (name.clone(), options.clone());
    ui::setting(
        name,
        about,
        ui::choice(
            spoken,
            move || {
                let key = one.now.with(|s| s.key.clone());
                options()
                    .into_iter()
                    .map(|v| (v.to_string(), option(&key, &v)))
                    .collect()
            },
            move || one.value().to_string(),
            move |chosen| {
                let picked = choices()
                    .into_iter()
                    .map(|v| (v.to_string(), v))
                    .find(|(id, _)| *id == chosen);
                if let Some((_, value)) = picked {
                    one.save(value, false);
                }
            },
        )
        .w(px(220.0)),
    )
    .into_element()
}

/// One of the shop's categories, or none.
fn category(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
) -> AnyElement {
    let all = signal(Vec::new());
    spawn(async move {
        if let Ok(found) = one
            .desk
            .till
            .ask(|s| async move { config::categories_list(&s).await })
            .await
        {
            all.try_set(categories::named(&found));
        }
    });
    ui::setting(
        name.clone(),
        about,
        ui::choice(
            name,
            move || {
                std::iter::once((String::new(), t!("common.none")))
                    .chain(all.get().into_iter().map(|(id, name)| (id.to_string(), name)))
                    .collect()
            },
            move || one.value().as_str().unwrap_or_default().to_owned(),
            move |id| {
                one.save(
                    if id.is_empty() {
                        Value::Null
                    } else {
                        Value::from(id)
                    },
                    false,
                );
            },
        )
        .w(px(220.0)),
    )
    .into_element()
}

/// What an option is called.
fn option(key: &str, value: &Value) -> String {
    if key == LOCK {
        return match value.as_u64() {
            Some(0) => t!("settings.never"),
            Some(60) => t!("settings.after_1_minute"),
            Some(s) if s.is_multiple_of(60) => t!("settings.after_n_minutes", n = s / 60),
            _ => t!("settings.after_n_seconds", n = value),
        };
    }
    if key == PACE {
        return match value.as_u64() {
            Some(35) => t!("settings.pace_usual"),
            Some(60) => t!("settings.pace_wireless"),
            Some(100) => t!("settings.pace_slow"),
            _ => t!("settings.pace_own"),
        };
    }
    if key == ROUNDING {
        let step = Money::from_minor(value.as_i64().unwrap_or_default());
        return if step.is_zero() {
            t!("settings.no_rounding")
        } else {
            till().money(step)
        };
    }
    if key == ORDERS {
        return match value.as_str() {
            Some("on") => t!("common.on"),
            Some("off") => t!("common.off"),
            _ => t!("server.orders_auto"),
        };
    }
    let plain = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    match plain.as_str() {
        "ea" => t!("common.each_ea"),
        "kg" => t!("common.kilogram_kg"),
        "g" => t!("common.gram_g"),
        "l" => t!("common.litre_l"),
        "ml" => t!("common.millilitre_ml"),
        "m" => t!("common.metre_m"),
        "cm" => t!("common.centimetre_cm"),
        "box" => t!("common.box"),
        "pack" => t!("common.pack"),
        "first" => t!("settings.the_first_name"),
        "second" => t!("settings.the_second_name"),
        "both" => t!("settings.both_names"),
        "none" => t!("settings.nothing_a_short_pause_ends_the"),
        "products" => t!("branding.products_with_prices"),
        "pictures" => t!("branding.our_own_pictures"),
        "nothing" => t!("branding.only_logo_and_greeting"),
        "58" => t!("settings.58_mm_narrow"),
        "80" => t!("settings.80_mm_standard"),
        other => other.to_owned(),
    }
}

/// A value to type. Its save button is there once it differs from what is kept.
fn typed(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
    (holds, unit): (Holds, impl Fn() -> String + 'static),
    shown: impl Fn(&Value) -> String + Clone + 'static,
    read: impl Fn(&str) -> Result<Value, String> + Clone + 'static,
) -> AnyElement {
    let kept = {
        let shown = shown.clone();
        computed(move || shown(&one.value()))
    };
    let text = signal(kept.get_untracked());
    let save = move || {
        if text.get_untracked() == kept.get_untracked() {
            return;
        }
        match read(&text.get_untracked()) {
            Ok(value) => one.save(value, true),
            Err(why) => one.problem.set(Some(why)),
        }
    };
    let enter = save.clone();
    let spoken = name.clone();
    view()
        .child(ui::setting(
            name,
            about,
            ui::row()
                .gap_2()
                .child(when(move || text.get() != kept.get(), {
                    move || ui::button(Kind::Secondary, || t!("common.save"), save.clone())
                }))
                .child(
                    ui::text_input(spoken, holds, text)
                        .w(px(84.0))
                        .on_submit(ui::entered(move |_| enter())),
                )
                .child(ui::muted(unit)),
        ))
        .child(complaint(one))
        .into_element()
}

/// Another rate from a day on. Once its day has come it is the rate, and this is empty again.
fn rate_from(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
) -> AnyElement {
    let kept = computed(move || {
        let value = one.value();
        let rate = value.get("ppm").and_then(Value::as_u64);
        let day = value.get("from").and_then(Value::as_str);
        (
            rate.and_then(|n| u32::try_from(n).ok())
                .map(money::ppm_to_percent)
                .unwrap_or_default(),
            day.and_then(|d| d.parse::<NaiveDate>().ok()),
        )
    });
    let before = kept.get_untracked();
    let (percent, day) = (signal(before.0), signal(before.1));
    let save = move || {
        let typed = percent.get_untracked();
        let Some(ppm) = money::percent_to_ppm(typed.trim().trim_end_matches('%')) else {
            one.problem.set(Some(t!("settings.enter_a_percentage_from_0_to")));
            return;
        };
        let Some(from) = day.get_untracked() else {
            one.problem.set(Some(t!("settings.choose_the_day_it_begins")));
            return;
        };
        one.save(json!({ "ppm": ppm, "from": from.to_string() }), true);
    };
    let spoken = name.clone();
    view()
        .child(ui::setting(
            name,
            about,
            ui::row()
                .flex_wrap()
                .max_w(relative(1.0))
                .gap_2()
                .child(ui::text_input(spoken, Holds::Percent, percent).w(px(84.0)))
                .child(ui::muted(|| t!("settings.percent_from")))
                .child(view().w(px(170.0)).child(ui::day(
                    || t!("settings.the_day_it_begins"),
                    || t!("settings.choose_a_day"),
                    day,
                )))
                .child(when(
                    move || {
                        let typed = !percent.with(String::is_empty) || day.get().is_some();
                        typed && (percent.get(), day.get()) != kept.get()
                    },
                    move || ui::button(Kind::Secondary, || t!("common.save"), save),
                ))
                .child(when(
                    move || !one.value().is_null(),
                    move || {
                        ui::button(
                            Kind::Ghost,
                            || t!("common.remove"),
                            move || one.save(Value::Null, true),
                        )
                    },
                )),
        ))
        .child(complaint(one))
        .into_element()
}

fn complaint(one: One) -> impl IntoElement {
    dynamic(move || {
        one.problem.get().map(|p| {
            view()
                .px_5()
                .pb_3()
                .child(ui::toned(ui::Tone::Danger, p))
                .into_element()
        })
    })
}

pub(super) fn lines(
    one: One,
    name: impl Fn() -> String + Clone + 'static,
    about: impl Fn() -> String + 'static,
    most: u32,
    longest: u32,
) -> AnyElement {
    let kept = computed(move || {
        one.value()
            .as_array()
            .map(|a| a.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    });
    let text = signal(kept.get_untracked());
    let save = move || {
        let all: Vec<String> = text
            .get_untracked()
            .lines()
            .map(|l| l.trim_end().to_owned())
            .filter(|l| !l.is_empty())
            .collect();
        if all.len() > most as usize {
            one.problem.set(Some(t!("settings.at_most_n_lines", n = most)));
            return;
        }
        if all.iter().any(|l| l.chars().count() > longest as usize) {
            one.problem
                .set(Some(t!("settings.a_line_has_at_most_n", n = longest)));
            return;
        }
        text.set(all.join("\n"));
        one.save(Value::from(all), true);
    };
    let spoken = name.clone();
    view()
        .px_5()
        .py_3()
        .gap_2()
        .child(view().child(ui::strong(name)).child(ui::caption(about)))
        .child(
            ui::text_input(spoken, Holds::Lines(most as usize, longest as usize), text)
                .min_h(|| px(76.0))
                .items_start(),
        )
        .child(when(
            move || text.get() != kept.get(),
            move || {
                ui::row().gap_2().child(ui::spacer()).child(ui::button(
                    Kind::Secondary,
                    || t!("common.save"),
                    save,
                ))
            },
        ))
        .child(dynamic(move || {
            one.problem
                .get()
                .map(|p| ui::toned(ui::Tone::Danger, p).into_element())
        }))
        .into_element()
}

/// The runtime names its settings in English; these are its texts in the till's languages. One
/// it adds later shows in English until it is here.
fn says(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "inventory.allow_negative" => (
            "server.allow_selling_below_zero_stock",
            "server.on_sell_anyway_and_flag_the",
        ),
        "catalog.default_unit" => (
            "server.unit_for_new_products",
            "server.what_a_new_product_is_sold",
        ),
        "catalog.default_track_stock" => (
            "server.track_stock_for_new_products",
            "server.off_new_products_are_not_stock",
        ),
        "cash.require_session_for_sale" => (
            "server.sales_need_an_open_drawer",
            "server.in_live_mode_a_sale_or",
        ),
        "cash.blind_count" => (
            "server.count_without_seeing_what_should_be",
            "server.on_nobody_sees_the_expected_cash",
        ),
        "drawer.open_on_cash_sale" => (
            "server.open_the_drawer_after_a_cash",
            "server.sends_the_opening_pulse_through_the",
        ),
        "discount.cashier_max_ppm" => (
            "server.largest_discount_a_cashier_may_give",
            "server.above_this_a_cashier_needs_a",
        ),
        "returns.cashier_requires_approval" => (
            "server.cashier_returns_need_a_manager",
            "server.on_a_cashiers_return_asks_for",
        ),
        "payments.cashier_external_tender" => (
            "server.cashiers_may_record_card_and_other",
            "server.off_only_managers_and_owners_can",
        ),
        ORDERS => ("server.orders_use", "server.orders_mode_help"),
        "orders.tables" => ("orders.tables", "server.orders_tables_help"),
        "orders.notes" => ("server.orders_notes", "server.orders_notes_help"),
        "orders.extras_category" => ("orders.extras", "server.orders_extras_help"),
        "orders.send_when_paid" => (
            "server.orders_send_when_paid",
            "server.orders_send_when_paid_help",
        ),
        LOCK => (
            "settings.lock_the_till_when_nobody_uses",
            "settings.the_cart_is_kept_for_the",
        ),
        "receipt.paper_width_mm" => ("server.paper_width_mm", "server.58_mm_prints_32_characters_a"),
        "receipt.auto_print" => (
            "server.print_the_receipt_after_every_sale",
            "server.off_the_cashier_prints_when_asked",
        ),
        "receipt.header_lines" => ("server.extra_lines_at_the_top_of", "server.up_to_5_lines_e_g"),
        "receipt.footer_lines" => (
            "server.lines_at_the_bottom_of_receipts",
            "server.up_to_5_lines_e_g_the_returns",
        ),
        "display.greeting" => ("branding.greeting", "branding.greeting_help"),
        "display.idle" => (
            "branding.beside_the_greeting",
            "branding.beside_the_greeting_help",
        ),
        "scanner.variable_measure_rules" => (
            "server.scale_and_price_labels",
            "server.one_rule_per_line_prefixes_layout",
        ),
        "scanner.suffix" => (
            "server.key_the_scanner_sends_after_a",
            "server.match_the_scanners_setting_none_ends",
        ),
        "scanner.max_key_gap_ms" => (
            "server.fastest_typing_that_counts_as_a",
            "server.raise_it_for_slow_wireless_scanners",
        ),
        "scanner.error_sound" => (
            "server.beep_when_a_code_is_not",
            "server.a_short_low_tone_the_message",
        ),
        "payments.qr_code" => ("payments.the_shops_code", "payments.the_code_your_bank_gave_you"),
        "charges.service_ppm" => ("server.service_charge", "server.added_to_every_sale_after_the"),
        "charges.levy_ppm" => ("server.levy_on_turnover_sscl", "server.a_line_of_its_own_before"),
        "charges.service_change" => (
            "server.another_service_charge",
            "server.for_a_rate_that_was_announced",
        ),
        "charges.levy_change" => ("server.another_levy", "server.for_a_rate_that_was_announced"),
        "cash.rounding_increment" => ("server.round_cash_payments_to", "server.only_what_is_paid_all_in"),
        "discount.below_cost_needs_manager" => (
            "server.selling_below_cost_needs_a_manager",
            "server.for_a_discount_below_what_it_cost",
        ),
        "cart.ask_above_quantity" => (
            "server.ask_when_more_than_this_are_typed",
            "server.so_that_a_zero_too_many_is",
        ),
        "prices.wholesale_needs_manager" => (
            "server.wholesale_prices_need_a_manager",
            "server.off_cashiers_can_switch_a_sale",
        ),
        "receipt.names" => (
            "server.product_names_on_receipts",
            "server.for_products_that_have_a_second",
        ),
        "tax.registered" => ("settings.registered_for_vat", "server.off_sales_carry_no_tax_and"),
        _ => return None,
    })
}
