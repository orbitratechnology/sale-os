//! What was changed here and in the cloud at the same time (E18-T02, AT-07). The cloud kept its
//! version and this till uses its own until someone chooses, field by field, what to keep.
//! Nothing is overwritten silently, and selling never waits for this.

use super::errors::describe;
use super::money;
use super::records::{self, Loaded};
use super::state::{Screen, Till, till};
use super::words;
use crate::ui::{self, Holds, Kind, Tone, icons};
use nsh_base::radio_group;
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_runtime::api::sync;
use pos_runtime::api::sync::{ConflictDto, FieldChoiceDto, FieldDiffDto};
use serde_json::Value;

pub fn conflicts() -> impl IntoElement {
    let store = till();
    let all = records::load(
        store,
        || (),
        |s, ()| async move { sync::sync_conflicts_list(&s).await },
    );
    ui::page_under(
        || t!("sync.sync_conflicts"),
        || t!("common.settings"),
        move || {
            store.go(Screen::Settings {
                group: Some("cloud".into()),
            });
        },
        view(),
        ui::scroller().flex_1().child(
            view()
                .w_full()
                .max_w(px(760.0))
                .px(ui::edge)
                .py_4()
                .child(all.show(move |list: &Vec<ConflictDto>| {
                    if list.is_empty() {
                        return ui::empty(
                            icons::CLOUD,
                            || t!("sync.no_conflicts"),
                            || t!("sync.everything_changed_here_agrees_with_the"),
                        );
                    }
                    view()
                        .gap_4()
                        .child(ui::muted(|| t!("sync.changed_here_and_in_the_cloud")))
                        .children(list.iter().map(|c| conflict(store, all, c.clone())))
                })),
        ),
    )
}

/// Which side a field is kept from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    Here,
    Cloud,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Typed {
    Money,
    Text,
    Number,
}

#[derive(Clone, Copy)]
struct Field {
    diff: Stored<FieldDiffDto>,
    typed: Option<Typed>,
    keep: Signal<Keep>,
    other: Signal<String>,
}

fn is_money(field: &str) -> bool {
    ["price", "wholesalePrice", "cost"]
        .into_iter()
        .any(|f| field.strip_suffix(f).is_some_and(|at| at.ends_with('/')))
}

/// How another value would be typed; `None` for what can only come from one side.
fn typed(d: &FieldDiffDto) -> Option<Typed> {
    let whole_variant = d.field.starts_with("variants/") && d.field.matches('/').count() == 1;
    if is_money(&d.field) {
        return Some(Typed::Money);
    }
    // Something named by its id cannot be typed either.
    if matches!(d.field.as_str(), "pinHash" | "cardHash")
        || d.field.ends_with("/barcodes")
        || d.field.ends_with("Id")
        || whole_variant
    {
        return None;
    }
    match d.local {
        Value::Number(_) => Some(Typed::Number),
        Value::String(_) | Value::Null => Some(Typed::Text),
        _ => None,
    }
}

