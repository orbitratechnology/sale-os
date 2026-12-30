//! What the sale comes to, and the way to the money.

use super::cart::{Ask, Cart, cart};
use super::lines;
use crate::till::money;
use crate::ui::{self, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::pricing::TaxMode;

/// `lines`: the lines stand in it too, because the items have the wide part of the window.
pub fn summary(lines: bool) -> impl IntoElement {
    let c = cart();
    let empty = computed(move || c.empty());
    view()
        .flex_1()
        .min_h(px(0.0))
        .role(AccessibilityRole::Region)
        .label(|| SharedString::from(t!("checkout.totals_and_actions")))
        .child(head(c))
        .child(if lines {
            view()
                .flex_1()
                .min_h(px(0.0))
                .child(lines::lines(true))
                .into_element()
        } else {
            ui::scroller()
                .flex_1()
                .child(view().px_4().pt_1().child(actions(c, empty)))
                .into_element()
        })
        .child(
            view()
                .px_4()
                .pt_2()
                .pb_4()
                .gap_3()
                .child(totals(c, empty, lines))
                .child(
                    ui::row()
                        .gap_3()
                        .children(lines.then(|| park(c, empty)))
                        .child(pay_button(c, empty).flex_1()),
                ),
        )
}

/// "This sale" with how many things are in it.
fn head(c: Cart) -> impl IntoElement {
    let count = computed(move || c.read(|c| c.item_count).unwrap_or_default());
    ui::row()
        .min_h(px(64.0))
        .pl_5()
        .pr_3()
        .gap(px(10.0))
        .child(
            ui::heading(|| t!("checkout.this_sale"))
                .text_xl()
                .number_of_lines(1),
        )
        .child(when(
            move || !count.get().is_zero(),
            move || {
                ui::label(move || match money::quantity(count.get()).as_str() {
                    "1" => t!("checkout.1_item"),
                    n => t!("checkout.n_items", n = n),
                })
            },
        ))
        .child(ui::spacer())
        .child(more(c))
}

/// What can be done with the whole sale, large, where the lines are not in the way.
fn actions(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    let one =
        move |src: ImageAsset, name: fn() -> String, key: Option<&'static str>, off: bool, run: fn(Cart)| {
            ui::stacked_button(src, name, move || run(c))
                .disabled(move || off && empty.get())
                .min_h(|| px(80.0))
                .children(key.and_then(ui::hint))
        };
    view()
        .grid()
        .grid_template_columns("repeat(2, minmax(0, 1fr))")
        .gap(px(10.0))
        .child(one(
            icons::BADGE_PERCENT,
            || t!("common.order_discount"),
            Some("shift+f4"),
            true,
            |c| {
                c.ask(Ask::Discount {
                    line: None,
                    ppm: None,
                });
            },
        ))
        .child(one(
            icons::CIRCLE_PAUSE,
            || t!("checkout.park"),
            Some("f5"),
            true,
            Cart::park,
        ))
        .child(one(
            icons::HISTORY,
            || t!("checkout.parked_carts"),
            Some("shift+f5"),
            false,
            |c| c.ask(Ask::Parked),
        ))
        .child(one(
            icons::LOCK_OPEN,
            || t!("checkout.open_drawer_no_sale"),
            None,
            false,
            |c| c.ask(Ask::NoSale),
        ))
}

fn park(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    ui::tool_button(
        icons::CIRCLE_PAUSE,
        || t!("checkout.park_key", key = "F5"),
        move || c.park(),
    )
    .disabled(empty)
    .size(|| px(60.0))
    .flex_shrink(0.0)
    .rounded(px(16.0))
    .bg(move || theme().muted)
}

/// What the total is made of, and the total: the largest thing on the screen, right over Pay.
fn totals(c: Cart, empty: Memo<bool>, lines: bool) -> impl IntoElement {
    ui::inset()
        .flex_shrink(0.0)
        .rounded(px(18.0))
        .px_4()
        .py_3()
        .gap(px(10.0))
        .child(when(
            move || !empty.get(),
            move || {
                view()
                    .gap(px(10.0))
                    .child(
                        ui::scroller()
                            .flex_grow(0.0)
                            .max_h(px(112.0))
                            .child(view().gap(px(6.0)).child(rows(c, lines))),
                    )
                    .child(ui::dashes())
            },
        ))
        .child(due(c, if lines { 40.0 } else { 48.0 }))
        .child(when(move || !c.paid_so_far().is_zero(), move || paid_before(c)))
}

