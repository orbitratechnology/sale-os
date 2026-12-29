//! The audit log (E15-T01), for the owner: everything recorded, newest first, by kind, person
//! and day. What an entry is about opens beside it; a product opens in the editor.

use super::record::{Record, Trail};
use super::records::paged;
use super::sales::people;
use super::state::{Return, Screen, role_name, till};
use super::{marks, money, words};
use crate::clock;
use crate::till::shell::Command;
use crate::ui::{self, Brief, Period, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::{Money, Quantity};
use pos_runtime::api;
use pos_runtime::dto::{AuditFilterDto, AuditRowDto};

#[derive(Debug, Clone, PartialEq, Default)]
struct Asked {
    group: String,
    person: String,
    period: Period,
}

/// Kinds of action by the start of their names.
fn groups() -> Vec<(String, String)> {
    [
        ("", t!("audit.everything")),
        ("auth.", t!("audit.sign_in_and_approvals")),
        ("staff.", t!("common.staff")),
        ("sale.", t!("common.sales")),
        ("tender.", t!("audit.external_payments")),
        ("cart.", t!("audit.discounts_price_changes_voids")),
        ("return.", t!("common.returns")),
        ("refund.", t!("common.refunds")),
        ("inventory.", t!("common.stock")),
        ("cash_session.", t!("common.cash_drawer")),
        ("receipt.", t!("audit.reprints")),
        ("print.", t!("audit.printing")),
        ("catalog.", t!("common.products")),
        ("report.", t!("audit.exports")),
        ("mode.", t!("audit.practice_live")),
        ("settings.", t!("common.settings")),
        ("device.", t!("settings.devices")),
        ("backup.", t!("settings.backups")),
        ("sync.", t!("common.cloud")),
    ]
    .into_iter()
    .map(|(id, name)| (id.to_owned(), name))
    .collect()
}

pub fn audit() -> impl IntoElement {
    let store = till();
    let e = untracked(|| store.workspace().currency_exponent);
    let asked: Asked = store.recall();
    let group = signal(asked.group);
    let person = signal(asked.person);
    let period = signal(asked.period);
    let now = computed(move || Asked {
        group: group.get(),
        person: person.get(),
        period: period.get(),
    });
    effect(move || store.remember(now.get()));
    let trail = Trail::new();
    let list = paged(
        store,
        move || {
            now.with(|a| {
                let (from, to) = a.period.texts();
                AuditFilterDto {
                    action: Some(a.group.clone()).filter(|g| !g.is_empty()),
                    user_id: a.person.parse().ok(),
                    from,
                    to,
                }
            })
        },
        |s, filter, before| async move {
            let page = api::report::audit_list(&s, filter, before, None).await?;
            Ok((page.rows, page.next))
        },
    );
    let crowded = move || trail.any() && window().width.0 < 1500.0;
    let page = ui::page(
        Command::Audit.mark(),
        || t!("common.audit_log"),
        view(),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .px(ui::edge)
                    .py_3()
                    .role(AccessibilityRole::Search)
                    .label(|| SharedString::from(t!("audit.filter_the_audit_log")))
                    .child(ui::filter(
                        || t!("common.what"),
                        groups,
                        move || group.get(),
                        move |g| group.set(g),
                    ))
                    .child(people(store, || t!("audit.who"), person))
                    .child(ui::period(
                        || t!("reports.dates"),
                        true,
                        move || period.get(),
                        move |p| period.set(p),
                    )),
            )
            .child(
                ui::table(
                    || t!("audit.audit_entries"),
                    list,
                    vec![
                        ui::column(
                            || t!("common.when"),
                            150.0,
                            |r: &AuditRowDto| r.local_time.clone(),
                        ),
                        ui::column(
                            || t!("common.what"),
                            270.0,
                            |r: &AuditRowDto| words::action(&r.action),
                        )
                        .marked(|r| marks::action(&r.action)),
                        ui::column(|| t!("audit.who"), 170.0, who).person(),
                        ui::column(|| t!("common.on"), 130.0, on),
                        ui::column(
                            || t!("audit.details"),
                            220.0,
                            move |r: &AuditRowDto| details(&r.metadata, e),
                        )
                        .grow()
                        .tone(|_| Tone::Neutral)
                        .only_when(move || !crowded()),
                    ],
                    |r| Brief {
                        mark: Some(marks::action(&r.action)),
                        title: words::action(&r.action),
                        detail: words::joined([r.local_time.clone(), who(r)]),
                        value: String::new(),
                        state: Some((Tone::Neutral, on(r))),
                    },
                )
                .empty(|| {
                    ui::empty(
                        icons::SHIELD_CHECK,
                        || t!("audit.nothing_recorded_for_these_filters"),
                        || t!("catalog.try_other_words_or_filters"),
                    )
                })
                .on_escape(move || store.back())
                .on_open(move |r| {
                    if r.entity_type == "product" {
                        if let Ok(id) = r.entity_id.parse() {
                            store.go(Screen::Editor {
                                product: Some(id),
                                barcode: None,
                                approval: None,
                                back: Return::Audit,
                            });
                        }
                    } else {
                        trail.show(
                            Record::of(&r.entity_type, &r.entity_id)
                                .unwrap_or_else(|| Record::Entry(std::rc::Rc::new(r.clone()))),
                        );
                    }
                })
                .show(),
            ),
    );
    trail.beside(store, page)
}

