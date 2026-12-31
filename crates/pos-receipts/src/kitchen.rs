//! Tickets for the kitchen and the bar (POS-024): what to make now, large enough to read from the
//! stove, and what is not wanted any more, before anything else.

use crate::document::{Names, quantity, table_words};
use crate::text::{Style, TextLine, center, columns, text_columns, wrap_words};
use pos_domain::catalog::Unit;
use pos_domain::order::{Change, Dish, DishExtra};
use serde::{Deserialize, Serialize};

/// One ticket for one printer, as it was when the order was sent. It is kept until it is on paper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KitchenTicket {
    /// The printer's name: "Kitchen", "Bar".
    pub station: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub takeaway: bool,
    /// Ordered while the till is in practice mode: nobody cooks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub practice: bool,
    /// The whole order once more, because a ticket was lost. Nothing is new on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
    /// In the shop's time zone, `YYYY-MM-DD HH:MM`.
    pub local_time: String,
    pub register_code: String,
    pub sent_by: String,
    pub changes: Vec<Change>,
}

fn called(name: &str, other: Option<&String>, label: &str, names: Names) -> (String, Option<String>) {
    let with = |n: &str| {
        if label.is_empty() {
            n.to_owned()
        } else {
            format!("{n} {label}")
        }
    };
    match (names, other) {
        (Names::Second, Some(other)) => (with(other), None),
        (Names::Both, Some(other)) => (with(name), Some(other.clone())),
        _ => (with(name), None),
    }
}

/// The ticket for a printer `width` characters wide.
pub fn ticket_lines(t: &KitchenTicket, names: Names, width: usize) -> Vec<TextLine> {
    let width = width.max(24);
    let half = width / 2;
    let mut out: Vec<TextLine> = Vec::new();
    let mut put = |text: String, style: Style| out.push(TextLine { text, style });
    put(columns(&t.station, &t.register_code, width), Style::Bold);
    let big = |s: &str| -> Vec<String> { wrap_words(s, half).iter().map(|l| center(l, half)).collect() };
    if t.takeaway {
        put(center("TAKEAWAY", half), Style::Large);
    }
    if let Some(table) = &t.table {
        for l in big(&table_words(table)) {
            put(l, Style::Large);
        }
    }
    if let Some(n) = t.number {
        put(center(&format!("Order {n}"), half), Style::Large);
    }
    for (on, says) in [
        (t.practice, "*** PRACTICE - DO NOT COOK ***"),
        (t.again, "*** SENT AGAIN - NOTHING NEW ***"),
    ] {
        for l in wrap_words(says, width).iter().filter(|_| on) {
            put(center(l, width), Style::Bold);
        }
    }
    // The time matters more than the day.
    let time = t.local_time.split(' ').nth(1).unwrap_or(&t.local_time);
    put(columns(&t.sent_by, time, width), Style::Normal);
    let rule = "-".repeat(width);
    for cancelled in [true, false] {
        let some: Vec<&Change> = t.changes.iter().filter(|c| c.cancelled == cancelled).collect();
        if some.is_empty() {
            continue;
        }
        put(rule.clone(), Style::Normal);
        if cancelled {
            put(center("CANCELLED", half), Style::Large);
        }
        for (i, c) in some.iter().enumerate() {
            if i > 0 {
                put(String::new(), Style::Normal);
            }
            dish(&c.dish, names, width, &mut put);
        }
    }
    put(rule, Style::Normal);
    out
}