fn shown(field: &str, value: &Value, exponent: u8) -> String {
    match value {
        Value::Number(n) if is_money(field) => n.as_i64().map_or_else(
            || n.to_string(),
            |n| money::amount(Money::from_minor(n), exponent),
        ),
        Value::Null => t!("common.none_2"),
        Value::Array(a) if a.is_empty() => t!("common.none_2"),
        Value::Array(a) => a
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Bool(true) => t!("sync.yes"),
        Value::Bool(false) => t!("sync.no"),
        Value::String(s) if matches!(field, "pinHash" | "cardHash") && s == "changed" => t!("sync.changed"),
        Value::String(s) if matches!(field, "pinHash" | "cardHash") => {
            debug_assert_eq!(s, "unchanged");
            t!("sync.unchanged")
        }
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// A field in the till's language. A variant's options come after its field: `Price (Large)`.
fn field_name(d: &FieldDiffDto) -> String {
    let last = d.field.rsplit('/').next().unwrap_or_default();
    let base = if d.field.starts_with("variants/") && d.field.matches('/').count() == 1 {
        t!("sync.variant")
    } else {
        match last {
            "name" | "displayName" => t!("common.name"),
            "description" => t!("sync.description"),
            "categoryId" => t!("catalog.category"),
            "taxCategoryId" => t!("catalog.tax_category"),
            "icon" => t!("catalog.icon"),
            "colour" => t!("catalog.colour"),
            "quickSelect" => t!("sync.quick_select_button"),
            "archived" => t!("catalog.archived"),
            "retired" => t!("sync.retired"),
            "parentId" => t!("catalog.inside"),
            "sortOrder" => t!("sync.order"),
            "rate" => t!("settings.rate"),
            "effectiveFrom" => t!("common.from"),
            "effectiveTo" => t!("common.to"),
            "isDefault" => t!("sync.is_the_default"),
            "rateIds" => t!("settings.rates"),
            "value" => t!("sync.value"),
            "role" => t!("settings.role"),
            "active" => t!("sync.may_sign_in"),
            "mustChangePin" => t!("settings.new_pin_at_next_sign_in"),
            "pinHash" => t!("sync.pin"),
            "cardHash" => t!("settings.card"),
            "legalName" => t!("settings.legal_name"),
            "taxRegistrationNo" => t!("settings.tax_registration_number"),
            "address" => t!("settings.address"),
            "phone" => t!("settings.phone"),
            "email" => t!("settings.email"),
            "receiptPrefix" => t!("sync.receipt_prefix"),
            "sku" => t!("common.sku"),
            "price" => t!("common.price"),
            "wholesalePrice" => t!("catalog.wholesale_price"),
            "otherName" => t!("catalog.second_name"),
            "offer" => t!("deals.what_the_customer_gets"),
            "items" => t!("common.products"),
            "firstDay" => t!("common.from"),
            "lastDay" => t!("common.to"),
            "cost" => t!("catalog.cost"),
            "lowStockThreshold" => t!("common.low_at"),
            "trackStock" => t!("catalog.track_stock"),
            "barcodes" => t!("catalog.barcodes"),
            _ => return d.label.clone(),
        }
    };
    match d.label.find(" (") {
        Some(at) if d.field.starts_with("variants/") => format!("{base}{}", &d.label[at..]),
        _ => base,
    }
}

impl Field {
    /// What the runtime is told to keep.
    fn choice(self, exponent: u8) -> Result<FieldChoiceDto, String> {
        let field = self.diff.with(|d| d.field.clone());
        let raw = self.other.with_untracked(|o| o.trim().to_owned());
        let (keep, value) = match self.keep.get_untracked() {
            Keep::Here => ("local", None),
            Keep::Cloud => ("server", None),
            Keep::Other => (
                "custom",
                Some(match self.typed {
                    Some(Typed::Money) => money::typed_amount(&raw, exponent)
                        .map(|m| Value::from(m.minor()))
                        .ok_or_else(|| t!("sync.enter_an_amount_like_1_50"))?,
                    Some(Typed::Number) => raw
                        .parse::<i64>()
                        .map(Value::from)
                        .map_err(|_| t!("sync.enter_a_whole_number"))?,
                    _ => Value::String(raw),
                }),
            ),
        };
        Ok(FieldChoiceDto {
            field,
            keep: keep.into(),
            value,
        })
    }
}

fn conflict(store: Till, all: Loaded<Vec<ConflictDto>>, c: ConflictDto) -> AnyElement {
    let exponent = store.workspace().currency_exponent;
    let busy = signal(false);
    let problem = signal(None::<String>);
    let owner = Owner::current();
    let (title, kind) = (c.title.clone(), c.aggregate_type.clone());
    let resolve = {
        let (id, title) = (c.conflict_id.clone(), c.title.clone());
        move |choices: Vec<FieldChoiceDto>, codes: Option<&'static str>, said: String| {
            if busy.get_untracked() {
                return;
            }
            batch(|| {
                busy.set(true);
                problem.set(None);
            });
            let id = id.clone();
            let _ = &title;
            owner.run(|| {
                spawn(async move {
                    let answer = store
                        .ask(move |s| async move {
                            sync::sync_conflict_resolve(&s, id, choices, codes.map(str::to_owned)).await
                        })
                        .await;
                    busy.set(false);
                    match answer {
                        Ok(()) => {
                            store.notices.done(said);
                            all.again();
                        }
                        Err(e) => problem.set(Some(describe(&e))),
                    }
                });
            });
        }
    };
    let name = title.clone();
    ui::card()
        .role(AccessibilityRole::Group)
        .label(move || SharedString::from(t!("sync.conflict_title", title = name)))
        .p_4()
        .gap_4()
        .child(
            ui::row()
                .gap_2()
                .child(ui::strong(title.clone()).flex_shrink(1.0))
                .child(ui::badge(Tone::Neutral, move || words::subject(&kind))),
        )
        .child(if c.reason == "VERSION" {
            fields(c.fields, title, exponent, busy, problem, resolve).into_element()
        } else {
            codes(&c, busy, resolve).into_element()
        })
        .child(dynamic(move || {
            problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .into_element()
}

fn fields(
    all: Vec<FieldDiffDto>,
    title: String,
    exponent: u8,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    resolve: impl Fn(Vec<FieldChoiceDto>, Option<&'static str>, String) + 'static,
) -> impl IntoElement {
    let all: Vec<Field> = all
        .into_iter()
        .map(|d| Field {
            typed: typed(&d),
            diff: stored(d),
            keep: signal(Keep::Here),
            other: signal(String::new()),
        })
        .collect();
    let rows = all.clone();
    view()
        .gap_4()
        .children(rows.into_iter().map(move |f| field(f, exponent)))
        .child(
            ui::row().child(
                ui::button(
                    Kind::Primary,
                    || t!("sync.keep_these"),
                    move || {
                        let mut choices = Vec::with_capacity(all.len());
                        for f in &all {
                            match f.choice(exponent) {
                                Ok(c) => choices.push(c),
                                Err(why) => {
                                    let name = f.diff.with(|d| field_name(d));
                                    problem.set(Some(format!("{name}: {why}")));
                                    return;
                                }
                            }
                        }
                        resolve(
                            choices,
                            None,
                            t!("sync.title_resolved_it_is_being_sent", title = title),
                        );
                    },
                )
                .disabled(move || busy.get()),
            ),
        )
}

fn field(f: Field, exponent: u8) -> impl IntoElement {
    let side = move |which: Keep| {
        ui::option_card(
            move || match which {
                Keep::Here => t!("sync.here"),
                Keep::Cloud => t!("common.cloud"),
                Keep::Other => t!("common.other"),
            },
            move || {
                f.diff.with(|d| match which {
                    Keep::Here => shown(&d.field, &d.local, exponent),
                    Keep::Cloud => shown(&d.field, &d.server, exponent),
                    Keep::Other => t!("sync.type_it"),
                })
            },
            computed(move || f.keep.get() == which),
            move || f.keep.set(which),
        )
    };
    let name = move || f.diff.with(|d| field_name(d));
    view()
        .gap_1()
        .child(ui::strong(name))
        .child(
            radio_group()
                .accessibility_label(move || Some(SharedString::from(name())))
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(side(Keep::Here))
                .child(side(Keep::Cloud))
                .children(f.typed.map(|_| side(Keep::Other))),
        )
        .child(when(
            move || f.keep.get() == Keep::Other,
            move || {
                let label = move || t!("sync.new_field", field = name());
                let holds = match f.typed {
                    Some(Typed::Money) => till().amounts(),
                    Some(Typed::Number) => Holds::Quantity,
                    _ => Holds::Words(200),
                };
                let field = ui::text_input(label, holds, f.other).auto_focus(true);
                if holds.number() {
                    field.max_w(px(160.0))
                } else {
                    field
                }
            },
        ))
}

/// A barcode or SKU that another product has in the cloud: it can be on one of them.
fn codes(
    c: &ConflictDto,
    busy: Signal<bool>,
    resolve: impl Fn(Vec<FieldChoiceDto>, Option<&'static str>, String) + Clone + 'static,
) -> impl IntoElement {
    let taken = c.taken.join(", ");
    let sku = c.reason == "SKU_TAKEN";
    let held = c.held_by.clone().filter(|h| !h.is_empty());
    let title = c.title.clone();
    let act = move |mode: &'static str, label: &'static str| {
        let (resolve, taken, title, held) = (resolve.clone(), taken.clone(), title.clone(), held.clone());
        let named = title.clone();
        ui::button(
            Kind::Secondary,
            move || t!(label, title = named),
            move || {
                let other = held.clone().unwrap_or_else(|| t!("sync.the_other_product"));
                resolve(
                    Vec::new(),
                    Some(mode),
                    if mode == "move" {
                        t!(
                            "sync.title_now_has_codes",
                            title = title,
                            codes = taken,
                            other = other
                        )
                    } else {
                        t!("sync.codes_removed_from_title", title = title, codes = taken)
                    },
                );
            },
        )
        .disabled(move || busy.get())
    };
    let (taken, held) = (c.taken.join(", "), c.held_by.clone().filter(|h| !h.is_empty()));
    view()
        .gap_3()
        .child(ui::body(move || {
            let kind = if sku {
                t!("common.sku")
            } else {
                t!("common.barcode")
            };
            let other = held.clone().unwrap_or_else(|| t!("sync.another_product"));
            t!(
                "sync.kind_codes_also_belongs_to",
                kind = kind,
                codes = taken,
                other = other
            )
        }))
        .child(
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(act("remove", "sync.remove_from_title"))
                .child(act("move", "sync.move_to_title")),
        )
}
