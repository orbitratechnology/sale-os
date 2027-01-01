//! The tables (POS-021): which are free, what the others owe and for how long they have been open.
//! A table with an order is a parked sale with the table's name, so it outlives a power cut.

use super::cart::{Ask, Cart, cart};
use super::order;
use crate::clock;
use crate::till::errors::describe;
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::api::sale::ParkedCartDto;
use pos_runtime::dto::BillGivenDto;

/// What stands at a table. One with two bills stands there twice.
#[derive(Debug, Clone, PartialEq)]
struct Spot {
    name: String,
    /// Which of the bills on this table it is, from 0.
    nth: usize,
    bill: Option<ParkedCartDto>,
    /// The order that is open on the till.
    here: bool,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The shop's tables in its order, then those somebody made up, each with its bills.
fn spots(tables: &[String], open: Option<&str>, parked: &[ParkedCartDto]) -> Vec<Spot> {
    let taken = parked.iter().filter_map(|p| p.order.table.as_deref()).chain(open);
    let mut names: Vec<&str> = Vec::new();
    for name in tables.iter().map(String::as_str).chain(taken) {
        if !names.iter().any(|n| same(n, name)) {
            names.push(name);
        }
    }
    let mut all = Vec::new();
    for name in names {
        let mut at: Vec<Spot> = Vec::new();
        let mut put = |bill: Option<&ParkedCartDto>, here: bool| {
            at.push(Spot {
                name: name.to_owned(),
                nth: at.len(),
                bill: bill.cloned(),
                here,
            });
        };
        if open.is_some_and(|o| same(o, name)) {
            put(None, true);
        }
        for p in parked {
            if p.order.table.as_deref().is_some_and(|t| same(t, name)) {
                put(Some(p), false);
            }
        }
        if at.is_empty() {
            at.push(Spot {
                name: name.to_owned(),
                nth: 0,
                bill: None,
                here: false,
            });
        }
        all.append(&mut at);
    }
    all
}

pub fn tables() -> impl IntoElement {
    let c = cart();
    let parked = signal(None::<Vec<ParkedCartDto>>);
    let problem = signal(None::<String>);
    let typed = signal(String::new());
    let moving = signal(false);
    spawn(async move {
        match c
            .till
            .ask(|s| async move { api::sale::cart_parked_list(&s).await })
            .await
        {
            Ok(found) => {
                c.set_parked(found.len());
                parked.set(Some(found));
            }
            Err(e) => problem.set(Some(describe(&e))),
        }
    });
    let open = computed(move || c.read(|v| v.order.table.clone()).flatten());
    let empty = computed(move || c.empty());
    let all = computed(move || {
        let names = c.till.preferences().tables;
        parked.with(|p| spots(&names, open.get().as_deref(), p.as_deref().unwrap_or_default()))
    });
    let press = move |spot: &Spot| {
        let name = spot.name.clone();
        if moving.get_untracked() {
            c.put_on(name);
        } else if spot.here {
            c.close();
        } else if let Some(bill) = &spot.bill {
            c.resume(bill.cart_id);
        } else if untracked(|| !empty.get() && open.with(Option::is_none)) {
            // They ordered first and sat down then.
            c.put_on(name);
        } else {
            c.open_table(name);
        }
    };
    let by_name = move || {
        let name = typed.with_untracked(|t| t.trim().to_owned());
        if name.is_empty() {
            return;
        }
        let found = untracked(|| all.with(|a| a.iter().find(|s| same(&s.name, &name)).cloned()));
        press(&found.unwrap_or(Spot {
            name,
            nth: 0,
            bill: None,
            here: false,
        }));
    };
    let others = computed(move || {
        parked.with(|p| {
            p.as_ref()
                .map_or(0, |p| p.iter().filter(|p| p.order.table.is_none()).count())
        })
    });
    ui::modal(
        || t!("orders.tables"),
        Width::Large,
        move || c.close(),
        view()
            .gap_4()
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(says(c, open, empty, moving))
            .child(
                when(
                    move || parked.with(Option::is_some) || problem.with(Option::is_some),
                    move || {
                        let roam = ui::Roam::new();
                        roam.area(view())
                            .grid()
                            .grid_template_columns("repeat(auto-fill, minmax(132px, 1fr))")
                            .gap(px(10.0))
                            .child(each(
                                move || all.get(),
                                |s| (s.name.clone(), s.nth),
                                move |spot, _| {
                                    let spot = computed(move || spot.get());
                                    roam.item(tile(c, spot, moving, press), move || spot.with(|s| s.here))
                                },
                            ))
                    },
                )
                .otherwise(ui::loading),
            )
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        ui::text_input(|| t!("orders.number_or_name"), Holds::Name(24), typed)
                            .placeholder(|| t!("orders.number_or_name"))
                            // A table's number and Enter are the fastest way there.
                            .auto_focus(!ui::touch())
                            .on_submit(ui::entered(move |_| by_name()))
                            .flex_1()
                            .min_w(px(180.0)),
                    )
                    .child(
                        ui::button(Kind::Secondary, || t!("orders.open_it"), by_name)
                            .disabled(move || typed.with(|t| t.trim().is_empty())),
                    )
                    .child(when(
                        move || others.get() > 0,
                        move || {
                            ui::icon_button(
                                Kind::Ghost,
                                icons::CIRCLE_PAUSE,
                                move || t!("checkout.parked_n", n = others.get()),
                                move || c.ask(Ask::Parked),
                            )
                        },
                    )),
            ),
    )
}

