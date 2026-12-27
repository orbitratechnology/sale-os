//! What the sale comes to, and the way to the money.

use super::cart::{Ask, Cart, cart};
use crate::till::money;
use crate::ui::{self, Kind, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::pricing::TaxMode;

pub fn summary() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    let empty = computed(move || c.empty());
    view()
        .flex_1()
        .role(AccessibilityRole::Region)
        .label(|| SharedString::from(t!("checkout.totals_and_actions")))
        .child(ui::bar(
            ui::row()
                .min_h(px(60.0))
                .pl_5()
                .pr_3()
                .child(
                    ui::heading(move || {
                        let n = c.read(|c| c.item_count_milli.clone()).unwrap_or_default();
                        match money::quantity(&n).as_str() {
                            "" | "0" => t!("checkout.this_sale"),
                            "1" => t!("checkout.1_item"),
                            n => t!("checkout.n_items", n = n),
                        }
                    })
                    .flex_1(),
                )
                .child(more(c)),
        ))
        .child(
            ui::scroller()
                .flex_1()
                .child(view().px_5().gap(px(6.0)).child(rows(c))),
        )
        .child(
            view()
                .p_5()
                .gap_3()
                .child(ui::rule())
                .child(
                    view()
                        .accessible(true)
                        .label(move || {
                            SharedString::from(format!(
                                "{} {}",
                                t!(
                                    "checkout.total_due_currency",
                                    currency = store.workspace().currency_code
                                ),
                                total(c)
                            ))
                        })
                        .child(ui::muted(move || {
                            t!(
                                "checkout.total_due_currency",
                                currency = store.workspace().currency_code
                            )
                        }))
                        .child(ui::big(move || total(c))),
                )
                .child(pay_button(c, empty))
                .child(
                    ui::row()
                        .gap_2()
                        .child(
                            ui::icon_button(
                                Kind::Secondary,
                                icons::BADGE_PERCENT,
                                || t!("common.discount"),
                                move || {
                                    c.ask(Ask::Discount {
                                        line: None,
                                        ppm: None,
                                    })
                                },
                            )
                            .disabled(empty)
                            .flex_1(),
                        )
                        .child(
                            ui::icon_button(
                                Kind::Secondary,
                                icons::CIRCLE_PAUSE,
                                || t!("checkout.park"),
                                move || c.ask(Ask::Park),
                            )
                            .disabled(empty)
                            .children(ui::hint("f5"))
                            .flex_1(),
                        ),
                ),
        )
}

fn total(c: Cart) -> String {
    c.read(|v| c.till.money(&v.total_minor)).unwrap_or_default()
}

fn pay_button(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    ui::button(
        Kind::Pay,
        move || {
            if c.exchange().is_some() {
                t!("checkout.settle_exchange")
            } else {
                t!("checkout.pay")
            }
        },
        move || c.pay(),
    )
    .disabled(empty)
    .min_h(px(56.0))
    .gap_3()
    .children(ui::hint("f9"))
}

/// Subtotal, discounts and taxes: only what there is.
fn rows(c: Cart) -> impl IntoElement {
    let store = c.till;
    let list = move || -> Vec<(String, String)> {
        c.read(|v| {
            if v.lines.is_empty() {
                return Vec::new();
            }
            let mut rows = vec![(t!("common.subtotal"), store.money(&v.subtotal_minor))];
            if v.line_discount_total_minor != "0" {
                rows.push((
                    t!("common.line_discounts"),
                    format!("−{}", store.money(&v.line_discount_total_minor)),
                ));
            }
            if v.order_discount_total_minor != "0" {
                rows.push((
                    t!("common.order_discount"),
                    format!("−{}", store.money(&v.order_discount_total_minor)),
                ));
            }
            for tax in v.tax_breakdown.iter().filter(|t| t.tax_minor != "0") {
                let name = if v.tax_mode == TaxMode::Inclusive {
                    t!("common.tax_included", tax = tax.name.clone())
                } else {
                    tax.name.clone()
                };
                rows.push((name, store.money(&tax.tax_minor)));
            }
            rows
        })
        .unwrap_or_default()
    };
    each(
        list,
        |(name, _)| name.clone(),
        |row, _| {
            ui::row()
                .justify_between()
                .gap_3()
                .child(ui::muted(move || row.get().0).flex_shrink(1.0))
                .child(ui::figure(move || row.get().1).text_sm())
        },
    )
}

/// What is needed now and then.
fn more(c: Cart) -> impl IntoElement {
    let empty = computed(move || c.empty());
    let ask = move |what: Ask| move || c.ask(what.clone());
    ui::more_menu(|| t!("checkout.more_for_this_sale"))
        .child(ui::menu_action(
            icons::HISTORY,
            || t!("checkout.parked_carts"),
            || false,
            ask(Ask::Parked),
        ))
        .child(ui::menu_action(
            icons::LOCK_OPEN,
            || t!("checkout.open_drawer_no_sale"),
            || false,
            ask(Ask::NoSale),
        ))
        .child(ui::menu_action(
            icons::TRASH_2,
            || t!("checkout.clear_cart"),
            move || empty.get(),
            ask(Ask::Clear),
        ))
        .child(ui::menu_action(
            icons::BAN,
            || t!("checkout.void_sale"),
            move || empty.get(),
            ask(Ask::Void),
        ))
}

/// The phone's: the total and Pay, always in reach of a thumb.
pub fn bar() -> impl IntoElement {
    let c = cart();
    let empty = computed(move || c.empty());
    ui::row()
        .gap_3()
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            view().flex_1().child(ui::caption(|| t!("common.total"))).child(
                ui::figure(move || total(c))
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD),
            ),
        )
        .child(more(c))
        .child(view().min_w(px(132.0)).child(pay_button(c, empty)))
}
