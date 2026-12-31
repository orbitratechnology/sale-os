//! What to order (INV-012) on paper: a list to take to the shelf, the wholesaler or the phone. On the
//! receipt printer, or as A4 pages.

// Page geometry is in points, as in `pdf`. No money is worked out here.
#![allow(clippy::disallowed_types)]

use crate::pdf::{A4, Align, BODY, FontId, LINE, Layout, MM, Pager, PdfError, draw, wrap_width};
use crate::text::{Style, TextLine, center, columns, wrap_words};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderList {
    pub shop: String,
    /// "For 2 weeks, from what sold in 4".
    pub about: String,
    /// The day it was made.
    pub date: String,
    pub lines: Vec<OrderLine>,
    /// "About 12,500.00", where the shop knows what things cost.
    pub cost: Option<String>,
}

/// Every quantity as it is to be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderLine {
    pub name: String,
    pub order: String,
    pub left: String,
    pub a_week: String,
    pub shelf: Option<String>,
    pub supplier: Option<String>,
}

const TITLE: &str = "To order";

/// Whose goods follow. Where nobody is known for any of them, nothing is said.
fn heading(supplier: &Option<String>, after_others: bool) -> Option<&str> {
    match supplier {
        Some(who) => Some(who),
        None => after_others.then_some("Supplier not known"),
    }
}

/// For the receipt printer, `width` characters wide, with a box to tick at every item.
pub fn lines(list: &OrderList, width: usize) -> Vec<TextLine> {
    let mut out = Vec::new();
    let mut put = |text: String, style: Style| out.push(TextLine { text, style });
    let half = width / 2;
    put(center(&TITLE.to_uppercase(), half), Style::Large);
    for l in wrap_words(&list.shop, width) {
        put(center(&l, width), Style::Normal);
    }
    put(center(&list.date, width), Style::Normal);
    for l in wrap_words(&list.about, width) {
        put(center(&l, width), Style::Normal);
    }
    let rule = "-".repeat(width);
    let mut from: Option<&Option<String>> = None;
    for l in &list.lines {
        if from != Some(&l.supplier) {
            put(rule.clone(), Style::Normal);
            if let Some(who) = heading(&l.supplier, from.is_some()) {
                for w in wrap_words(who, width) {
                    put(w, Style::Bold);
                }
            }
            from = Some(&l.supplier);
        }
        // "4 x", but "6 kg".
        let times = if l.order.ends_with(|c: char| c.is_ascii_digit()) {
            " x"
        } else {
            ""
        };
        let lead = format!("[ ] {}{times} ", l.order);
        let room = width.saturating_sub(lead.chars().count()).max(8);
        for (i, part) in wrap_words(&l.name, room).into_iter().enumerate() {
            let before = if i == 0 {
                lead.clone()
            } else {
                " ".repeat(lead.chars().count())
            };
            put(format!("{before}{part}"), Style::Bold);
        }
        put(
            columns(
                &format!("    left {}, a week {}", l.left, l.a_week),
                l.shelf.as_deref().unwrap_or_default(),
                width,
            ),
            Style::Normal,
        );
    }
    put(rule, Style::Normal);
    if let Some(cost) = &list.cost {
        put(cost.clone(), Style::Normal);
    }
    out
}

/// As A4 pages, by who the goods came from.
pub fn pdf(list: &OrderList) -> Result<Vec<u8>, PdfError> {
    draw(&layout(list), TITLE.into(), None)
}

