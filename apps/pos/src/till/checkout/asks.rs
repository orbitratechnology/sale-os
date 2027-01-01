//! The checkout's dialogs: each asks one thing and says what will happen.

use super::cart::{Ask, Cart, cart};
use super::{arrange, belongs, layout, order, parked, practice, shelf, status, tables, trouble, weigh};
use crate::till::money;
use crate::till::usual;
use crate::ui::{self, Holds, Kind, Tone, Width};
use nsh_core::prelude::*;
use pos_domain::{CartId, CartLineId, Quantity};
use pos_runtime::api::sale::RecoveredCartDto;

/// The dialog that is open.
pub fn ask() -> impl IntoElement {
    let c = cart();
    dynamic(move || {
        let what = c.asking()?;
        Some(untracked(|| dialog_for(c, what)))
    })
}

fn dialog_for(c: Cart, what: Ask) -> AnyElement {
    match what {
        Ask::Quick => shelf::dialog().into_element(),
        Ask::Layout => layout::dialog().into_element(),
        Ask::Status => status::dialog().into_element(),
        Ask::Discount { line, ppm } => discount(c, line, ppm).into_element(),
        Ask::Price(line) => price(c, line).into_element(),
        Ask::Belongs(code) => belongs::dialog(code).into_element(),
        Ask::Arrange => arrange::dialog().into_element(),
        Ask::Many { line, quantity } => many(c, line, quantity).into_element(),
        Ask::Trouble => trouble::dialog().into_element(),
        Ask::Weigh(what) => weigh::weigh(what).into_element(),
        Ask::NameParked(parked) => name_parked(c, parked).into_element(),
        Ask::Parked => parked::parked().into_element(),
        Ask::Tables => tables::tables().into_element(),
        Ask::Dish(line) => order::dish(c, line).into_element(),
        Ask::Split => order::split(c).into_element(),
        Ask::Recovered(left) => recovered(c, &left).into_element(),
        Ask::Clear => clear(c).into_element(),
        Ask::Void => reason(
            c,
            || t!("checkout.void_this_sale"),
            || t!("checkout.the_cart_is_closed_and_kept"),
            Kind::Danger,
            || t!("checkout.void_sale"),
            usual::GIVEN_UP,
            Cart::void,
        )
        .into_element(),
        Ask::NoSale => reason(
            c,
            || t!("checkout.no_sale"),
            || t!("checkout.why_open_the_cash_drawer_without"),
            Kind::Primary,
            || t!("checkout.open_drawer"),
            usual::NO_SALE,
            Cart::no_sale,
        )
        .into_element(),
        Ask::GettingStarted => practice::getting_started().into_element(),
        Ask::GoLive => practice::go_live().into_element(),
    }
}

/// One sentence, one reason for the audit log, one action.
fn reason(
    c: Cart,
    name: fn() -> String,
    says: fn() -> String,
    kind: Kind,
    act: fn() -> String,
    usual: usual::Texts,
    run: fn(Cart, String),
) -> impl IntoElement {
    let why = signal(String::new());
    let submit = move || {
        let why = why.with_untracked(|w| w.trim().to_owned());
        if !why.is_empty() {
            c.close();
            run(c, why);
        }
    };
    ui::modal(
        name,
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::body(says))
            .child(why_field(why, usual, submit).0)
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(kind, act, submit).disabled(move || why.with(|w| w.trim().is_empty())),
            )),
    )
}

struct WhyField(AnyElement);

