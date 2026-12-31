//! The receipt as lines of monospace text for a paper width (E13-T03/T05): 32 columns for
//! 58 mm paper, 48 for 80 mm (42 for Epson TM-T88 Font A, 56 or 64 with Font B). The
//! preview shows exactly these lines, and the printer encoder ([`crate::printer`]) prints
//! them, so what the cashier sees is what prints.

use crate::document::{
    CopyKind, DocumentKind, ReceiptDocument, TaxInvoiceSection, ZSection, amount, movement_label,
    tender_label,
};
use unicode_width::UnicodeWidthChar;

pub const COLUMNS_58MM: usize = 32;
pub const COLUMNS_80MM: usize = 48;

/// One rendered line and how to print it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    pub text: String,
    pub style: Style,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Style {
    Normal,
    Centered,
    Bold,
    /// Twice as wide and as high: a price on a label, a dish on a kitchen ticket. Laid out for half
    /// the columns.
    Large,
    /// The receipt number, centred. Printers that can print it as a CODE128 barcode (or a
    /// QR code) do; otherwise it prints as the centred text.
    Barcode,
    /// A QR code of the text, centred. A printer that draws nothing leaves it out.
    Qr,
}

pub fn render(doc: &ReceiptDocument, width: usize) -> Vec<TextLine> {
    let width = width.max(24);
    let mut out = Vec::new();
    let exp = doc.currency_exponent;
    let m = |v| amount(v, exp);
    let centered = |out: &mut Vec<TextLine>, s: &str| {
        for l in wrap(s, width) {
            out.push(TextLine {
                text: l,
                style: Style::Centered,
            });
        }
    };
    let plain = |out: &mut Vec<TextLine>, s: &str| {
        for l in wrap(s, width) {
            out.push(TextLine {
                text: l,
                style: Style::Normal,
            });
        }
    };
    let pair = |out: &mut Vec<TextLine>, left: &str, right: &str, style: Style| {
        out.push(TextLine {
            text: columns(left, right, width),
            style,
        });
    };
    let barcode = |out: &mut Vec<TextLine>, s: &str| {
        if text_columns(s) <= width {
            out.push(TextLine {
                text: s.to_owned(),
                style: Style::Barcode,
            });
        } else {
            // Wrapped over several lines it could not be one barcode.
            centered(out, s);
        }
    };
    let rule = |out: &mut Vec<TextLine>| {
        out.push(TextLine {
            text: "-".repeat(width),
            style: Style::Normal,
        })
    };

    centered(&mut out, &doc.header.business_name);
    for l in &doc.header.address_lines {
        centered(&mut out, l);
    }
    if let Some(p) = &doc.header.phone {
        centered(&mut out, &format!("Tel {p}"));
    }
    if let Some(t) = &doc.header.tax_registration_no {
        centered(&mut out, &format!("Tax no. {t}"));
    }
    for l in &doc.header.lines {
        centered(&mut out, l);
    }
    if let Some(ti) = &doc.tax_invoice {
        out.push(TextLine {
            text: "TAX INVOICE".into(),
            style: Style::Bold,
        });
        if doc.copy == CopyKind::Reprint {
            centered(&mut out, "*** COPY ***");
        }
        if doc.sandbox {
            centered(&mut out, "*** SANDBOX - PRACTICE ***");
        }
        rule(&mut out);
        render_tax_invoice(&mut out, doc, ti, width);
        rule(&mut out);
        centered(&mut out, &doc.barcode);
        for l in &mut out {
            if l.style == Style::Centered {
                l.text = center(&l.text, width);
            }
            if l.text == "TAX INVOICE" {
                l.text = center(&l.text, width);
            }
        }
        return out;
    }
    let refund = doc.kind == DocumentKind::Return;
    if refund {
        centered(&mut out, "*** REFUND ***");
    }
    if let Some(z) = &doc.z {
        centered(&mut out, "*** Z SUMMARY ***");
        if doc.copy == CopyKind::Reprint {
            centered(&mut out, "*** REPRINT ***");
        }
        if doc.sandbox {
            centered(&mut out, "*** SANDBOX - PRACTICE ***");
        }
        rule(&mut out);
        render_z(&mut out, doc, z, width);
        rule(&mut out);
        barcode(&mut out, &doc.barcode);
        for l in &mut out {
            if matches!(l.style, Style::Centered | Style::Barcode) {
                l.text = center(&l.text, width);
            }
        }
        return out;
    }
    if doc.copy == CopyKind::Reprint {
        centered(&mut out, "*** REPRINT ***");
    }
    if doc.sandbox {
        centered(&mut out, "*** SANDBOX - PRACTICE SALE ***");
    }
    rule(&mut out);
    let bill = doc.kind == DocumentKind::Bill;
    let title = if refund { "Return" } else { "Receipt" };
    if bill {
        pair(&mut out, "BILL", "Not a receipt", Style::Bold);
    } else {
        pair(
            &mut out,
            &format!("{title} {}", doc.meta.receipt_number),
            "",
            Style::Normal,
        );
    }
    if let Some(o) = &doc.original_receipt {
        pair(&mut out, &format!("Original receipt {o}"), "", Style::Normal);
    }
    pair(
        &mut out,
        &doc.meta.local_time,
        &doc.meta.register_code,
        Style::Normal,
    );
    plain(&mut out, &format!("Served by {}", doc.meta.cashier_name));
    if doc.wholesale {
        plain(&mut out, "Wholesale prices");
    }
    if let Some(place) = doc.order_place() {
        plain(&mut out, &place);
    }
    // The number that is called out.
    if let Some(n) = doc.order.as_ref().and_then(|o| o.number) {
        out.push(TextLine {
            text: center(&format!("Order {n}"), width / 2),
            style: Style::Large,
        });
    }
    rule(&mut out);

    for l in &doc.lines {
        let name = if l.variant_label.is_empty() {
            l.name.clone()
        } else {
            format!("{} {}", l.name, l.variant_label)
        };
        // What goes on an item stands under it.
        let under = if l.extra { "  " } else { "" };
        plain(
            &mut out,
            &format!("{under}{}{name}", if l.extra { "+ " } else { "" }),
        );
        if let Some(other) = &l.other_name {
            plain(&mut out, &format!("{under}  {other}"));
        }
        if let Some(note) = &l.note {
            plain(&mut out, &format!("{under}  > {note}"));
        }
        if refund {
            pair(
                &mut out,
                &format!("  {} returned", l.quantity),
                &format!("-{}", m(l.gross)),
                Style::Normal,
            );
            continue;
        }
        let each = format!(
            "{under}  {} x {}{}",
            l.quantity,
            m(l.unit_price),
            if l.price_overridden { " *" } else { "" }
        );
        pair(&mut out, &each, &m(l.gross), Style::Normal);
        if let Some(what) = l.discount_name() {
            pair(
                &mut out,
                &format!("  {what}"),
                &format!("-{}", m(l.discount)),
                Style::Normal,
            );
        }
    }
    rule(&mut out);
    pair(&mut out, "Subtotal", &m(doc.totals.subtotal), Style::Normal);
    if doc.totals.line_discounts.minor() != 0 {
        pair(
            &mut out,
            "Item discounts",
            &format!("-{}", m(doc.totals.line_discounts)),
            Style::Normal,
        );
    }
    if doc.totals.order_discount.minor() != 0 {
        let label = match doc.totals.order_discount_label.as_deref() {
            Some(l) if !l.is_empty() => format!("Order discount {l}"),
            _ => "Order discount".into(),
        };
        pair(
            &mut out,
            &label,
            &format!("-{}", m(doc.totals.order_discount)),
            Style::Normal,
        );
    }
    for c in &doc.totals.charges {
        pair(&mut out, &c.name, &m(c.amount), Style::Normal);
    }
    if !doc.totals.prices_include_tax {
        for t in &doc.totals.tax {
            pair(&mut out, &t.name, &m(t.amount), Style::Normal);
        }
    }
    if doc.totals.rounding.minor() != 0 {
        pair(&mut out, "Rounding", &m(doc.totals.rounding), Style::Normal);
    }
    pair(
        &mut out,
        if refund { "REFUND TOTAL" } else { "TOTAL" },
        &m(doc.totals.total),
        Style::Bold,
    );
    if doc.totals.prices_include_tax {
        for t in &doc.totals.tax {
            pair(
                &mut out,
                &format!("  incl. {}", t.name),
                &m(t.amount),
                Style::Normal,
            );
        }
    }
    rule(&mut out);
    for t in &doc.tenders {
        let label = if refund {
            format!("Refunded: {}", t.label)
        } else {
            t.label.clone()
        };
        pair(
            &mut out,
            &label,
            &m(t.received.unwrap_or(t.amount)),
            Style::Normal,
        );
        if t.external {
            plain(&mut out, "  Recorded by operator");
        }
        if let Some(r) = &t.reference {
            plain(&mut out, &format!("  Ref {r}"));
        }
    }
    if doc.change.minor() != 0 {
        pair(&mut out, "Change", &m(doc.change), Style::Bold);
    }
    if !doc.footer.is_empty() {
        rule(&mut out);
        for l in &doc.footer {
            centered(&mut out, l);
        }
    }
    if !bill {
        barcode(&mut out, &doc.barcode);
    }
    for l in &mut out {
        if matches!(l.style, Style::Centered | Style::Barcode) {
            l.text = center(&l.text, width);
        }
    }
    out
}

