//! The VAT of some days for the shop's return (REP-009): sold and brought back by rate, and the tax
//! invoices with their buyers' numbers. It adds up what the receipts say.

use super::{nothing, off, scope};
use crate::till::records::Loaded;
use crate::till::{money, words};
use crate::ui::{self, Brief, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::catalog::Tint;
use pos_runtime::dto::{TaxInvoiceRowDto, VatReportDto, VatRowDto};

/// So many tax invoices show; the file has all.
const SHOWN: usize = 100;

pub(super) fn vat(report: Loaded<VatReportDto>) -> AnyElement {
    report
        .show(|r| {
            let e = r.currency_exponent;
            let page = view().gap_6().children(
                (!r.registered).then(|| ui::toned(Tone::Warning, t!("reports.the_shop_is_not_registered"))),
            );
            if r.rows.is_empty() && r.untaxed.is_zero() && r.invoices.is_empty() {
                return page
                    .child(nothing(t!("reports.no_sales_in_this_period")))
                    .child(scope(&r.scope));
            }
            page.child(
                ui::row()
                    .flex_wrap()
                    .items_stretch()
                    .gap_3()
                    .child(ui::headline(
                        ui::Mark::Icon(icons::LANDMARK, Tint::Teal),
                        t!("reports.vat_on_what_you_sold"),
                        money::amount(r.total.net_tax, e),
                        t!("reports.refunds_are_taken_off"),
                    ))
                    .child(ui::headline(
                        ui::Mark::Icon(icons::CHART_COLUMN, Tint::Blue),
                        t!("reports.sales_with_vat"),
                        money::amount(r.total.net_taxable, e),
                        t!("reports.without_the_vat_itself"),
                    ))
                    .child(ui::headline(
                        ui::Mark::Icon(icons::PERCENT, Tint::Violet),
                        t!("reports.sales_without_vat"),
                        money::amount(r.untaxed, e),
                        String::new(),
                    )),
            )
            .children((!r.rows.is_empty()).then(|| rates(r)))
            .child(invoices(r))
            .child(ui::muted(|| t!("reports.vat_on_purchases_is_not_here")))
            .child(scope(&r.scope))
        })
        .into_element()
}

fn rates(r: &VatReportDto) -> View {
    let e = r.currency_exponent;
    let amount = move |of: fn(&VatRowDto) -> Money| move |v: &VatRowDto| money::amount(of(v), e);
    let rate = |v: &VatRowDto| {
        if v.name.is_empty() {
            String::new()
        } else {
            format!("{}%", money::ppm_to_percent(v.rate_ppm))
        }
    };
    let name = |v: &VatRowDto| {
        if v.name.is_empty() {
            t!("common.total")
        } else {
            v.name.clone()
        }
    };
    let mut rows = r.rows.clone();
    let several = rows.len() > 1;
    if several {
        rows.push(r.total.clone());
    }
    ui::part(
        || t!("reports.by_rate"),
        ui::short_table(
            || t!("reports.by_rate"),
            rows,
            vec![
                ui::column(|| t!("common.tax"), 130.0, name).grow(),
                ui::column(|| t!("reports.rate"), 84.0, rate).figures(),
                ui::column(|| t!("reports.sales_excl_vat"), 160.0, amount(|v| v.taxable)).figures(),
                ui::column(|| "VAT".into(), 120.0, amount(|v| v.tax)).figures(),
                ui::column(
                    || t!("reports.refunds_incl_vat"),
                    165.0,
                    move |v: &VatRowDto| off(v.refunded, e),
                )
                .figures(),
                ui::column(|| t!("reports.net_excl_vat"), 150.0, amount(|v| v.net_taxable)).figures(),
                ui::column(|| t!("reports.net_vat"), 120.0, amount(|v| v.net_tax)).figures(),
            ],
            move |v| Brief {
                mark: None,
                title: words::joined([name(v), rate(v)]),
                detail: words::joined([
                    format!("{} {}", t!("reports.sales_excl_vat"), money::amount(v.taxable, e)),
                    format!("{} {}", t!("common.refunds"), off(v.refunded, e)),
                ]),
                value: money::amount(v.net_tax, e),
                state: None,
            },
            several,
        ),
    )
}

fn invoices(r: &VatReportDto) -> View {
    let e = r.currency_exponent;
    let all = r.invoices.len();
    let owed = move |i: &TaxInvoiceRowDto| {
        if i.refunded_vat.is_zero() {
            String::new()
        } else {
            t!(
                "reports.vat_went_back_on_it",
                amount = money::amount(i.refunded_vat, e)
            )
        }
    };
    let content = if all == 0 {
        ui::muted(|| t!("reports.no_tax_invoices_in_this_period")).into_element()
    } else {
        view()
            .gap_2()
            .child(ui::short_table(
                || t!("reports.tax_invoices"),
                r.invoices.iter().take(SHOWN).cloned().collect(),
                vec![
                    ui::column(
                        || t!("reports.day"),
                        100.0,
                        |i: &TaxInvoiceRowDto| i.issued_on.clone(),
                    ),
                    ui::column(
                        || t!("reports.number"),
                        150.0,
                        |i: &TaxInvoiceRowDto| i.number.clone(),
                    ),
                    ui::column(
                        || t!("reports.buyer"),
                        150.0,
                        |i: &TaxInvoiceRowDto| i.purchaser_name.clone(),
                    )
                    .grow()
                    .leads(),
                    ui::column(
                        || "TIN".into(),
                        100.0,
                        |i: &TaxInvoiceRowDto| i.purchaser_tin.clone(),
                    ),
                    ui::column(
                        || t!("reports.value_excl_vat"),
                        160.0,
                        move |i: &TaxInvoiceRowDto| money::amount(i.value, e),
                    )
                    .figures(),
                    ui::column(
                        || "VAT".into(),
                        110.0,
                        move |i: &TaxInvoiceRowDto| money::amount(i.vat, e),
                    )
                    .figures(),
                    ui::column(
                        || t!("reports.vat_refunded"),
                        120.0,
                        move |i: &TaxInvoiceRowDto| {
                            Some(i.refunded_vat)
                                .filter(|v| !v.is_zero())
                                .map(|v| off(v, e))
                                .unwrap_or_default()
                        },
                    )
                    .figures(),
                ],
                move |i| Brief {
                    mark: None,
                    title: i.purchaser_name.clone(),
                    detail: words::joined([
                        i.number.clone(),
                        format!("TIN {}", i.purchaser_tin),
                        i.issued_on.clone(),
                        owed(i),
                    ]),
                    value: money::amount(i.vat, e),
                    state: None,
                },
                false,
            ))
            .children(
                (all > SHOWN)
                    .then(|| ui::muted(move || t!("reports.the_first_n_of_all", n = SHOWN, all = all))),
            )
            .children(
                r.invoices
                    .iter()
                    .any(|i| !i.refunded_vat.is_zero())
                    .then(|| ui::toned(Tone::Warning, t!("reports.a_buyer_needs_a_credit_note"))),
            )
            .into_element()
    };
    ui::part(|| t!("reports.tax_invoices"), content)
}