fn layout(list: &OrderList) -> Layout {
    let mut p = Pager::a4(18.0 * MM);
    let (left, right) = (p.left, p.right);
    p.text(left, TITLE, FontId::SansBold, 16.0, Align::Left);
    p.text(right, &list.date, FontId::Sans, BODY, Align::Right);
    p.y += 16.0;
    p.text(left, &list.shop, FontId::Sans, BODY, Align::Left);
    p.y += LINE;
    p.text(left, &list.about, FontId::Sans, BODY, Align::Left);
    p.y += 2.0 * LINE;
    // From the left: a box to tick, how many, what; at the right what is left, a week, and where.
    let (many, name) = (left + 24.0 * MM, left + 30.0 * MM);
    let (stock, week) = (right - 48.0 * MM, right - 26.0 * MM);
    let name_w = stock - 18.0 * MM - name;
    let head = |p: &mut Pager| {
        p.text(many, "Order", FontId::SansBold, BODY, Align::Right);
        p.text(name, "Item", FontId::SansBold, BODY, Align::Left);
        p.text(stock, "Left", FontId::SansBold, BODY, Align::Right);
        p.text(week, "A week", FontId::SansBold, BODY, Align::Right);
        p.text(right, "Shelf", FontId::SansBold, BODY, Align::Right);
        p.y += 4.0;
        p.rule();
        p.y += LINE;
    };
    head(&mut p);
    let mut from: Option<&Option<String>> = None;
    for l in &list.lines {
        let rows = wrap_width(&l.name, FontId::Sans, BODY, name_w);
        let new = from != Some(&l.supplier);
        // Who it is from does not stand alone at the foot of a page.
        let who = heading(&l.supplier, from.is_some()).filter(|_| new);
        let above = if who.is_some() { 2.0 * LINE } else { 0.0 };
        if p.room(above + rows.len() as f32 * LINE + 4.0) {
            p.y += LINE;
            head(&mut p);
        }
        if new {
            if let Some(who) = who {
                if from.is_some() {
                    p.y += LINE / 2.0;
                }
                p.text(left, who, FontId::SansBold, BODY, Align::Left);
                p.y += LINE + 3.0;
            }
            from = Some(&l.supplier);
        }
        p.text(left, "\u{25a1}", FontId::Sans, BODY + 2.0, Align::Left);
        p.text(many, &l.order, FontId::SansBold, BODY, Align::Right);
        p.text(stock, &l.left, FontId::Sans, BODY, Align::Right);
        p.text(week, &l.a_week, FontId::Sans, BODY, Align::Right);
        if let Some(shelf) = &l.shelf {
            p.text(right, shelf, FontId::Sans, BODY, Align::Right);
        }
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                p.y += LINE;
            }
            p.text(name, row, FontId::Sans, BODY, Align::Left);
        }
        p.y += LINE + 3.0;
    }
    p.y -= LINE - 2.0;
    p.rule();
    p.y += LINE + 2.0;
    if let Some(cost) = &list.cost {
        p.room(LINE);
        p.text(name, cost, FontId::Sans, BODY, Align::Left);
    }
    Layout {
        page: A4,
        pages: p.pages,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{text_columns, to_plain_text};

    fn list(n: usize) -> OrderList {
        let line = |name: &str, order: &str, supplier: Option<&str>| OrderLine {
            name: name.into(),
            order: order.into(),
            left: "3".into(),
            a_week: "14".into(),
            shelf: Some("A2".into()),
            supplier: supplier.map(Into::into),
        };
        let mut lines = vec![
            line("Milk powder 400 g", "24", Some("Lanka Dairy Distributors")),
            line(
                "Coconut oil, cold pressed, in a glass bottle, 750 ml",
                "12",
                Some("Lanka Dairy Distributors"),
            ),
            line("සිංහල තේ 100 g", "6 kg", None),
        ];
        lines.extend((0..n).map(|i| line(&format!("Item {i}"), "1", None)));
        OrderList {
            shop: "Corner Shop".into(),
            about: "For 2 weeks, from what sold in 4".into(),
            date: "2026-12-31".into(),
            lines,
            cost: Some("About 12,500.00".into()),
        }
    }

    #[test]
    fn a_list_to_take_along() {
        assert_eq!(
            format!("\n{}", to_plain_text(&lines(&list(0), 32))),
            "
    TO ORDER
          Corner Shop
           2026-12-31
For 2 weeks, from what sold in 4
--------------------------------
Lanka Dairy Distributors
[ ] 24 x Milk powder 400 g
    left 3, a week 14         A2
[ ] 12 x Coconut oil, cold
         pressed, in a glass
         bottle, 750 ml
    left 3, a week 14         A2
--------------------------------
Supplier not known
[ ] 6 kg සිංහල තේ 100 g
    left 3, a week 14         A2
--------------------------------
About 12,500.00
"
        );
        for l in lines(&list(0), 48) {
            let room = if l.style == Style::Large { 24 } else { 48 };
            assert!(text_columns(&l.text) <= room, "{:?}", l.text);
        }
    }

    #[test]
    fn a_long_list_goes_on_the_next_page() {
        let pages = |n: usize| {
            let l = layout(&list(n));
            assert!(pdf(&list(n)).unwrap().starts_with(b"%PDF"));
            l.pages.len()
        };
        assert_eq!((pages(0), pages(100)), (1, 3));
    }
}