/// The body of a Z summary: the session, takings, payments, refunds and the drawer count.
fn render_z(out: &mut Vec<TextLine>, doc: &ReceiptDocument, z: &ZSection, width: usize) {
    let m = |v: pos_domain::Money| amount(v, doc.currency_exponent);
    let neg = |v: pos_domain::Money| {
        if v.minor() == 0 {
            m(v)
        } else {
            format!("-{}", m(v))
        }
    };
    let mut pair = |left: &str, right: &str, style: Style| {
        out.push(TextLine {
            text: columns(left, right, width),
            style,
        })
    };
    let t = &z.totals;
    pair(
        &format!("Session {}", doc.meta.receipt_number),
        &doc.meta.register_code,
        Style::Normal,
    );
    pair(&format!("Opened {}", z.opened_local), "", Style::Normal);
    pair(&format!("  by {}", z.opened_by), "", Style::Normal);
    pair(&format!("Closed {}", doc.meta.local_time), "", Style::Normal);
    pair(&format!("  by {}", doc.meta.cashier_name), "", Style::Normal);
    pair(&"-".repeat(width), "", Style::Normal);
    pair(
        &format!("Sales ({})", t.sales_count),
        &m(t.sales_total),
        Style::Normal,
    );
    pair("  incl. tax", &m(t.tax_total), Style::Normal);
    if t.discount_total.minor() != 0 {
        pair("  Discounts given", &neg(t.discount_total), Style::Normal);
    }
    if t.rounding_total.minor() != 0 {
        pair("  Cash rounding", &m(t.rounding_total), Style::Normal);
    }
    pair(
        &format!("Returns ({})", t.returns_count),
        &neg(t.refunds_total),
        Style::Normal,
    );
    pair("Payments taken", "", Style::Normal);
    if t.tenders.is_empty() {
        pair("  None", "", Style::Normal);
    }
    for k in &t.tenders {
        pair(
            &format!("  {} ({})", tender_label(k.kind), k.count),
            &m(k.amount),
            Style::Normal,
        );
    }
    if !t.refunds.is_empty() {
        pair("Refunds paid", "", Style::Normal);
        for k in &t.refunds {
            pair(
                &format!("  {} ({})", tender_label(k.kind), k.count),
                &neg(k.amount),
                Style::Normal,
            );
        }
    }
    pair(&"-".repeat(width), "", Style::Normal);
    let cash_in = t.cash_in().unwrap_or_default();
    let cash_out = t.cash_out().unwrap_or_default();
    pair("Opening float", &m(z.opening_float), Style::Normal);
    pair("+ Cash from sales", &m(cash_in), Style::Normal);
    pair("- Cash refunds", &neg(cash_out), Style::Normal);
    for moved in &t.movements {
        let (label, leaves) = movement_label(moved.kind);
        let name = format!("{} {label} ({})", if leaves { '-' } else { '+' }, moved.count);
        let value = if leaves {
            neg(moved.amount)
        } else {
            m(moved.amount)
        };
        pair(&name, &value, Style::Normal);
    }
    pair("EXPECTED CASH", &m(z.expected), Style::Bold);
    pair("COUNTED CASH", &m(z.counted), Style::Bold);
    let v = z.variance.minor();
    let (label, value) = match v.signum() {
        0 => ("VARIANCE", m(z.variance)),
        1 => ("VARIANCE (OVER)", format!("+{}", m(z.variance))),
        _ => ("VARIANCE (SHORT)", m(z.variance)),
    };
    pair(label, &value, Style::Bold);
    let ways = z.other_ways();
    if !ways.is_empty() {
        pair(&"-".repeat(width), "", Style::Normal);
        pair("Card machine and bank app", "", Style::Normal);
    }
    for (kind, checked) in ways {
        let name = format!("  {}", tender_label(kind));
        match checked {
            None => pair(&name, "not checked", Style::Normal),
            Some(c) => {
                pair(&name, &m(c.counted), Style::Normal);
                let off = c.variance().unwrap_or_default();
                if !off.is_zero() {
                    let (says, value) = off_by(off, &m);
                    pair(&format!("  {says}"), &value, Style::Bold);
                }
            }
        }
    }
    if let Some(n) = &z.note {
        for l in wrap(&format!("Note: {n}"), width) {
            pair(&l, "", Style::Normal);
        }
    }
}