fn why_field(why: Signal<String>, usual: usual::Texts, submit: impl Fn() + 'static) -> WhyField {
    WhyField(
        view()
            .gap_2()
            .child(ui::field(
                || t!("checkout.reason_kept_in_the_audit_log"),
                ui::none,
                ui::none,
                ui::text_input(
                    || t!("checkout.reason_kept_in_the_audit_log"),
                    Holds::Words(200),
                    why,
                )
                // On a screen that is touched the keyboard would cover what is one press away.
                .auto_focus(!ui::touch())
                .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::usual(why, usual::texts(usual)))
            .into_element(),
    )
}

/// A percentage off. Above what a cashier gives, the reason appears in the same dialog.
fn discount(c: Cart, line: Option<CartLineId>, ppm: Option<u32>) -> impl IntoElement {
    use pos_runtime::dto::DiscountDto;
    let now = ppm.or_else(|| {
        let held = match line {
            Some(id) => c.line(id).and_then(|l| l.line_discount),
            None => c.read(|v| v.order_discount.clone()).flatten(),
        };
        match held {
            Some(DiscountDto::Percent { rate_ppm, .. }) => Some(rate_ppm),
            _ => None,
        }
    });
    let typed = signal(now.map(money::ppm_to_percent).unwrap_or_default());
    let why = signal(String::new());
    let problem = signal(None::<String>);
    let rate = computed(move || typed.with(|t| money::percent_to_ppm(t.trim().trim_end_matches('%'))));
    let needs_why = computed(move || rate.get().is_some_and(|r| c.needs_reason(r)));
    let submit = move || {
        let text = typed.get_untracked();
        let ppm = if text.trim().is_empty() {
            Some(0)
        } else {
            untracked(|| rate.get())
        };
        let Some(ppm) = ppm else {
            problem.set(Some(t!("checkout.enter_the_discount_as_a_percentage")));
            return;
        };
        let reason = why.with_untracked(|w| w.trim().to_owned());
        if untracked(|| needs_why.get()) && reason.is_empty() {
            return;
        }
        c.close();
        c.discount(line, Some((ppm, Some(reason).filter(|r| !r.is_empty()))));
    };
    let of = line.and_then(|id| c.line(id)).map(|l| l.name);
    let quick = |pct: &'static str| {
        ui::button(Kind::Secondary, format!("{pct}%"), move || {
            typed.set(pct.to_owned());
            problem.set(None);
        })
        .flex_1()
    };
    ui::modal(
        move || of.clone().unwrap_or_else(|| t!("common.order_discount")),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::field(
                || t!("checkout.discount_percent_0_removes_it"),
                ui::none,
                move || problem.get(),
                ui::text_input(
                    || t!("checkout.discount_percent_0_removes_it"),
                    Holds::Percent,
                    typed,
                )
                .auto_focus(ppm.is_none())
                .on_submit(ui::entered(move |_| submit())),
            ))
            .child(
                ui::row()
                    .gap_2()
                    .child(quick("5"))
                    .child(quick("10"))
                    .child(quick("20"))
                    .child(quick("50")),
            )
            .child(when(needs_why, move || why_field(why, usual::DISCOUNT, submit).0))
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(Kind::Primary, || t!("checkout.apply"), submit)
                    .disabled(move || needs_why.get() && why.with(|w| w.trim().is_empty())),
            )),
    )
}

/// So many were typed that it may be a slip. Enter types it again: pressed out of habit, it must
/// not wave a slip through.
fn many(c: Cart, line: CartLineId, quantity: Quantity) -> impl IntoElement {
    let name = c.line(line).map(|l| l.name).unwrap_or_default();
    let amount = money::quantity(quantity);
    let yes = amount.clone();
    let again = move || {
        c.close();
        // Once the dialog has given the keyboard back: the field ends when it loses it.
        c.till.start(async move {
            next_frame().await;
            next_frame().await;
            c.edit_quantity(line);
        });
    };
    let act = element_ref();
    ui::focus_as_it_appears(act);
    ui::modal(
        || t!("checkout.is_that_right"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::body(t!(
                "checkout.qty_of_name_was_typed",
                qty = amount,
                name = name
            )))
            .child(
                ui::row()
                    .justify_end()
                    .flex_wrap()
                    .gap_2()
                    .child(ui::button(
                        Kind::Secondary,
                        t!("checkout.yes_amount", amount = yes),
                        move || {
                            c.close();
                            c.set_quantity(line, quantity);
                        },
                    ))
                    .child(
                        ui::button(Kind::Primary, || t!("checkout.type_it_again"), again).element_ref(&act),
                    ),
            ),
    )
}

