//! One completed sale as it was recorded: items, discounts, tax, payments with who confirmed
//! them, returns made since, its receipt and its tax invoice.

use super::{correct, tax_invoice};
use crate::till::checkout::{charge_rows, order};
use crate::till::receipts::{self, Paper};
use crate::till::record::{Record, Trail};
use crate::till::records::load;
use crate::till::state::{Screen, Till};
use crate::till::{marks, money, sync_text, words};
use crate::ui::{self, Brief, Kind, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::SaleId;
use pos_domain::pricing::TaxMode;
use pos_domain::settlement::TenderKind;
use pos_runtime::api;
use pos_runtime::dto::{SaleDetailDto, SaleReturnDto, SaleTenderDto};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Details,
    Receipt,
    TaxInvoice,
}

pub fn pane(store: Till, trail: Trail, id: SaleId) -> AnyElement {
    let sale = load(
        store,
        move || id,
        |s, id| async move { api::sale::sales_get(&s, id).await },
    );
    let tab = signal(Tab::Details);
    let correcting = signal(false);
    ui::pane(
        move || {
            let number = sale.get().map(|s| s.receipt_number.clone());
            format!("{} {}", t!("common.sale"), number.unwrap_or_default())
        },
        trail.way_back(),
        move || trail.close(),
        sale.show(move |s| {
            let s = s.clone();
            let paid = s.clone();
            let vat = !s.tax_total.is_zero();
            view()
                .gap_4()
                .child(ui::segmented(
                    move || tab.get(),
                    vec![
                        (
                            Tab::Details,
                            Box::new(|| t!("audit.details")) as Box<dyn Fn() -> String>,
                        ),
                        (Tab::Receipt, Box::new(|| t!("receipts.receipt"))),
                        (Tab::TaxInvoice, Box::new(|| t!("common.tax_invoice"))),
                    ],
                    move |t| tab.set(t),
                ))
                .child(dynamic(move || {
                    Some(match tab.get() {
                        Tab::Details => untracked(|| details(store, trail, &s, correcting)).into_element(),
                        Tab::Receipt => view()
                            .gap_4()
                            .child(receipts::controls(Paper::Sale(id), false))
                            .child(receipts::preview(Paper::Sale(id)))
                            .into_element(),
                        Tab::TaxInvoice => untracked(|| tax_invoice::panel(store, id, vat)).into_element(),
                    })
                }))
                .child(when(
                    move || correcting.get(),
                    move || {
                        correct::correct(store, &paid, move |done| {
                            correcting.set(false);
                            if done {
                                sale.again();
                            }
                        })
                    },
                ))
        }),
        dynamic(move || {
            let sale = sale.get()?;
            let left = sale.lines.iter().any(|l| l.returned < l.quantity);
            left.then(|| {
                let number = sale.receipt_number.clone();
                ui::pane_actions()
                    .child(ui::icon_button(
                        Kind::Secondary,
                        icons::UNDO_2,
                        || t!("common.return_items"),
                        move || {
                            store.go(Screen::Returns {
                                receipt: Some(number.clone()),
                            });
                        },
                    ))
                    .into_element()
            })
        }),
    )
    .into_element()
}