/// How a total differs from what the till has, in words.
pub(crate) fn off_by(
    off: pos_domain::Money,
    m: &dyn Fn(pos_domain::Money) -> String,
) -> (&'static str, String) {
    if off.minor() > 0 {
        ("  more than the till", format!("+{}", m(off)))
    } else {
        ("  less than the till", m(off))
    }
}

/// The tax invoice's particulars in the gazette's order: supplier, purchaser, invoice, lines
/// (excluding VAT), totals, mode of payment.
fn render_tax_invoice(out: &mut Vec<TextLine>, doc: &ReceiptDocument, ti: &TaxInvoiceSection, width: usize) {
    let m = |v: pos_domain::Money| amount(v, doc.currency_exponent);
    let mut push = |text: String, style: Style| out.push(TextLine { text, style });
    let wrapped = |s: &str| wrap(s, width);
    push(format!("Supplier TIN: {}", ti.supplier_tin), Style::Bold);
    push("Purchaser".into(), Style::Normal);
    for l in wrapped(&ti.purchaser_name) {
        push(l, Style::Normal);
    }
    for a in &ti.purchaser_address {
        for l in wrapped(a) {
            push(l, Style::Normal);
        }
    }
    push(format!("Purchaser TIN: {}", ti.purchaser_tin), Style::Bold);
    push("-".repeat(width), Style::Normal);
    push(
        columns("Invoice no.", &doc.meta.receipt_number, width),
        Style::Normal,
    );
    push(columns("Date of invoice", &ti.invoice_date, width), Style::Normal);
    push(columns("Date of supply", &ti.supply_date, width), Style::Normal);
    push(columns("Receipt", &ti.sale_receipt, width), Style::Normal);
    push("-".repeat(width), Style::Normal);
    push(columns("Description", "Excl. VAT", width), Style::Bold);
    for l in &ti.lines {
        for d in wrapped(&l.description) {
            push(d, Style::Normal);
        }
        push(
            columns(
                &format!("  {} x {}", l.quantity, m(l.unit_price)),
                &m(l.amount),
                width,
            ),
            Style::Normal,
        );
    }
    push("-".repeat(width), Style::Normal);
    push(
        columns("Total value of supply", &m(ti.value_of_supply), width),
        Style::Normal,
    );
    for r in &ti.vat {
        push(columns(&r.name, &m(r.amount), width), Style::Normal);
    }
    push(columns("TOTAL INCL. VAT", &m(ti.total), width), Style::Bold);
    if !ti.payment.is_empty() {
        for l in wrapped(&format!("Mode of payment: {}", ti.payment.join(", "))) {
            push(l, Style::Normal);
        }
    }
    if ti.omitted_lines > 0 {
        let n = ti.omitted_lines;
        let s = if n == 1 { "item" } else { "items" };
        for l in wrapped(&format!("{n} {s} without VAT not on this invoice.")) {
            push(l, Style::Normal);
        }
    }
}

