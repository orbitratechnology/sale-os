//! `ReceiptDocument` v1 (E13-T02, RCP-001, ADR-014): what a receipt says, independent of
//! paper width or output (preview, ESC/POS, PDF). Built **only** from the sale snapshot and
//! the shop's receipt settings, so changing the catalogue later never changes a receipt.

use pos_domain::pricing::DiscountValue;
use pos_domain::sale::SaleSnapshot;
use pos_domain::settlement::TenderKind;
use pos_domain::{Money, NumberFormat};
use serde::{Deserialize, Serialize};

/// Bumped when the document's shape changes; stored with each receipt.
pub const CONTENT_VERSION: u32 = 1;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyKind {
    Original,
    /// RCP-007: every printed copy after the first says so.
    Reprint,
}

/// A sale receipt, a refund receipt for a return, or a cash session's Z summary.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    #[default]
    Sale,
    Return,
    CashSession,
    /// A VAT tax invoice for a registered buyer (D-02, Sri Lanka Gazette 2481/22).
    TaxInvoice,
    /// What a table owes, before it is paid (POS-025). It is no receipt and has no number.
    Bill,
}

impl DocumentKind {
    fn is_sale(&self) -> bool {
        *self == DocumentKind::Sale
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptDocument {
    pub version: u32,
    /// Omitted for sales, so sale documents are unchanged.
    #[serde(default, skip_serializing_if = "DocumentKind::is_sale")]
    pub kind: DocumentKind,
    /// For a return: the receipt of the original sale (RET-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_receipt: Option<String>,
    pub copy: CopyKind,
    /// Practice sale: printed with a mark that says so.
    pub sandbox: bool,
    pub header: Header,
    pub meta: Meta,
    pub currency_exponent: u8,
    pub lines: Vec<Line>,
    pub totals: Totals,
    pub tenders: Vec<TenderRow>,
    pub change: Money,
    pub footer: Vec<String>,
    /// Printed as a Code128 barcode where the printer can.
    pub barcode: String,
    /// The Z summary of a closed cash session (kind `cash_session` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<ZSection>,
    /// The tax invoice's own particulars (kind `tax_invoice` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_invoice: Option<TaxInvoiceSection>,
    /// Sold at wholesale prices.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wholesale: bool,
    /// The order's number to call out, its table, or that it is taken away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<pos_domain::sale::SaleOrder>,
}

/// "Table 4", "Garden 1".
pub(crate) fn table_words(table: &str) -> String {
    if pos_domain::order::is_numbered(table) {
        format!("Table {table}")
    } else {
        table.to_owned()
    }
}

impl ReceiptDocument {
    /// Where the order goes, in words: "Table 4", "Takeaway".
    pub(crate) fn order_place(&self) -> Option<String> {
        let o = self.order.as_ref()?;
        match &o.table {
            Some(table) => Some(table_words(table)),
            None => o.takeaway.then(|| "Takeaway".to_owned()),
        }
    }
}

/// Which of a product's two names a receipt gives.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Names {
    First,
    /// The first, and the second under it.
    #[default]
    Both,
    /// Only the second, where there is one.
    Second,
}

/// What a tax invoice states besides the shop's header (Gazette 2481/22, Annexure I). Amounts
/// are in the sale's currency to its minor units; lines and totals exclude VAT.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxInvoiceSection {
    /// The supplier's TIN as on the VAT registration certificate (9 digits).
    pub supplier_tin: String,
    pub purchaser_tin: String,
    pub purchaser_name: String,
    pub purchaser_address: Vec<String>,
    /// `MM/DD/YYYY`, as the gazette prescribes.
    pub invoice_date: String,
    pub supply_date: String,
    /// The till receipt of the sale it invoices.
    pub sale_receipt: String,
    pub lines: Vec<TaxInvoiceLine>,
    /// Total value of supply, excluding VAT.
    pub value_of_supply: Money,
    /// VAT charged, per rate (one row for a single rate).
    pub vat: Vec<TaxRow>,
    /// Total consideration including VAT.
    pub total: Money,
    /// Mode of payment (optional on the invoice; shown when known).
    pub payment: Vec<String>,
    /// Lines of the sale left off because they carry no VAT (exempt or outside its scope).
    pub omitted_lines: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxInvoiceLine {
    pub description: String,
    /// Display quantity with its unit, e.g. "2" or "1.5 kg".
    pub quantity: String,
    /// Unit price excluding VAT, after discounts (amount ÷ quantity).
    pub unit_price: Money,
    /// Amount excluding VAT.
    pub amount: Money,
}

/// What a Z summary adds: the session, its takings and the drawer count (E15-T02).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZSection {
    pub opened_local: String,
    pub opened_by: String,
    pub opening_float: Money,
    pub totals: pos_domain::cash::SessionTotals,
    pub expected: Money,
    pub counted: Money,
    pub variance: Money,
    pub note: Option<String>,
    /// The card machine and the bank's app beside the till; absent in summaries from before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Vec<pos_domain::cash::CheckedTotal>>,
}

