//! Orders of a restaurant or a cafe (POS-021 to POS-025): the table or takeaway, what the kitchen
//! has been told, extras and a note on an item, and a bill split between people. In another shop
//! none of it shows.

use super::cart::{Ask, Cart};
use super::find::full_name;
use crate::till::money;
use crate::till::native::native;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::{Checked, prelude::*};
use pos_domain::catalog::Unit;
use pos_domain::order::is_numbered;
use pos_domain::{CartLineId, Quantity};
use pos_runtime::api;
use pos_runtime::api::orders::PickDto;
use pos_runtime::api::sale::{ShelfDto, ShelfProductDto};
use pos_runtime::dto::{BillGivenDto, CartLineDto, OrderDto};

/// Whether the shop takes orders at all.
pub fn takes(c: Cart) -> bool {
    c.till.reads(|p| p.orders)
}

pub fn has_tables(c: Cart) -> bool {
    c.till.reads(|p| p.orders && !p.tables.is_empty())
}

fn order<T>(c: Cart, f: impl FnOnce(&OrderDto) -> T) -> Option<T> {
    c.read(|v| f(&v.order))
}

/// "Table 4", "Garden 1".
pub fn table(name: &str) -> String {
    if is_numbered(name) {
        t!("orders.table_name", name = name)
    } else {
        name.to_owned()
    }
}

/// "Table 4", "Takeaway"; `None`: an order at the counter.
pub fn place(o: &OrderDto) -> Option<String> {
    match &o.table {
        Some(name) => Some(table(name)),
        None => o.takeaway.then(|| t!("orders.takeaway")),
    }
}

/// Where the order goes, over its lines: a table, or taken away, with its number.
pub fn strip(c: Cart) -> impl IntoElement {
    let table = computed(move || order(c, |o| o.table.clone()).flatten());
    let away = computed(move || order(c, |o| o.takeaway).unwrap_or(false));
    ui::row()
        .flex_wrap()
        .gap_2()
        .child(when(
            move || has_tables(c),
            move || {
                chip(
                    icons::UTENSILS,
                    move || {
                        table
                            .get()
                            .map_or_else(|| t!("orders.table"), |name| self::table(&name))
                    },
                    computed(move || table.with(Option::is_some)),
                    move || c.ask(Ask::Tables),
                )
            },
        ))
        // Nobody at a table takes it away.
        .child(when(
            move || table.with(Option::is_none),
            move || {
                chip(
                    icons::SHOPPING_BAG,
                    || t!("orders.takeaway"),
                    away,
                    move || c.toggle_takeaway(),
                )
            },
        ))
        .child(said(c))
}

/// What stands beside it: the order's number, and what the guests were given.
fn said(c: Cart) -> impl IntoElement {
    let number = computed(move || order(c, |o| o.number).flatten());
    let bill = computed(move || order(c, |o| o.bill).flatten());
    when(
        move || number.with(Option::is_some) || bill.with(Option::is_some),
        move || {
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(dynamic(move || {
                    let n = number.get()?;
                    Some(ui::badge(Tone::Neutral, t!("orders.order_n", n = n)).into_element())
                }))
                .child(dynamic(move || {
                    Some(match bill.get()? {
                        BillGivenDto::Right => ui::badge(Tone::Good, t!("orders.bill_given")).into_element(),
                        BillGivenDto::Old => {
                            ui::badge(Tone::Warning, t!("orders.bill_is_old")).into_element()
                        }
                    })
                }))
        },
    )
}