/// Columns a character takes on a receipt: 2 for wide (CJK) characters, 0 for combining
/// marks, otherwise 1. Printers and the monospace preview lay text out the same way.
///
/// Sinhala and Tamil letters also take 2: shaped in Noto Sans Sinhala or Tamil at the
/// receipt's font size, a letter with its vowel signs measures 1.2 to 2.0 monospace cells
/// (Unicode counts it as 1, and the signs as 0), so one column would squeeze the name.
pub fn char_columns(c: char) -> usize {
    match c.width().unwrap_or(0) {
        1 if is_sinhala_or_tamil(c) => 2,
        w => w,
    }
}

/// Sinhala (U+0D80–U+0DFF) or Tamil (U+0B80–U+0BFF).
pub fn is_sinhala_or_tamil(c: char) -> bool {
    matches!(c, '\u{0D80}'..='\u{0DFF}' | '\u{0B80}'..='\u{0BFF}')
}

/// Columns a string takes (see [`char_columns`]).
pub fn text_columns(s: &str) -> usize {
    s.chars().map(char_columns).sum()
}

/// The longest prefix of `s` that fits in `room` columns.
fn take_columns(s: &str, room: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += char_columns(c);
        if used > room {
            return &s[..i];
        }
    }
    s
}

/// Left text and right-aligned amount on one line; the left side is cut to fit.
pub(crate) fn columns(left: &str, right: &str, width: usize) -> String {
    let rlen = text_columns(right);
    let room = width.saturating_sub(rlen + if right.is_empty() { 0 } else { 1 });
    let left = take_columns(left, room);
    let pad = width.saturating_sub(text_columns(left) + rlen);
    format!("{left}{}{right}", " ".repeat(pad))
}