impl ZSection {
    /// Each way to pay other than cash that was used, with what its machine said, if anyone looked.
    pub(crate) fn other_ways(&self) -> Vec<(TenderKind, Option<pos_domain::cash::CheckedTotal>)> {
        let Some(checked) = &self.checked else {
            return Vec::new();
        };
        let mut ways: Vec<TenderKind> = checked.iter().map(|c| c.kind).collect();
        for t in self.totals.tenders.iter().chain(&self.totals.refunds) {
            if !t.kind.is_cash() && !ways.contains(&t.kind) {
                ways.push(t.kind);
            }
        }
        ways.sort_by_key(|k| k.as_str());
        ways.into_iter()
            .map(|k| (k, checked.iter().find(|c| c.kind == k).copied()))
            .collect()
    }
}

/// Who opened and closed a session, in words, for its Z summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZContext {
    pub session_number: String,
    pub opened_local: String,
    pub opened_by: String,
    pub closed_local: String,
    pub currency_exponent: u8,
    pub sandbox: bool,
}

/// The Z summary of a closed session. `ctx.cashier_name` is who closed it.
pub fn z_summary(
    closed: &pos_domain::cash::ClosedSession,
    ctx: &ReceiptContext,
    z: &ZContext,
) -> ReceiptDocument {
    ReceiptDocument {
        version: CONTENT_VERSION,
        kind: DocumentKind::CashSession,
        original_receipt: None,
        copy: CopyKind::Original,
        sandbox: z.sandbox,
        header: Header {
            business_name: ctx.business_name.clone(),
            address_lines: ctx.address_lines.clone(),
            phone: ctx.phone.clone(),
            tax_registration_no: ctx.tax_registration_no.clone(),
            lines: Vec::new(),
        },
        meta: Meta {
            receipt_number: z.session_number.clone(),
            local_time: z.closed_local.clone(),
            register_name: ctx.register_name.clone(),
            register_code: ctx.register_code.clone(),
            cashier_name: ctx.cashier_name.clone(),
        },
        currency_exponent: z.currency_exponent,
        lines: Vec::new(),
        totals: Totals {
            subtotal: Money::ZERO,
            line_discounts: Money::ZERO,
            order_discount: Money::ZERO,
            order_discount_label: None,
            charges: Vec::new(),
            tax: Vec::new(),
            prices_include_tax: true,
            rounding: Money::ZERO,
            total: Money::ZERO,
        },
        tenders: Vec::new(),
        change: Money::ZERO,
        footer: Vec::new(),
        barcode: z.session_number.clone(),
        tax_invoice: None,
        z: Some(ZSection {
            opened_local: z.opened_local.clone(),
            opened_by: z.opened_by.clone(),
            opening_float: closed.opening_float,
            totals: closed.totals.clone(),
            expected: closed.expected,
            counted: closed.counted,
            variance: closed.variance,
            note: closed.note.clone(),
            checked: Some(closed.checked.clone()),
        }),
        wholesale: false,
        order: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub business_name: String,
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    pub tax_registration_no: Option<String>,
    /// Custom lines from the receipt settings (E13-T07).
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub receipt_number: String,
    /// In the business's time zone, `YYYY-MM-DD HH:MM`.
    pub local_time: String,
    pub register_name: String,
    pub register_code: String,
    pub cashier_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub name: String,
    pub variant_label: String,
    /// Display quantity, e.g. "2" or "0.25 kg".
    pub quantity: String,
    pub unit_price: Money,
    /// Before discounts.
    pub gross: Money,
    /// "10%" or "" for a fixed amount; `None` when there is no line discount.
    pub discount_label: Option<String>,
    pub discount: Money,
    pub price_overridden: bool,
    /// The name in the second language, printed under the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_name: Option<String>,
    /// The deals that gave the discount, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal: Option<String>,
    /// What was asked for with it: "no onion".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// It goes on the item above it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extra: bool,
}

impl Line {
    /// What its discount is called, if it has one.
    pub(crate) fn discount_name(&self) -> Option<String> {
        match (&self.deal, &self.discount_label) {
            (Some(deal), _) => Some(deal.clone()),
            (None, Some(label)) if label.is_empty() => Some("Discount".into()),
            (None, Some(label)) => Some(format!("Discount {label}")),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub subtotal: Money,
    pub line_discounts: Money,
    pub order_discount: Money,
    pub order_discount_label: Option<String>,
    /// The service charge and the levy, where there are any: after the discounts, before the tax.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charges: Vec<TaxRow>,
    pub tax: Vec<TaxRow>,
    pub prices_include_tax: bool,
    pub rounding: Money,
    pub total: Money,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxRow {
    pub name: String,
    pub amount: Money,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderRow {
    pub label: String,
    pub amount: Money,
    /// Cash handed over (cash only).
    pub received: Option<Money>,
    /// Card on a separate terminal, transfer, QR: recorded by the operator (PAY-003).
    pub external: bool,
    pub reference: Option<String>,
}

/// What the receipt needs besides the sale: the shop, the till, who served.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptContext {
    pub business_name: String,
    pub address_lines: Vec<String>,
    pub phone: Option<String>,
    pub tax_registration_no: Option<String>,
    pub header_lines: Vec<String>,
    pub footer_lines: Vec<String>,
    pub register_name: String,
    pub register_code: String,
    pub cashier_name: String,
    pub names: Names,
}

/// The rows a bill has for its charges.
pub fn charge_rows(
    charges: Option<&pos_domain::sale::SaleCharges>,
    currency: pos_domain::Currency,
) -> Vec<TaxRow> {
    let Some(c) = charges else { return Vec::new() };
    let rate = |r: pos_domain::RatePpm| percent_label(&pos_domain::pricing::DiscountValue::Percent(r));
    [
        (format!("Service charge {}", rate(c.service_rate)), c.service),
        (
            format!(
                "{} {}",
                pos_domain::sale::SaleCharges::levy_name(currency.code.as_str()),
                rate(c.levy_rate)
            ),
            c.levy,
        ),
    ]
    .into_iter()
    .filter(|(_, amount)| !amount.is_zero())
    .map(|(name, amount)| TaxRow { name, amount })
    .collect()
}

/// A tax invoice for a VAT-registered buyer, built from what the sale recorded. The number
/// is [`PENDING_NUMBER`] until the store allocates it (`meta.receiptNumber` and `barcode`).
pub fn tax_invoice(
    ctx: &ReceiptContext,
    meta: Meta,
    sandbox: bool,
    currency_exponent: u8,
    section: TaxInvoiceSection,
) -> ReceiptDocument {
    ReceiptDocument {
        version: CONTENT_VERSION,
        kind: DocumentKind::TaxInvoice,
        original_receipt: Some(section.sale_receipt.clone()),
        copy: CopyKind::Original,
        sandbox,
        header: Header {
            business_name: ctx.business_name.clone(),
            address_lines: ctx.address_lines.clone(),
            phone: ctx.phone.clone(),
            // Printed as "Supplier TIN" in the invoice's own block.
            tax_registration_no: None,
            lines: Vec::new(),
        },
        barcode: meta.receipt_number.clone(),
        meta,
        currency_exponent,
        lines: Vec::new(),
        totals: Totals {
            subtotal: section.value_of_supply,
            line_discounts: Money::ZERO,
            order_discount: Money::ZERO,
            order_discount_label: None,
            charges: Vec::new(),
            tax: section.vat.clone(),
            prices_include_tax: false,
            rounding: Money::ZERO,
            total: section.total,
        },
        tenders: Vec::new(),
        change: Money::ZERO,
        footer: Vec::new(),
        z: None,
        tax_invoice: Some(section),
        wholesale: false,
        order: None,
    }
}

/// The receipt number before the store allocates it (filled in inside the transaction).
pub const PENDING_NUMBER: &str = "";

/// The sale receipt, from the immutable snapshot only.
pub fn sale_receipt(
    sale: &SaleSnapshot,
    ctx: &ReceiptContext,
    receipt_number: &str,
    copy: CopyKind,
) -> ReceiptDocument {
    let lines = sale
        .lines
        .iter()
        .map(|l| Line {
            name: match (&l.other_name, ctx.names) {
                (Some(other), Names::Second) => other.clone(),
                _ => l.name.clone(),
            },
            other_name: l.other_name.clone().filter(|_| ctx.names == Names::Both),
            deal: l.deal.clone(),
            variant_label: l.variant_label.clone(),
            quantity: quantity(l.quantity, l.unit),
            unit_price: l.unit_price,
            gross: l.gross,
            discount_label: l.discount.as_ref().map(|d| percent_label(&d.value)),
            discount: l.line_discount,
            price_overridden: l.price_overridden,
            note: l.note.clone(),
            extra: l.extra_of.is_some(),
        })
        .collect();
    let tenders = sale
        .tenders
        .iter()
        .map(|t| TenderRow {
            label: tender_label(t.tender.kind).into(),
            amount: t.tender.amount,
            received: t.tender.received,
            external: !t.tender.kind.is_cash(),
            reference: t.tender.external_reference.clone(),
        })
        .collect();
    ReceiptDocument {
        version: CONTENT_VERSION,
        kind: DocumentKind::Sale,
        original_receipt: None,
        copy,
        sandbox: sale.mode == pos_domain::sale::SaleMode::Sandbox,
        header: Header {
            business_name: ctx.business_name.clone(),
            address_lines: ctx.address_lines.clone(),
            phone: ctx.phone.clone(),
            tax_registration_no: ctx.tax_registration_no.clone(),
            lines: ctx.header_lines.clone(),
        },
        meta: Meta {
            receipt_number: receipt_number.into(),
            local_time: pos_domain::time::local_date_time(sale.occurred_at, &sale.timezone)
                .unwrap_or_default(),
            register_name: ctx.register_name.clone(),
            register_code: ctx.register_code.clone(),
            cashier_name: ctx.cashier_name.clone(),
        },
        currency_exponent: sale.currency.exponent,
        lines,
        totals: Totals {
            subtotal: sale.subtotal,
            line_discounts: sale.line_discount_total,
            order_discount: sale.order_discount_total,
            order_discount_label: sale.order_discount.as_ref().map(|d| percent_label(&d.value)),
            charges: charge_rows(sale.charges.as_ref(), sale.currency),
            tax: sale
                .tax_breakdown
                .iter()
                .map(|t| TaxRow {
                    name: t.name.clone(),
                    amount: t.tax,
                })
                .collect(),
            prices_include_tax: sale.prices_include_tax,
            rounding: sale.rounding,
            total: sale.total,
        },
        tenders,
        change: sale.change,
        footer: ctx.footer_lines.clone(),
        barcode: receipt_number.into(),
        z: None,
        tax_invoice: None,
        wholesale: sale.wholesale,
        order: sale.order.clone(),
    }
}

/// What a table owes before it is paid: the receipt that `sale` would have, without a number,
/// payments or cash rounding, and saying what it is.
pub fn bill(sale: &SaleSnapshot, ctx: &ReceiptContext) -> ReceiptDocument {
    let receipt = sale_receipt(sale, ctx, PENDING_NUMBER, CopyKind::Original);
    ReceiptDocument {
        kind: DocumentKind::Bill,
        totals: Totals {
            rounding: Money::ZERO,
            total: Money::from_minor(sale.total.minor() - sale.rounding.minor()),
            ..receipt.totals.clone()
        },
        tenders: Vec::new(),
        change: Money::ZERO,
        barcode: String::new(),
        // "Return it with this receipt": it is none.
        footer: Vec::new(),
        ..receipt
    }
}

/// The refund receipt for a return (E13-T02), from the return snapshot only.
pub fn return_receipt(
    ret: &pos_domain::returns::ReturnSnapshot,
    ctx: &ReceiptContext,
    return_number: &str,
    sandbox: bool,
) -> ReceiptDocument {
    let lines = ret
        .lines
        .iter()
        .map(|l| Line {
            name: l.line.name.clone(),
            variant_label: l.line.variant_label.clone(),
            quantity: quantity(l.line.quantity, l.line.unit),
            unit_price: l.line.refund,
            gross: l.line.refund,
            discount_label: None,
            discount: Money::ZERO,
            price_overridden: false,
            other_name: None,
            deal: None,
            note: None,
            extra: false,
        })
        .collect();
    ReceiptDocument {
        version: CONTENT_VERSION,
        kind: DocumentKind::Return,
        original_receipt: Some(ret.original_receipt_number.clone()),
        copy: CopyKind::Original,
        sandbox,
        header: Header {
            business_name: ctx.business_name.clone(),
            address_lines: ctx.address_lines.clone(),
            phone: ctx.phone.clone(),
            tax_registration_no: ctx.tax_registration_no.clone(),
            lines: ctx.header_lines.clone(),
        },
        meta: Meta {
            receipt_number: return_number.into(),
            local_time: pos_domain::time::local_date_time(ret.occurred_at, &ret.timezone).unwrap_or_default(),
            register_name: ctx.register_name.clone(),
            register_code: ctx.register_code.clone(),
            cashier_name: ctx.cashier_name.clone(),
        },
        currency_exponent: ret.currency.exponent,
        lines,
        totals: Totals {
            // Like a sale with tax included: the lines add up to the subtotal; the tax
            // refunded is shown as included.
            subtotal: ret.total,
            line_discounts: Money::ZERO,
            order_discount: Money::ZERO,
            order_discount_label: None,
            charges: Vec::new(),
            tax: vec![TaxRow {
                name: "Tax refunded".into(),
                amount: ret.tax,
            }],
            prices_include_tax: true,
            rounding: ret.rounding,
            // What was paid back: rounded where it was all cash.
            total: Money::from_minor(ret.total.minor() + ret.rounding.minor()),
        },
        tenders: ret
            .refunds
            .iter()
            .map(|r| TenderRow {
                label: tender_label(r.tender.kind).into(),
                amount: r.tender.amount,
                received: None,
                external: !r.tender.kind.is_cash(),
                reference: r.tender.external_reference.clone(),
            })
            .collect(),
        change: Money::ZERO,
        footer: ctx.footer_lines.clone(),
        barcode: return_number.into(),
        z: None,
        tax_invoice: None,
        wholesale: false,
        order: None,
    }
}

impl ReceiptDocument {
    /// The same receipt marked as a reprint (RCP-007).
    pub fn as_reprint(&self) -> Self {
        Self {
            copy: CopyKind::Reprint,
            ..self.clone()
        }
    }
}

/// What a movement of cash is called, and whether it takes money out of the drawer.
pub(crate) fn movement_label(k: pos_domain::cash::MovementKind) -> (&'static str, bool) {
    use pos_domain::cash::MovementKind::{Drop, PaidIn, PaidOut};
    match k {
        Drop => ("Cash to the safe", true),
        PaidIn => ("Paid in", false),
        PaidOut => ("Paid out", true),
    }
}

pub(crate) fn tender_label(k: TenderKind) -> &'static str {
    match k {
        TenderKind::Cash => "Cash",
        TenderKind::CardExternal => "Card (external)",
        TenderKind::BankTransferExternal => "Bank transfer",
        TenderKind::QrExternal => "QR payment",
        TenderKind::OtherExternal => "Other payment",
    }
}

fn percent_label(v: &DiscountValue) -> String {
    match v {
        DiscountValue::Percent(r) => {
            let ppm = r.ppm();
            let whole = ppm / 10_000;
            let frac = ppm % 10_000;
            if frac == 0 {
                format!("{whole}%")
            } else {
                format!("{whole}.{}%", format!("{frac:04}").trim_end_matches('0'))
            }
        }
        DiscountValue::Fixed(_) => String::new(),
    }
}

pub(crate) fn quantity(q: pos_domain::Quantity, unit: pos_domain::catalog::Unit) -> String {
    let m = q.milli();
    let (whole, frac) = (m / 1000, (m % 1000).abs());
    let num = if frac == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", format!("{frac:03}").trim_end_matches('0'))
    };
    if unit.allows_fraction() {
        format!("{num} {}", unit.code())
    } else {
        num
    }
}

/// Money for receipts: plain digits with a dot (the receipt is not locale-formatted yet).
pub(crate) fn amount(m: Money, exponent: u8) -> String {
    pos_domain::Currency::new(
        pos_domain::CurrencyCode::new("XXX").expect("valid code"),
        exponent,
    )
    .map(|c| c.format(m, NumberFormat::EN_US))
    .unwrap_or_else(|_| m.minor().to_string())
}