/// Something that is so or not, as large as a finger.
fn chip(
    src: ImageAsset,
    says: impl Fn() -> String + Clone + 'static,
    on: Memo<bool>,
    act: impl Fn() + 'static,
) -> impl IntoElement {
    let name = says.clone();
    let ink = move || {
        if on.get() {
            ui::selected_ink()
        } else {
            theme().foreground
        }
    };
    ui::frameless(act)
        .role(AccessibilityRole::Checkbox)
        .accessibility_label(move || Some(SharedString::from(name())))
        .accessibility_state(move || AccessibilityState {
            checked: Some(if on.get() { Checked::True } else { Checked::False }),
            ..AccessibilityState::default()
        })
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .min_h(ui::snug_height)
        .max_w(px(220.0))
        .rounded_full()
        .bg(move || if on.get() { ui::selected() } else { theme().muted })
        .child(ui::icon(src, ink))
        .child(ui::strong(says).number_of_lines(1).text_color(ink))
}

/// Tells the kitchen, once there is something it has not heard. It stands over Pay.
pub fn send_button(c: Cart) -> impl IntoElement {
    let news = computed(move || c.unsent());
    when(
        move || news.get() > 0,
        move || {
            ui::icon_button(
                Kind::Soft,
                icons::CHEF_HAT,
                move || match news.get() {
                    1 => t!("orders.send_1_to_the_kitchen"),
                    n => t!("orders.send_n_to_the_kitchen", n = n),
                },
                move || c.send(),
            )
            .min_h(|| px(if ui::touch() { 52.0 } else { 46.0 }))
            .rounded(px(16.0))
            .bg(ui::selected)
            .children(ui::hint("shift+f9"))
        },
    )
}

/// The bill of a table, for the guests to see: beside Pay.
pub fn bill_button(c: Cart, empty: Memo<bool>) -> impl IntoElement {
    when(
        move || c.at_table(),
        move || {
            ui::tool_button(
                icons::RECEIPT,
                || t!("orders.print_the_bill"),
                move || c.give_bill(),
            )
            .disabled(empty)
            .size(|| px(60.0))
            .flex_shrink(0.0)
            .rounded(px(16.0))
            .bg(move || theme().muted)
        },
    )
}

/// What was asked for with an item, and whether the kitchen knows of it.
pub fn asked_for(c: Cart, line: Memo<CartLineDto>) -> impl IntoElement {
    let id = untracked(|| line.with(|l| l.line_id));
    let note = computed(move || line.with(|l| l.note.clone()));
    // Until the first ticket everything is new, and that is no news.
    let new = computed(move || {
        order(c, |o| o.sent && o.unsent_lines.contains(&id)).unwrap_or(false) && c.till.reads(|p| p.kitchen)
    });
    when(
        move || note.with(Option::is_some) || new.get(),
        move || {
            ui::row()
                .flex_wrap()
                .gap_x(px(8.0))
                .child(dynamic(move || {
                    let says = note.get()?;
                    Some(
                        ui::row()
                            .gap(px(6.0))
                            .flex_shrink(1.0)
                            .child(
                                ui::icon(icons::MESSAGE_SQUARE_TEXT, move || theme().muted_foreground)
                                    .size(px(14.0)),
                            )
                            .child(ui::caption(says).number_of_lines(2).flex_shrink(1.0))
                            .into_element(),
                    )
                }))
                .child(when(new, || ui::badge(Tone::Warning, || t!("orders.not_sent"))))
        },
    )
}

// ---- extras and a note ----