fn details(store: Till, trail: Trail, s: &SaleDetailDto, correcting: Signal<bool>) -> View {
    let exponent = s.currency_exponent;
    let money = move |m: Money| money::amount(m, exponent);
    let items = s
        .lines
        .iter()
        .map(|l| Brief {
            mark: Some(ui::Mark::Product(l.look)),
            title: if l.extra {
                format!("+ {}", words::item(&l.name, &l.label))
            } else {
                words::item(&l.name, &l.label)
            },
            detail: words::joined([
                format!("{} × {}", money::quantity(l.quantity), money(l.unit_price)),
                l.note.clone().unwrap_or_default(),
                l.sku.clone().unwrap_or_default(),
                l.deal.clone().unwrap_or_default(),
                if l.discount.is_zero() {
                    String::new()
                } else {
                    format!("{} {}", t!("common.discount"), words::less(&money(l.discount)))
                },
                if l.price_overridden {
                    t!("sales.price_changed_at_the_till")
                } else {
                    String::new()
                },
            ]),
            value: money(l.total),
            state: (!l.returned.is_zero()).then(|| {
                let back = money::quantity(l.returned);
                (Tone::Danger, format!("{} {back}", t!("common.returned")))
            }),
        })
        .collect();
    let mut totals = vec![ui::fact(|| t!("common.subtotal"), money(s.subtotal))];
    if !s.line_discount_total.is_zero() {
        totals.push(ui::fact(
            || t!("sales.item_discounts"),
            words::less(&money(s.line_discount_total)),
        ));
    }
    if !s.order_discount_total.is_zero() {
        totals.push(ui::fact(
            || t!("common.order_discount"),
            words::less(&money(s.order_discount_total)),
        ));
    }
    for (name, amount) in charge_rows(s.charges.as_ref(), &s.currency_code, money) {
        totals.push(ui::fact(name, amount));
    }
    for tax in &s.tax_breakdown {
        let name = if s.tax_mode == TaxMode::Inclusive {
            t!("common.tax_included", tax = tax.name)
        } else {
            tax.name.clone()
        };
        totals.push(ui::fact(name, money(tax.tax)));
    }
    if !s.rounding.is_zero() {
        totals.push(ui::fact(|| t!("sales.rounding"), money(s.rounding)));
    }
    let currency = s.currency_code.clone();
    totals.push(ui::sum(
        t!("sales.total_currency", currency = currency),
        money(s.total),
    ));
    let paid = s.tenders.iter().map(|t| paid(t, &money)).collect();
    let correctable = s.correctable && s.tenders.iter().any(correct::can_be);
    view()
        .gap_4()
        .child(
            view()
                .gap_1()
                .child(ui::muted(words::joined([
                    s.local_time.clone(),
                    t!("sales.served_by_name", name = s.cashier_name),
                    s.approver_name
                        .as_ref()
                        .map(|n| t!("common.approved_by_name", name = n))
                        .unwrap_or_default(),
                    if s.wholesale {
                        t!("checkout.wholesale")
                    } else {
                        String::new()
                    },
                    ordered(s),
                ])))
                .child(sync_text::mark(store, s.sale_id, s.mode == "sandbox")),
        )
        .child(ui::lines(|| t!("common.lines"), items))
        .child(
            view()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("sales.totals")))
                .children(totals),
        )
        .child(
            view()
                .child(ui::heading(|| t!("common.payment")))
                .child(ui::lines(|| t!("common.tenders"), paid))
                .children(
                    correctable
                        .then(|| ui::link(t!("sales.change_how_it_was_paid"), move || correcting.set(true))),
                ),
        )
        .children((!s.returns.is_empty()).then(|| {
            view()
                .gap_1()
                .child(ui::heading(|| t!("common.returns")))
                .children(s.returns.iter().map(|r| returned(trail, r, &money)))
        }))
}

/// "Order 12 · Table 4".
fn ordered(s: &SaleDetailDto) -> String {
    let Some(o) = &s.order else {
        return String::new();
    };
    words::joined([
        o.number.map(|n| t!("orders.order_n", n = n)).unwrap_or_default(),
        match &o.table {
            Some(table) => order::table(table),
            None if o.takeaway => t!("orders.takeaway"),
            None => String::new(),
        },
    ])
}

fn paid(t: &SaleTenderDto, money: &impl Fn(Money) -> String) -> Brief {
    let cash = t.kind == TenderKind::Cash;
    let received = t
        .received
        .filter(|_| cash)
        .map(|r| t!("sales.received_amount", amount = money(r)));
    let change = (!t.change.is_zero()).then(|| t!("sales.change_amount", amount = money(t.change)));
    let by = (!cash).then(|| {
        if t.confirmation_source == "provider" {
            t!("sales.confirmed_by_the_payment_provider")
        } else {
            t!("common.externally_confirmed_by_operator")
        }
    });
    let corrected = t.corrected_by.as_ref().map(|who| match t.recorded_as {
        Some(kind) => t!(
            "sales.recorded_as_kind_corrected_by_name",
            kind = words::tender(kind),
            name = who
        ),
        None => t!("sales.corrected_by_name", name = who),
    });
    let reference = t.reference.as_ref().map(|r| format!("{} {r}", t!("common.ref")));
    Brief {
        mark: Some(marks::tender(t.kind)),
        title: words::tender(t.kind),
        detail: words::joined([received, change, by, reference, corrected].into_iter().flatten()),
        value: money(t.amount),
        state: (t.status != "confirmed").then(|| (Tone::Warning, t.status.clone())),
    }
}

fn returned(trail: Trail, r: &SaleReturnDto, money: &impl Fn(Money) -> String) -> impl IntoElement {
    let id = r.return_id;
    let what = words::joined([
        r.return_number.clone(),
        r.local_time.clone(),
        words::stored_return_reason(&r.reason),
        t!(
            "sales.refunded_amount_tenders",
            amount = money(r.total),
            tenders = words::tenders(&r.refunds)
        ),
    ]);
    ui::link(what, move || trail.follow(Record::Return(id)))
}