fn price(c: Cart, line: CartLineId) -> impl IntoElement {
    let held = c.line(line);
    let store = c.till;
    let name = held.as_ref().map(|l| l.name.clone()).unwrap_or_default();
    let typed = signal(
        held.map(|l| store.money(l.unit_price).replace(',', ""))
            .unwrap_or_default(),
    );
    let why = signal(String::new());
    let problem = signal(None::<String>);
    let submit = move || {
        let Some(price) = store.typed_money(&typed.get_untracked()) else {
            problem.set(Some(t!("common.enter_a_price_like_1_20")));
            return;
        };
        let reason = why.with_untracked(|w| w.trim().to_owned());
        if reason.is_empty() {
            return;
        }
        c.close();
        c.override_price(line, price, reason);
    };
    let label = move || {
        t!(
            "checkout.unit_price_currency",
            currency = store.workspace().currency_code
        )
    };
    ui::modal(
        move || t!("checkout.new_price_for_name", name = name.clone()),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::field(
                label,
                ui::none,
                move || problem.get(),
                ui::text_input(label, store.amounts(), typed)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::field(
                || t!("checkout.reason_kept_in_the_audit_log"),
                ui::none,
                ui::none,
                ui::text_input(
                    || t!("checkout.reason_kept_in_the_audit_log"),
                    Holds::Words(200),
                    why,
                )
                .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::usual(why, usual::texts(usual::PRICE)))
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(Kind::Primary, || t!("checkout.change_price"), submit)
                    .disabled(move || why.with(|w| w.trim().is_empty())),
            )),
    )
}

fn count(c: Cart) -> usize {
    c.read(|v| v.lines.len()).unwrap_or_default()
}

fn name_parked(c: Cart, parked: CartId) -> impl IntoElement {
    let name = signal(String::new());
    let submit = move || c.name_parked(parked, name.with_untracked(|n| n.trim().to_owned()));
    ui::modal(
        || t!("checkout.name_the_parked_sale"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::field(
                || t!("checkout.name_to_find_it_by"),
                || Some(t!("checkout.name_to_find_it_by_help")),
                ui::none,
                ui::text_input(|| t!("checkout.name_to_find_it_by"), Holds::Name(40), name)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(Kind::Primary, || t!("common.save"), submit),
            )),
    )
}

fn clear(c: Cart) -> impl IntoElement {
    let n = count(c);
    let keep = element_ref();
    ui::focus_as_it_appears(keep);
    ui::modal(
        || t!("checkout.clear_the_cart"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::body(move || {
                t!("checkout.all_n_lines_will_be_removed", n = n)
            }))
            .child(
                ui::row()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::button(Kind::Secondary, || t!("common.cancel"), move || c.close())
                            .element_ref(&keep),
                    )
                    .child(ui::button(
                        Kind::Danger,
                        || t!("checkout.clear_cart"),
                        move || {
                            c.close();
                            c.clear();
                        },
                    )),
            ),
    )
}

/// A sale the last run left open. Closing the question keeps the sale: only the button throws
/// it away.
fn recovered(c: Cart, left: &RecoveredCartDto) -> impl IntoElement {
    let revision = left.revision;
    let items = items(left.lines);
    let total = left.total;
    let repriced = left.repriced_lines;
    let paid = left.paid;
    let go_on = element_ref();
    ui::focus_as_it_appears(go_on);
    ui::modal(
        || t!("checkout.recovered_cart"),
        Width::Small,
        move || c.resume_recovered(),
        view()
            .gap_4()
            .child(ui::strong(move || {
                t!(
                    "checkout.recovered_cart_items_total",
                    items = items.clone(),
                    total = c.till.money(total)
                )
            }))
            .child(ui::body(|| t!("checkout.the_till_was_closed_during_a")))
            .children((!paid.is_zero()).then(|| {
                ui::banner(Tone::Warning, move || {
                    t!(
                        "checkout.amount_is_already_paid_for_it",
                        amount = c.till.money(paid)
                    )
                })
            }))
            .children((repriced > 0).then(|| {
                ui::banner(Tone::Warning, move || {
                    if repriced == 1 {
                        t!("checkout.1_price_has_changed_since_the")
                    } else {
                        t!("checkout.n_prices_have_changed_since_the", n = repriced)
                    }
                })
            }))
            .child(
                ui::row()
                    .justify_end()
                    .gap_2()
                    // Money was taken for it: it can only go on.
                    .children(paid.is_zero().then(|| {
                        ui::button(
                            Kind::Ghost,
                            || t!("checkout.discard"),
                            move || c.discard_recovered(revision),
                        )
                    }))
                    .child(
                        ui::button(
                            Kind::Primary,
                            || t!("checkout.resume"),
                            move || c.resume_recovered(),
                        )
                        .element_ref(&go_on),
                    ),
            ),
    )
}

pub fn items(n: u32) -> String {
    if n == 1 {
        t!("checkout.1_item")
    } else {
        t!("checkout.n_items", n = n)
    }
}