/// Extras and a note for one item. Every press counts at once; Done is only the way out.
pub fn dish(c: Cart, line: CartLineId) -> impl IntoElement {
    let now = computed(move || c.line(line));
    let name = c
        .line(line)
        .map(|l| full_name(&l.name, &l.label))
        .unwrap_or_default();
    let kept = c.line(line).and_then(|l| l.note).unwrap_or_default();
    let note = signal(kept);
    let keep = move || {
        let typed = note.with_untracked(|n| n.split_whitespace().collect::<Vec<_>>().join(" "));
        let was = untracked(|| now.with(|l| l.as_ref().and_then(|l| l.note.clone()))).unwrap_or_default();
        if typed != was {
            c.note(line, typed);
        }
    };
    let done = move || {
        keep();
        c.close();
    };
    let offered = c.till.preferences().notes;
    let extras = signal(None::<Vec<ShelfProductDto>>);
    if let Some(category) = c.till.preferences().extras_category {
        spawn(async move {
            let shelf = ShelfDto::Category {
                category_id: category,
            };
            if let Ok(page) = c
                .till
                .ask(move |s| async move { api::sale::catalog_shelf(&s, shelf, 0, 60).await })
                .await
            {
                extras.try_set(Some(page.products));
            }
        });
    }
    // Gone meanwhile: by an answer from the runtime, or another till's change.
    effect(move || {
        if now.with(Option::is_none) {
            untracked(|| c.close());
        }
    });
    ui::modal(
        move || name.clone(),
        Width::Medium,
        done,
        view()
            .gap_5()
            .child(on_it(c, line))
            .child(dynamic(move || {
                let all = extras.get()?;
                (!all.is_empty()).then(|| untracked(|| to_add(c, line, all)).into_element())
            }))
            .child(
                view()
                    .gap_3()
                    .child(ui::strong(|| t!("orders.note")))
                    .children((!offered.is_empty()).then(|| {
                        ui::row()
                            .flex_wrap()
                            .gap_2()
                            .children(offered.into_iter().map(move |says| {
                                let (shown, held) = (says.clone(), says.clone());
                                chip(
                                    icons::MESSAGE_SQUARE_TEXT,
                                    move || shown.clone(),
                                    computed(move || note.with(|n| parts(n).any(|p| p == held))),
                                    move || {
                                        note.update(|n| *n = toggled(n, &says));
                                        keep();
                                    },
                                )
                            }))
                    }))
                    .child(
                        ui::text_input(|| t!("orders.note"), note)
                            .placeholder(|| t!("orders.no_onion"))
                            .max_length(80)
                            .auto_focus(!ui::touch())
                            .on_submit(ui::entered(move |_| done())),
                    ),
            )
            .child(
                ui::row()
                    .justify_end()
                    .child(ui::button(Kind::Primary, || t!("common.done"), done)),
            ),
    )
}

fn parts(note: &str) -> impl Iterator<Item = &str> {
    note.split(',').map(str::trim).filter(|p| !p.is_empty())
}

/// "No onion, less spicy" without or with one of its parts.
fn toggled(note: &str, part: &str) -> String {
    let mut all: Vec<&str> = parts(note).filter(|p| *p != part).collect();
    if all.len() == parts(note).count() {
        all.push(part);
    }
    all.join(", ")
}

