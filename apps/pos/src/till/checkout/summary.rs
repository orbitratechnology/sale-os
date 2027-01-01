//! What the sale comes to, and the way to the money.

use super::cart::{Ask, Cart, cart};
use super::{lines, order, tables};
use crate::till::money;
use crate::till::shop::Hand;
use crate::till::state::Screen;
use crate::ui::{self, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::pricing::{TaxMode, in_cash as rounded};
use pos_domain::sale::SaleCharges;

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
        .children(lines.then(|| {
            // In a low window the lines need the room, and the menu has the same.
            when(move || window().height.0 >= 720.0, move || at_hand(c, empty))
        }))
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
                .child(order::send_button(c))
                .child(
                    ui::row()
                        .gap_3()
                        .children(lines.then(|| park(c, empty)))
                        .child(order::bill_button(c, empty))
                        .child(pay_button(c, empty).flex_1()),
                ),
        )
}

/// "This sale" with how many things are in it.
fn head(c: Cart) -> impl IntoElement {
    let count = computed(move || c.read(|c| c.item_count).unwrap_or_default());
    ui::row()
        .min_h(px(64.0))
        .py_2()
        .pl_5()
        .pr_3()
        .gap(px(10.0))
        .child(
            // Long words take a second line: the menu keeps its place.
            ui::row()
                .flex_1()
                .min_w(px(0.0))
                .flex_wrap()
                .gap_x(px(10.0))
                .gap_y(px(2.0))
                // Where the order goes says more than "this sale", and the lines need the room.
                .child(
                    when(move || order::takes(c), move || order::strip(c)).otherwise(|| {
                        ui::heading(|| t!("checkout.this_sale"))
                            .text_xl()
                            .number_of_lines(1)
                    }),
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
                .child(wholesale(c)),
        )
        .child(more(c))
}

/// Said beside what the sale comes to, for as long as it is so.
fn wholesale(c: Cart) -> impl IntoElement {
    when(
        move || c.read(|c| c.wholesale).unwrap_or(false),
        || ui::badge(Tone::Warning, || t!("checkout.wholesale")),
    )
}

/// One thing that is done with the whole sale: what it looks like, and what it does.
struct Act {
    icon: ImageAsset,
    name: fn(Cart) -> String,
    key: Option<&'static str>,
    /// Only with something on the bill.
    needs_lines: bool,
    run: fn(Cart),
}

impl Act {
    fn of(hand: Hand, c: Cart) -> Self {
        let act = |icon, name: fn(Cart) -> String, key, needs_lines, run: fn(Cart)| Self {
            icon,
            name,
            key,
            needs_lines,
            run,
        };
        match hand {
            Hand::Discount => act(
                icons::BADGE_PERCENT,
                |_| t!("common.order_discount"),
                Some("shift+f4"),
                true,
                |c| {
                    c.ask(Ask::Discount {
                        line: None,
                        ppm: None,
                    });
                },
            ),
            Hand::Park => act(
                icons::CIRCLE_PAUSE,
                |_| t!("checkout.park"),
                Some("f5"),
                true,
                Cart::park,
            ),
            Hand::Waiting if order::has_tables(c) => act(
                icons::UTENSILS,
                |_| t!("orders.tables"),
                Some("shift+f5"),
                false,
                tables::or_parked,
            ),
            Hand::Waiting => act(
                icons::HISTORY,
                |_| t!("checkout.parked_carts"),
                Some("shift+f5"),
                false,
                tables::or_parked,
            ),
            Hand::Split => act(
                icons::SPLIT,
                |_| t!("orders.split_the_bill"),
                None,
                true,
                |c| {
                    c.ask(Ask::Split);
                },
            ),
            Hand::Return => act(
                icons::ARROW_RIGHT_LEFT,
                |_| t!("shops.return_or_exchange"),
                Some("f7"),
                false,
                |c| c.till.go(Screen::Returns { receipt: None }),
            ),
            Hand::Wholesale => act(
                icons::WAREHOUSE,
                |c| {
                    if c.read(|c| c.wholesale).unwrap_or(false) {
                        t!("checkout.back_to_retail_prices")
                    } else {
                        t!("checkout.wholesale_prices")
                    }
                },
                Some("shift+f7"),
                false,
                Cart::toggle_wholesale,
            ),
            Hand::Drawer => act(
                icons::LOCK_OPEN,
                |_| t!("checkout.open_drawer_no_sale"),
                None,
                false,
                |c| c.ask(Ask::NoSale),
            ),
        }
    }
}

/// What this kind of shop does most with a sale, small, over its lines. Parking stands beside Pay.
fn at_hand(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    dynamic(move || {
        let hand = c.till.shop().hand;
        Some(
            ui::row()
                .flex_wrap()
                .gap(px(6.0))
                .px_4()
                .pb_2()
                .role(AccessibilityRole::Toolbar)
                .label(|| SharedString::from(t!("shops.at_hand")))
                // What waits is beside the search field already.
                .children(
                    hand.into_iter()
                        .filter(|h| !matches!(h, Hand::Park | Hand::Waiting))
                        .map(|h| {
                            let act = Act::of(h, c);
                            let (name, run, needs) = (act.name, act.run, act.needs_lines);
                            ui::chip_button(act.icon, move || name(c), act.key, move || run(c))
                                .disabled(move || needs && empty.get())
                        }),
                )
                .into_element(),
        )
    })
}

/// What can be done with the whole sale, large, where the lines are not in the way.
fn actions(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    dynamic(move || {
        let hand = c.till.shop().hand;
        Some(
            view()
                .grid()
                .grid_template_columns("repeat(2, minmax(0, 1fr))")
                .gap(px(10.0))
                .children(hand.map(|h| {
                    let act = Act::of(h, c);
                    let (name, run, needs) = (act.name, act.run, act.needs_lines);
                    ui::stacked_button(act.icon, move || name(c), move || run(c))
                        .disabled(move || needs && empty.get())
                        .min_h(|| px(80.0))
                        .children(act.key.and_then(ui::hint))
                }))
                .into_element(),
        )
    })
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
                            // Six rows, half a one more to show that there are others.
                            .max_h(px(150.0))
                            .child(rows(c, lines)),
                    )
                    .child(ui::dashes())
            },
        ))
        .child(due(c, if lines { 40.0 } else { 48.0 }))
        .child(when(
            move || in_cash(c).is_some(),
            move || {
                pair(
                    || t!("checkout.in_cash"),
                    move || in_cash(c).map(|m| c.till.money(m)).unwrap_or_default(),
                )
            },
        ))
        .child(when(move || !c.paid_so_far().is_zero(), move || paid_before(c)))
}

