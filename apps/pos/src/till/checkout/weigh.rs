//! Weighing: it starts at once and closes when the scale has settled. What the scale cannot do
//! is said plainly, with the way out: weigh again, or type the weight.

use super::cart::{Weigh, cart};
use crate::till::errors::{describe, trouble};
use crate::till::money;
use crate::ui::{self, Holds, Kind, Tone, Width};
use nsh_core::prelude::*;
use pos_domain::Quantity;
use pos_domain::catalog::Unit;
use pos_runtime::api::device::Trouble;

fn refusal(reason: &str, why: Option<Trouble>) -> String {
    match reason {
        "unstable" => t!("checkout.the_weight_did_not_settle_hold"),
        "zero" => t!("checkout.nothing_is_on_the_scale_put"),
        "negative" => t!("checkout.the_scale_reads_below_zero_zero"),
        "overload" => t!("checkout.too_heavy_for_the_scale_weigh"),
        "underload" => t!("checkout.the_scale_reads_below_its_range"),
        "no_scale" => t!("checkout.no_scale_is_set_up_on"),
        _ => trouble(why.unwrap_or(Trouble::NoAnswer)),
    }
}

pub fn weigh(what: Weigh) -> impl IntoElement {
    let c = cart();
    let busy = signal(false);
    let problem = signal(None::<String>);
    let typing = signal(false);
    let typed = signal(String::new());
    let title = what.name.clone();
    let unit = what.unit;
    let what = stored(what);
    // `None` reads the scale.
    let run = move |typed: Option<Quantity>| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        problem.set(None);
        spawn(async move {
            let item = what.with(|w| w.clone());
            let answer = c.weigh(&item, typed).await;
            busy.set(false);
            match answer {
                Ok(None) => {
                    c.close();
                    c.rest();
                }
                Ok(Some((reason, why))) => problem.set(Some(refusal(&reason, why))),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    run(None);
    let submit = move || match money::typed_quantity(&typed.get_untracked()).filter(|w| w.is_positive()) {
        Some(weight) => run(Some(weight)),
        None => problem.set(Some(t!("checkout.enter_a_weight_above_zero_e"))),
    };
    let label = move || {
        if unit == Unit::Kg {
            t!("checkout.weight_in_kg")
        } else {
            t!("checkout.weight_in_g")
        }
    };
    ui::modal(
        move || t!("checkout.weigh_name", name = title.clone()),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(when(
                move || busy.get(),
                || {
                    ui::row()
                        .gap_3()
                        .child(ui::loading().flex_grow(0.0))
                        .child(ui::body(|| t!("checkout.weighing_keep_the_item_still_on")).flex_1())
                },
            ))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Warning, p).into_element())
            }))
            .child(when(
                move || typing.get(),
                move || {
                    ui::field(
                        label,
                        ui::none,
                        ui::none,
                        ui::text_input(label, Holds::Quantity, typed)
                            .auto_focus(true)
                            .on_submit(ui::entered(move |_| submit())),
                    )
                },
            ))
            .child(
                ui::row()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(ui::button(Kind::Ghost, || t!("common.cancel"), move || c.close()))
                    .child(
                        when(
                            move || typing.get(),
                            move || {
                                ui::button(Kind::Primary, || t!("common.add"), submit)
                                    .disabled(move || busy.get())
                            },
                        )
                        .otherwise(move || {
                            ui::row()
                                .gap_2()
                                .child(
                                    ui::button(
                                        Kind::Secondary,
                                        || t!("checkout.type_the_weight"),
                                        move || {
                                            problem.set(None);
                                            typing.set(true);
                                        },
                                    )
                                    .disabled(move || busy.get()),
                                )
                                .child(
                                    ui::button(
                                        Kind::Primary,
                                        || t!("checkout.weigh_again"),
                                        move || run(None),
                                    )
                                    .disabled(move || busy.get()),
                                )
                        }),
                    ),
            ),
    )
}