/// The extras that are on it, each with the way off.
fn on_it(c: Cart, line: CartLineId) -> impl IntoElement {
    let on = computed(move || {
        c.read(|v| {
            v.lines
                .iter()
                .filter(|l| l.extra_of == Some(line))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    });
    when(
        move || !on.with(Vec::is_empty),
        move || {
            ui::inset().px_4().py_2().child(each(
                move || on.get(),
                |l| l.line_id,
                move |l, _| {
                    let id = untracked(|| l.with(|l| l.line_id));
                    ui::row()
                        .gap_3()
                        .min_h(ui::row_height)
                        .child(
                            ui::body(move || {
                                l.with(|l| {
                                    format!(
                                        "+ {}  × {}",
                                        full_name(&l.name, &l.label),
                                        money::quantity(l.quantity)
                                    )
                                })
                            })
                            .flex_1(),
                        )
                        .child(ui::figure(move || l.with(|l| c.till.money(l.total))))
                        .child(ui::tool_button(
                            icons::X,
                            || t!("common.remove"),
                            move || c.remove(id),
                        ))
                },
            ))
        },
    )
}

fn to_add(c: Cart, line: CartLineId, products: Vec<ShelfProductDto>) -> impl IntoElement {
    let all = products.into_iter().flat_map(|p| p.variants);
    view().gap_3().child(ui::strong(|| t!("orders.extras"))).child(
        view()
            .grid()
            .grid_template_columns("repeat(auto-fill, minmax(150px, 1fr))")
            .gap(px(10.0))
            .children(all.map(move |v| {
                let (id, name) = (v.variant_id, full_name(&v.name, &v.label));
                let price = c.till.money(v.price);
                ui::choice_button(ui::Mark::Product(v.look), name.clone(), move || c.extra(line, id))
                    .accessibility_label(Some(SharedString::from(format!("{name} {price}"))))
                    .child(ui::caption(price).tabular_nums())
            })),
    )
}

// ---- a bill split between people ----

/// So many of each item go onto a bill of their own, which is paid at once.
pub fn split(c: Cart) -> impl IntoElement {
    // An extra goes where its item goes.
    let lines: Vec<CartLineDto> = c.lines().into_iter().filter(|l| l.extra_of.is_none()).collect();
    let picks = signal(vec![Quantity::ZERO; lines.len()]);
    let whole: Vec<Quantity> = lines.iter().map(|l| l.quantity).collect();
    let some = computed(move || picks.with(|p| p.iter().any(|q| !q.is_zero())));
    let all = {
        let whole = whole.clone();
        computed(move || picks.with(|p| *p == whole))
    };
    let ids: Vec<CartLineId> = lines.iter().map(|l| l.line_id).collect();
    let go = move || {
        let picks = picks.with_untracked(|p| {
            ids.iter()
                .zip(p)
                .filter(|(_, q)| !q.is_zero())
                .map(|(line_id, quantity)| PickDto {
                    line_id: *line_id,
                    quantity: *quantity,
                })
                .collect::<Vec<_>>()
        });
        c.split(picks);
    };
    ui::modal(
        || t!("orders.split_the_bill"),
        Width::Medium,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::muted(|| t!("orders.choose_what_goes_on_the_new_bill")))
            .child(
                ui::inset()
                    .px_4()
                    .py_2()
                    .children(lines.into_iter().enumerate().map(move |(at, l)| {
                        // What is weighed cannot be cut in two.
                        let step = if l.unit == Unit::Ea && l.scale_label.is_none() {
                            Quantity::from_milli(1000)
                        } else {
                            l.quantity
                        };
                        share(l, step, at, picks)
                    })),
            )
            .child(when(all, || {
                ui::banner(Tone::Neutral, || t!("orders.that_is_the_whole_bill"))
            }))
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(Kind::Primary, || t!("orders.pay_this_part"), go)
                    .disabled(move || !some.get() || all.get()),
            )),
    )
}

fn share(l: CartLineDto, step: Quantity, at: usize, picks: Signal<Vec<Quantity>>) -> impl IntoElement {
    let most = l.quantity;
    let now = computed(move || picks.with(|p| p[at]));
    let by = move |n: i64| {
        picks.update(|p| {
            let next = p[at].milli() + n * step.milli();
            p[at] = Quantity::from_milli(next.clamp(0, most.milli()));
        });
    };
    let name = full_name(&l.name, &l.label);
    ui::row()
        .gap_3()
        .py_2()
        .min_h(ui::row_height)
        .role(AccessibilityRole::Group)
        .label(SharedString::from(name.clone()))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::strong(name).number_of_lines(2))
                .children(l.note.map(ui::caption)),
        )
        .child(
            ui::round_button(
                ui::Round::Quiet,
                icons::MINUS,
                || t!("checkout.one_fewer"),
                move || by(-1),
            )
            .disabled(move || now.get().is_zero()),
        )
        .child(
            ui::figure(move || {
                t!(
                    "orders.n_of_all",
                    n = money::quantity(now.get()),
                    all = money::quantity(most)
                )
            })
            .min_w(px(64.0))
            .text_center(),
        )
        .child(
            ui::round_button(
                ui::Round::Soft,
                icons::PLUS,
                || t!("checkout.one_more"),
                move || by(1),
            )
            .disabled(move || now.get() == most),
        )
}