fn dish(d: &Dish, names: Names, width: usize, put: &mut impl FnMut(String, Style)) {
    let half = width / 2;
    let many = if d.unit == Unit::Ea {
        quantity(d.quantity, Unit::Ea)
    } else {
        quantity(d.quantity, d.unit)
    };
    let (name, other) = called(&d.name, d.other_name.as_ref(), &d.label, names);
    // The number stands apart, and a long name goes on beside it.
    let lead = format!("{many} ");
    let hang = text_columns(&lead).min(half / 2);
    for (i, l) in wrap_words(&name, half - hang).into_iter().enumerate() {
        let before = if i == 0 { lead.clone() } else { " ".repeat(hang) };
        put(format!("{before}{l}"), Style::Large);
    }
    let mut under = |lead: &str, text: &str, style: Style| {
        let hang = text_columns(lead);
        for (i, l) in wrap_words(text, width - hang).into_iter().enumerate() {
            let before = if i == 0 { lead.to_owned() } else { " ".repeat(hang) };
            put(format!("{before}{l}"), style);
        }
    };
    if let Some(other) = other {
        under("    ", &other, Style::Bold);
    }
    for x in &d.extras {
        let DishExtra {
            name,
            other_name,
            label,
            each,
        } = x;
        let (name, other) = called(name, other_name.as_ref(), label, names);
        let many = if each.milli() == 1000 {
            String::new()
        } else {
            format!("{} x ", quantity(*each, Unit::Ea))
        };
        let other = other.map(|o| format!(" / {o}")).unwrap_or_default();
        under("  + ", &format!("{many}{name}{other}"), Style::Bold);
    }
    if let Some(note) = &d.note {
        under("  > ", note, Style::Bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::to_plain_text;
    use pos_domain::{CartLineId, ProductId, Quantity, UuidV7Generator};

    fn made(name: &str, n: i64, note: Option<&str>, extras: &[(&str, i64)]) -> Dish {
        Dish {
            line: CartLineId::generate(&UuidV7Generator),
            product: ProductId::generate(&UuidV7Generator),
            name: name.into(),
            other_name: Some("කොත්තු".into()),
            label: String::new(),
            unit: Unit::Ea,
            quantity: Quantity::from_milli(n * 1000),
            note: note.map(Into::into),
            extras: extras
                .iter()
                .map(|(name, each)| DishExtra {
                    name: (*name).into(),
                    other_name: None,
                    label: String::new(),
                    each: Quantity::from_milli(each * 1000),
                })
                .collect(),
        }
    }

    fn ticket() -> KitchenTicket {
        let change = |cancelled, dish| Change { cancelled, dish };
        KitchenTicket {
            station: "Kitchen".into(),
            number: Some(27),
            table: Some("Garden 4".into()),
            takeaway: false,
            practice: false,
            again: false,
            local_time: "2026-12-31 18:42".into(),
            register_code: "R01".into(),
            sent_by: "Kamala".into(),
            changes: vec![
                change(
                    false,
                    made(
                        "Chicken kottu, large, with extra gravy",
                        2,
                        Some("no onion, less oil, sauce apart please"),
                        &[],
                    ),
                ),
                change(true, made("Fried rice", 1, None, &[])),
                change(
                    false,
                    made("Burger", 12, None, &[("Extra cheese", 1), ("Fried egg", 2)]),
                ),
            ],
        }
    }

    #[test]
    fn a_ticket_reads_from_the_stove() {
        let lines = ticket_lines(&ticket(), Names::First, 32);
        assert_eq!(
            to_plain_text(&lines),
            "\
Kitchen                      R01
    Garden 4
    Order 27
Kamala                     18:42
--------------------------------
   CANCELLED
1 Fried rice
--------------------------------
2 Chicken kottu,
  large, with
  extra gravy
  > no onion, less oil, sauce
    apart please

12 Burger
  + Extra cheese
  + 2 x Fried egg
--------------------------------
"
        );
    }

    #[test]
    fn every_line_fits_every_paper() {
        for width in [24, 32, 42, 48] {
            for names in [Names::First, Names::Both, Names::Second] {
                let t = KitchenTicket {
                    takeaway: true,
                    practice: true,
                    again: true,
                    ..ticket()
                };
                for l in ticket_lines(&t, names, width) {
                    let room = if l.style == Style::Large { width / 2 } else { width };
                    assert!(text_columns(&l.text) <= room, "{width}: {:?}", l.text);
                }
            }
        }
    }

    #[test]
    fn a_kitchen_reads_its_own_language() {
        let says = |names| to_plain_text(&ticket_lines(&ticket(), names, 48));
        assert!(!says(Names::First).contains("කොත්තු"));
        assert!(says(Names::Both).contains("12 Burger\n    කොත්තු\n"));
        assert!(says(Names::Second).contains("12 කොත්තු\n") && !says(Names::Second).contains("Burger"));
    }
}