fn who(r: &AuditRowDto) -> String {
    words::joined([
        r.actor_name.clone().unwrap_or_else(|| t!("audit.system")),
        r.approver_name
            .as_ref()
            .map(|n| t!("common.approved_by_name", name = n))
            .unwrap_or_default(),
    ])
}

fn on(r: &AuditRowDto) -> String {
    r.entity_label
        .clone()
        .unwrap_or_else(|| words::subject(&r.entity_type))
}

/// The recorded details in a line: `Reason Damage · Lines 2`.
fn details(metadata: &str, exponent: u8) -> String {
    words::joined(
        facts(metadata, exponent)
            .into_iter()
            .map(|(name, value)| format!("{name} {value}")),
    )
}

/// What was recorded with an entry, named and written for people. What only programs use is left
/// out: ids, versions and the like stay in the record and in its export.
fn facts(metadata: &str, exponent: u8) -> Vec<(String, String)> {
    let Ok(serde_json::Value::Object(all)) = serde_json::from_str(metadata) else {
        return Vec::new();
    };
    all.iter()
        .filter(|(key, _)| {
            !key.ends_with("Id")
                && !key.ends_with("ersion")
                && !matches!(
                    key.as_str(),
                    "trigger"
                        | "session"
                        | "currency"
                        | "tables"
                        | "originalSale"
                        | "parkedBy"
                        | "requestedBy"
                        | "parent"
                )
        })
        .filter_map(|(key, value)| Some((label(key), plain(key, value, exponent)?)))
        .collect()
}

fn label(key: &str) -> String {
    match key {
        "lines" => t!("common.lines"),
        "totalMinor" => t!("common.total"),
        "amountMinor" => t!("audit.amount"),
        "beforeMinor" => t!("audit.total_before"),
        "afterMinor" => t!("audit.total_after"),
        "from" | "fromMinor" => t!("common.from"),
        "to" | "toMinor" => t!("common.to"),
        "effectivePpm" | "maxPpm" => t!("common.discount"),
        "ratePpm" => t!("settings.rate"),
        "openingFloatMinor" => t!("audit.opening_float"),
        "countedMinor" => t!("cash.counted"),
        "expectedMinor" => t!("cash.expected"),
        "varianceMinor" => t!("cash.variance"),
        "resultingMilli" => t!("audit.stock_after"),
        "reason" => t!("common.reason"),
        "name" | "displayName" => t!("common.name"),
        "label" => t!("audit.label"),
        "role" => t!("settings.role"),
        "tender" | "tenders" => t!("common.payment"),
        "receiptNumber" => t!("common.receipt"),
        "sales" => t!("common.sales"),
        "file" => t!("audit.file"),
        "rows" => t!("audit.rows"),
        "changed" => t!("audit.changed"),
        "repriced" => t!("audit.prices_updated"),
        "failedAttempts" => t!("audit.failed_attempts"),
        "lockedUntil" => t!("audit.locked_until"),
        other => spaced(other),
    }
}

/// `sessionNumber` as "Session number", for what has no words yet.
fn spaced(key: &str) -> String {
    let mut out = String::new();
    for c in key.chars() {
        match c {
            '_' => out.push(' '),
            c if out.is_empty() => out.extend(c.to_uppercase()),
            c if c.is_uppercase() => {
                out.push(' ');
                out.extend(c.to_lowercase());
            }
            c => out.push(c),
        }
    }
    out
}

/// `None` for what does not fit in a few words.
fn plain(key: &str, value: &serde_json::Value, exponent: u8) -> Option<String> {
    use serde_json::Value;
    let written = match value {
        Value::String(s) if s.is_empty() => return None,
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(true) => return Some(t!("audit.yes")),
        Value::Bool(false) => return Some(t!("audit.no")),
        Value::Array(parts) if !parts.is_empty() => {
            return parts
                .iter()
                .map(|v| plain(key, v, exponent))
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join(", "));
        }
        _ => return None,
    };
    Some(match key {
        _ if key.ends_with("Minor") => written
            .parse()
            .map_or(written, |n| money::amount(Money::from_minor(n), exponent)),
        _ if key.ends_with("Milli") => written
            .parse()
            .map_or(written, |n| money::quantity(Quantity::from_milli(n))),
        _ if key.ends_with("Ppm") => format!("{}%", money::ppm_to_percent(written.parse().ok()?)),
        "reason" => words::stored_reason(&written),
        "tender" | "tenders" => words::stored_tender(&written),
        "role" => written.parse().map_or(written, role_name),
        "lockedUntil" | "parkedAt" | "backupCreatedAt" => clock::moment(&written),
        _ => written,
    })
}

/// An entry about something that has no page of its own.
pub fn pane(trail: Trail, r: &AuditRowDto, exponent: u8) -> AnyElement {
    ui::pane(
        words::action(&r.action),
        trail.way_back(),
        move || trail.close(),
        view()
            .child(ui::fact(|| t!("common.when"), r.local_time.clone()))
            .child(ui::fact(|| t!("audit.who"), who(r)))
            .child(ui::fact(|| t!("common.on"), on(r)))
            .children(
                facts(&r.metadata, exponent)
                    .into_iter()
                    .map(|(name, value)| ui::fact(name, value)),
            ),
        view(),
    )
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::spaced;

    #[test]
    fn a_field_without_words_still_reads() {
        assert_eq!(spaced("sessionNumber"), "Session number");
        assert_eq!(spaced("reason_code"), "Reason code");
    }
}