/// Money that was taken before the cashier went back to the bill, and what is left.
fn paid_before(c: Cart) -> impl IntoElement {
    let row = |name: fn() -> String, amount: Box<dyn Fn() -> Money>| {
        ui::row()
            .justify_between()
            .gap_3()
            .child(ui::muted(name).flex_shrink(1.0))
            .child(ui::figure(move || c.till.money(amount())).font_weight(FontWeight::SEMIBOLD))
    };
    let left = move || {
        let total = c.read(|v| v.total).unwrap_or_default();
        total
            .checked_sub(c.paid_so_far())
            .unwrap_or_default()
            .max(Money::ZERO)
    };
    view()
        .gap(px(6.0))
        .child(row(
            || t!("checkout.already_paid"),
            Box::new(move || c.paid_so_far()),
        ))
        .child(row(|| t!("checkout.still_due"), Box::new(left)))
}

/// It changes at once, and pulses when it does.
fn due(c: Cart, size: f32) -> impl IntoElement {
    let store = c.till;
    let total = computed(move || total(c));
    let pulse = motion();
    let seen = stored(None::<String>);
    effect(move || {
        let now = total.get();
        if seen
            .with(|s| s.replace(now.clone()))
            .is_some_and(|was| was != now)
        {
            let _ = pulse.play(ui::pulses());
        }
    });
    let name = move || {
        t!(
            "checkout.total_due_currency",
            currency = store.workspace().currency_code
        )
    };
    ui::row()
        .justify_between()
        .gap_3()
        .accessible(true)
        .label(move || SharedString::from(format!("{} {}", name(), total.get())))
        .child(ui::strong(name).flex_shrink(1.0))
        .child(
            view()
                .bind_motion(&pulse)
                .child(ui::big(move || total.get(), size)),
        )
}

fn total(c: Cart) -> String {
    c.read(|v| c.till.money(v.total)).unwrap_or_default()
}

fn pay_button(c: Cart, empty: Memo<bool>) -> nsh_base::ButtonElement {
    ui::main_button(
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
    .children(ui::hint("f9"))
    .child(ui::icon(icons::ARROW_RIGHT, move || theme().primary_foreground))
}

/// Subtotal, discounts and taxes: only what there is. With `offers`, the discount on the whole
/// sale is always there, to be given.
fn rows(c: Cart, offers: bool) -> impl IntoElement {
    let store = c.till;
    let list = move || -> Vec<(String, String)> {
        c.read(|v| {
            if v.lines.is_empty() {
                return Vec::new();
            }
            let mut rows = vec![(t!("common.subtotal"), store.money(v.subtotal))];
            if !v.line_discount_total.is_zero() {
                rows.push((
                    t!("common.line_discounts"),
                    format!("−{}", store.money(v.line_discount_total)),
                ));
            }
            if !offers && !v.order_discount_total.is_zero() {
                rows.push((
                    t!("common.order_discount"),
                    format!("−{}", store.money(v.order_discount_total)),
                ));
            }
            for tax in v.tax_breakdown.iter().filter(|t| !t.tax.is_zero()) {
                let name = if v.tax_mode == TaxMode::Inclusive {
                    t!("common.tax_included", tax = tax.name.clone())
                } else {
                    tax.name.clone()
                };
                rows.push((name, store.money(tax.tax)));
            }
            rows
        })
        .unwrap_or_default()
    };
    let given = computed(move || {
        c.read(|v| v.order_discount_total)
            .filter(|d| !d.is_zero())
            .map(|d| format!("−{}", store.money(d)))
    });
    view()
        .gap(px(6.0))
        .child(each(
            list,
            |(name, _)| name.clone(),
            |row, _| {
                ui::row()
                    .justify_between()
                    .gap_3()
                    .child(ui::muted(move || row.get().0).flex_shrink(1.0))
                    .child(ui::figure(move || row.get().1).font_weight(FontWeight::SEMIBOLD))
            },
        ))
        .children(offers.then(|| {
            ui::frameless(move || {
                c.ask(Ask::Discount {
                    line: None,
                    ppm: None,
                });
            })
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .min_h(|| px(if ui::touch() { 44.0 } else { 24.0 }))
            .accessibility_label(|| Some(SharedString::from(t!("common.order_discount"))))
            .child(ui::muted(|| t!("common.order_discount")).flex_shrink(1.0))
            .child(
                ui::strong(move || given.get().unwrap_or_else(|| t!("checkout.add_discount")))
                    .tabular_nums()
                    .text_color(move || {
                        if given.with(Option::is_some) {
                            Tone::Good.ink()
                        } else {
                            ui::selected_ink()
                        }
                    }),
            )
        }))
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
    let count = computed(move || c.read(|c| c.item_count).unwrap_or_default());
    ui::card()
        .rounded_b(px(0.0))
        .flex_row()
        .items_center()
        .gap_2()
        .pl_4()
        .pr_3()
        .py_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::caption(move || match money::quantity(count.get()).as_str() {
                    "0" => t!("common.total"),
                    "1" => t!("checkout.1_item"),
                    n => t!("checkout.n_items", n = n),
                }))
                .child(ui::big(move || total(c), 26.0)),
        )
        .child(more(c))
        .child(view().min_w(px(148.0)).child(pay_button(c, empty)))
}