pub(crate) fn center(s: &str, width: usize) -> String {
    let len = text_columns(s);
    if len >= width {
        return s.to_owned();
    }
    format!("{}{s}", " ".repeat((width - len) / 2))
}

/// Word wrap keeping the leading indent on every line; words longer than the width are split.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let indent: String = s.chars().take_while(|c| *c == ' ').collect();
    let body = &s[indent.len()..];
    let room = width.saturating_sub(indent.len()).max(1);
    wrap_words(body, room)
        .into_iter()
        .map(|l| format!("{indent}{l}"))
        .collect()
}

pub(crate) fn wrap_words(s: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let mut word = word;
        while text_columns(word) > width {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            let mut head = take_columns(word, width);
            if head.is_empty() {
                // A single character wider than the line: it gets a line of its own.
                head = &word[..word.chars().next().map_or(word.len(), char::len_utf8)];
            }
            lines.push(head.to_owned());
            word = &word[head.len()..];
        }
        let need = text_columns(&cur) + usize::from(!cur.is_empty()) + text_columns(word);
        if need > width && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// The rendered lines as plain text, e.g. for a `.txt` capture or a golden file.
pub fn to_plain_text(lines: &[TextLine]) -> String {
    let mut s = String::new();
    for l in lines {
        s.push_str(l.text.trim_end());
        s.push('\n');
    }
    s
}

/// ESC/POS bytes for the rendered lines with the default options (ASCII, partial cut, the
/// receipt number as text): [`crate::printer::encode`] with
/// [`crate::printer::EncodeOptions::default`].
pub fn to_escpos(lines: &[TextLine]) -> Vec<u8> {
    crate::printer::encode(lines, &crate::printer::EncodeOptions::default())
}