/// What a press on a table will do, where that is not opening it.
fn says(c: Cart, open: Memo<Option<String>>, empty: Memo<bool>, moving: Signal<bool>) -> impl IntoElement {
    when(
        move || open.with(Option::is_some),
        move || {
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(
                    ui::body(move || {
                        let name = open.get().unwrap_or_default();
                        if moving.get() {
                            t!("orders.where_does_table_name_move", table = order::table(&name))
                        } else {
                            t!("orders.table_name_is_open", table = order::table(&name))
                        }
                    })
                    .flex_1()
                    .min_w(px(200.0)),
                )
                .child(ui::button(
                    Kind::Secondary,
                    move || {
                        if moving.get() {
                            t!("common.cancel")
                        } else {
                            t!("orders.move_it")
                        }
                    },
                    move || moving.update(|m| *m = !*m),
                ))
                .child(when(
                    move || !moving.get(),
                    move || {
                        ui::button(
                            Kind::Secondary,
                            || t!("orders.off_the_table"),
                            move || c.put_on(String::new()),
                        )
                    },
                ))
        },
    )
    .otherwise(move || {
        when(
            move || !empty.get(),
            || ui::banner(Tone::Neutral, || t!("orders.choose_a_table_for_this_order")),
        )
    })
}

fn tile(
    c: Cart,
    spot: Memo<Spot>,
    moving: Signal<bool>,
    press: impl Fn(&Spot) + Copy + 'static,
) -> nsh_base::ButtonElement {
    let taken = computed(move || spot.with(|s| s.here || s.bill.is_some()));
    let here = computed(move || spot.with(|s| s.here));
    let owes = move || spot.with(|s| s.bill.as_ref().map(|b| c.till.money(b.total)));
    let since = move || {
        spot.with(|s| {
            s.bill
                .as_ref()
                .and_then(|b| clock::minutes_since(&b.opened_at))
                .map(lasting)
        })
    };
    let state = computed(move || {
        spot.with(|s| {
            let o = &s.bill.as_ref()?.order;
            // What the cook does not know comes first.
            if o.unsent > 0 && c.till.reads(|p| p.kitchen) {
                Some((Tone::Warning, t!("orders.not_sent")))
            } else {
                match o.bill? {
                    BillGivenDto::Right => Some((Tone::Good, t!("orders.bill_given"))),
                    BillGivenDto::Old => Some((Tone::Warning, t!("orders.bill_is_old"))),
                }
            }
        })
    });
    let name = move || {
        spot.with(|s| {
            if s.nth == 0 {
                s.name.clone()
            } else {
                format!("{} · {}", s.name, s.nth + 1)
            }
        })
    };
    let spoken = move || {
        let mut parts = vec![order::table(&name())];
        if here.get() {
            parts.push(t!("orders.open_now"));
        } else if let Some(owes) = owes() {
            parts.push(owes);
            parts.extend(since());
            parts.extend(state.get().map(|s| s.1));
        } else {
            parts.push(t!("orders.free"));
        }
        parts.join(", ")
    };
    ui::frameless(move || untracked(|| spot.with(|s| press(s))))
        .accessibility_label(move || Some(SharedString::from(spoken())))
        .items_start()
        .gap(px(2.0))
        .p_3()
        .min_h(px(104.0))
        .rounded(px(18.0))
        .border(px(1.5))
        .border_color(move || {
            if here.get() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || if taken.get() { ui::selected() } else { theme().card })
        // While an order moves, two of them at one table are allowed, but a free one is meant.
        .style_when(move || moving.get() && here.get(), |s| s.opacity(0.5))
        .child(
            ui::sized(ui::strong(name), 22.0)
                .font_weight(FontWeight::BOLD)
                .number_of_lines(1),
        )
        .child(dynamic(move || {
            Some(if here.get() {
                ui::caption(|| t!("orders.open_now")).into_element()
            } else if let Some(owes) = owes() {
                view()
                    .gap(px(4.0))
                    .items_start()
                    .child(ui::figure(owes).font_weight(FontWeight::SEMIBOLD))
                    .children(since().map(ui::caption))
                    .children(state.get().map(|(tone, says)| ui::toned(tone, says).text_sm()))
                    .into_element()
            } else {
                ui::caption(|| t!("orders.free")).into_element()
            })
        }))
}

/// "35 min", "1 h 20 min".
fn lasting(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => t!("orders.n_min", n = m),
        (h, m) => t!("orders.h_and_min", h = h, min = m),
    }
}