/// What cash comes to, where that is not the total.
pub fn in_cash(c: Cart) -> Option<Money> {
    c.read(|v| Some(rounded(v.total, v.cash_step)).filter(|m| *m != v.total))
        .flatten()
}

fn pair(name: fn() -> String, amount: impl Fn() -> String + 'static) -> View {
    ui::row()
        .justify_between()
        .gap_3()
        .child(ui::muted(name).flex_shrink(1.0))
        .child(ui::figure(amount).font_weight(FontWeight::SEMIBOLD))
}

/// Money that was taken before the cashier went back to the bill, and what is left.
fn paid_before(c: Cart) -> impl IntoElement {
    let left = move || {
        let total = c.read(|v| v.total).unwrap_or_default();
        total
            .checked_sub(c.paid_so_far())
            .unwrap_or_default()
            .max(Money::ZERO)
    };
    view()
        .gap(px(6.0))
        .child(pair(
            || t!("checkout.already_paid"),
            move || c.till.money(c.paid_so_far()),
        ))
        .child(pair(|| t!("checkout.still_due"), move || c.till.money(left())))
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
    // Beside the bill's button there is only room for the word.
    .child(when(move || !c.at_table(), || view().children(ui::hint("f9"))))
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
            rows.extend(charge_rows(v.charges.as_ref(), &v.currency_code, |m| {
                store.money(m)
            }));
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
    // Closer together once there are many, for the lines above them need the room too.
    let many = computed(move || with_charges(c));
    view()
        .gap(move || px(if many.get() { 2.0 } else { 6.0 }))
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

fn with_charges(c: Cart) -> bool {
    c.read(|v| v.charges.is_some()).unwrap_or(false)
}

/// The service charge and the levy as rows of a bill, named with their rates.
pub fn charge_rows(
    charges: Option<&SaleCharges>,
    currency: &str,
    money: impl Fn(Money) -> String,
) -> Vec<(String, String)> {
    let Some(c) = charges else { return Vec::new() };
    let levy = SaleCharges::levy_name(currency);
    [
        (t!("checkout.service_charge"), c.service_rate, c.service),
        (levy.to_owned(), c.levy_rate, c.levy),
    ]
    .into_iter()
    .filter(|(_, _, amount)| !amount.is_zero())
    .map(|(name, rate, amount)| {
        let rate = crate::till::money::ppm_to_percent(rate.ppm());
        (format!("{name} {rate}%"), money(amount))
    })
    .collect()
}

/// What is needed now and then.
fn more(c: Cart) -> impl IntoElement {
    let empty = computed(move || c.empty());
    let ask = move |what: Ask| move || c.ask(what.clone());
    ui::more_menu(|| t!("checkout.more_for_this_sale"))
        .child(when(
            move || order::takes(c),
            move || {
                view()
                    .child(ui::menu_action(
                        icons::SPLIT,
                        || t!("orders.split_the_bill"),
                        move || empty.get(),
                        move || c.ask(Ask::Split),
                    ))
                    .child(ui::menu_action(
                        icons::RECEIPT,
                        || t!("orders.print_the_bill"),
                        move || empty.get(),
                        move || c.give_bill(),
                    ))
            },
        ))
        .child(when(
            move || c.till.reads(|p| p.kitchen) && c.read(|v| v.order.sent).unwrap_or(false),
            move || {
                ui::menu_action(
                    icons::CHEF_HAT,
                    || t!("orders.send_it_all_again"),
                    move || empty.get(),
                    move || c.send_again(),
                )
            },
        ))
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
            icons::WAREHOUSE,
            move || {
                if c.read(|c| c.wholesale).unwrap_or(false) {
                    t!("checkout.back_to_retail_prices")
                } else {
                    t!("checkout.wholesale_prices")
                }
            },
            || false,
            move || c.toggle_wholesale(),
        ))
        .child(when(
            move || c.read(|c| c.service_charge_offered).unwrap_or(false),
            move || {
                ui::menu_action(
                    icons::CONCIERGE_BELL,
                    move || {
                        if c.read(|c| c.service_charge_on).unwrap_or(true) {
                            t!("checkout.no_service_charge")
                        } else {
                            t!("checkout.add_the_service_charge")
                        }
                    },
                    || false,
                    move || c.toggle_service_charge(),
                )
            },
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
                .child(
                    ui::row()
                        .gap_2()
                        .child(ui::caption(move || match money::quantity(count.get()).as_str() {
                            "0" => t!("common.total"),
                            "1" => t!("checkout.1_item"),
                            n => t!("checkout.n_items", n = n),
                        }))
                        .child(wholesale(c)),
                )
                .child(ui::big(move || total(c), 26.0)),
        )
        .child(more(c))
        .child(view().min_w(px(148.0)).child(pay_button(c, empty)))
}