// ---- tickets that wait ----

/// Why a ticket is not on paper.
pub fn failure(why: &str) -> String {
    match why {
        "" => t!("receipts.did_it_print"),
        "no_printer" => t!("orders.its_printer_was_removed"),
        "paper_out" | "cover_open" | "disconnected" => crate::till::receipts::failure(Some(why)),
        _ => t!("orders.the_printer_refused_it"),
    }
}

/// The tickets the kitchen has not got: each can be printed, answered for, or let go.
pub fn waiting() -> impl IntoElement {
    let native = native();
    let settle = move |id, done: bool| {
        native.settle_ticket(id, done);
    };
    when(
        move || native.tickets.with(|t| !t.is_empty()),
        move || {
            view()
                .gap_2()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("orders.tickets_that_wait")))
                .child(ui::strong(|| t!("orders.tickets_that_wait")))
                .child(each(
                    move || {
                        native
                            .tickets
                            .with(|t| t.iter().take(5).cloned().collect::<Vec<_>>())
                    },
                    |t| t.ticket_id,
                    move |t, _| {
                        let (id, unsure) = untracked(|| t.with(|t| (t.ticket_id, t.status == "unknown")));
                        ui::row()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(160.0))
                                    .child(ui::body(move || {
                                        t.with(|t| {
                                            let place =
                                                t.table.as_ref().map(|n| self::table(n)).or_else(|| {
                                                    t.number.map(|n| t!("orders.order_n", n = n))
                                                });
                                            crate::words::joined([
                                                t.station.clone(),
                                                place.unwrap_or_default(),
                                            ])
                                        })
                                    }))
                                    .child(
                                        ui::caption(move || t.with(|t| t.items.join(", ")))
                                            .number_of_lines(2),
                                    )
                                    .child(ui::toned(Tone::Warning, move || {
                                        t.with(|t| {
                                            if t.status == "unknown" {
                                                t!("receipts.did_it_print")
                                            } else {
                                                failure(t.why.as_deref().unwrap_or("?"))
                                            }
                                        })
                                    })),
                            )
                            .children(unsure.then(|| {
                                ui::button(
                                    Kind::Secondary,
                                    || t!("receipts.printed"),
                                    move || settle(id, true),
                                )
                            }))
                            .child(ui::button(
                                Kind::Secondary,
                                || t!("receipts.print"),
                                move || settle(id, false),
                            ))
                            .children((!unsure).then(|| {
                                ui::tool_button(
                                    icons::X,
                                    || t!("receipts.let_it_go"),
                                    move || settle(id, true),
                                )
                            }))
                    },
                ))
        },
    )
}

/// An answer to a press that prints one thing.
pub fn told(c: Cart, printed: &api::device::PrintedDto, done: String) {
    use api::device::PrintedDto as P;
    match printed {
        P::Printed => c.till.notices.done(done),
        P::Failed { why } => c.till.notices.problem(crate::till::receipts::failure(Some(why))),
        P::Uncertain => c
            .till
            .notices
            .problem(t!("receipts.print_status_unknown_did_it_print")),
    }
}

/// The order's number in words, large, for the one who calls it out.
pub fn number(n: u32) -> View {
    view()
        .items_center()
        .px_4()
        .py_3()
        .rounded(px(20.0))
        .bg(move || theme().muted)
        .child(ui::muted(|| t!("orders.order_number")))
        .child(ui::big(move || n.to_string(), 44.0))
}

#[cfg(test)]
mod tests {
    use super::toggled;

    #[test]
    fn notes_to_choose_from_are_put_together() {
        assert_eq!(toggled("", "No onion"), "No onion");
        assert_eq!(toggled("No onion", "Less spicy"), "No onion, Less spicy");
        assert_eq!(toggled("No onion, Less spicy", "No onion"), "Less spicy");
        assert_eq!(toggled("well done , No onion", "No onion"), "well done");
    }
}