/// The way there, beside the search field.
pub fn how_many(c: Cart) -> String {
    match c.parked() {
        0 => t!("orders.tables"),
        n => t!("orders.tables_n", n = n),
    }
}

/// Opens the tables, or in a shop without them the parked sales.
pub fn or_parked(c: Cart) {
    c.ask(if untracked(|| order::has_tables(c)) {
        Ask::Tables
    } else {
        Ask::Parked
    });
}

#[cfg(test)]
mod tests {
    use super::{Spot, spots};
    use pos_domain::{CartId, Money, UuidV7Generator};
    use pos_runtime::api::sale::ParkedCartDto;
    use pos_runtime::dto::OrderDto;

    fn parked(table: Option<&str>) -> ParkedCartDto {
        ParkedCartDto {
            cart_id: CartId::generate(&UuidV7Generator),
            label: None,
            order: OrderDto {
                table: table.map(Into::into),
                ..OrderDto::default()
            },
            opened_at: String::new(),
            parked_at: String::new(),
            parked_by_name: String::new(),
            lines: 1,
            items: Vec::new(),
            total: Money::ZERO,
        }
    }

    #[test]
    fn every_bill_stands_at_its_table() {
        let tables = ["1", "2", "Garden"].map(str::to_owned);
        let all = spots(
            &tables,
            Some("garden"),
            &[
                parked(Some("2")),
                parked(None),
                parked(Some("2")),
                parked(Some("Roof")),
            ],
        );
        let seen: Vec<(&str, usize, bool, bool)> = all
            .iter()
            .map(
                |Spot {
                     name,
                     nth,
                     bill,
                     here,
                 }| (name.as_str(), *nth, bill.is_some(), *here),
            )
            .collect();
        assert_eq!(
            seen,
            [
                ("1", 0, false, false),
                ("2", 0, true, false),
                ("2", 1, true, false),
                ("Garden", 0, false, true),
                ("Roof", 0, true, false),
            ]
        );
    }
}
