//! What the sale comes to, and the way to the money.

use super::cart::{Ask, Cart, cart};
use crate::till::money;
use crate::ui::{self, Kind, icons};
use nsh_base::{menu, menu_item, theme};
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
        .child(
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
        )
        .child(scroll().flex_1().child(view().px_5().gap(px(6.0)).child(rows(c))))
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
                        .child(big(move || total(c))),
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

/// The largest figure on the screen; a long amount gets smaller rather than wrapping.
pub fn big(amount: impl Fn() -> String + Clone + 'static) -> impl IntoElement {
    let length = amount.clone();
    ui::figure(amount)
        .text_size(move || match length().chars().count() {
            0..=9 => px(52.0),
            10..=12 => px(42.0),
            _ => px(32.0),
        })
        .line_height(px(60.0))
        .number_of_lines(1)
        .font_weight(FontWeight::SEMIBOLD)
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
    let item = move |src: ImageAsset, name: fn() -> String, off: Memo<bool>, what: Ask| {
        menu_item()
            .disabled(off)
            .on_select(move || c.ask(what.clone()))
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .min_h(ui::control_height())
            .rounded(px(6.0))
            .focus(|s| s.bg(move || theme().accent))
            .disabled_style(|s| s.opacity(0.45))
            .child(ui::quiet_icon(src))
            .child(ui::body(name))
    };
    let never = computed(|| false);
    menu()
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(200.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
        })
        .accessibility_label(|| SharedString::from(t!("shell.more")))
        .trigger(
            view()
                .size(ui::control_height())
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(ui::quiet_icon(icons::ELLIPSIS)),
        )
        .child(item(
            icons::HISTORY,
            || t!("checkout.parked_carts"),
            never,
            Ask::Parked,
        ))
        .child(item(
            icons::LOCK_OPEN,
            || t!("checkout.open_drawer_no_sale"),
            never,
            Ask::NoSale,
        ))
        .child(item(
            icons::TRASH_2,
            || t!("checkout.clear_cart"),
            empty,
            Ask::Clear,
        ))
        .child(item(icons::BAN, || t!("checkout.void_sale"), empty, Ask::Void))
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
