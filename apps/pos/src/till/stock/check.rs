//! Checks the stock figures (E11-T06). What is on hand is a running total kept beside the
//! movements it comes from; this adds them up again and lists what differs. The owner can set the
//! figures to what the movements say, which is recorded in the audit log.

use crate::till::records::load;
use crate::till::shell::Command;
use crate::till::state::Till;
use crate::till::{money, words};
use crate::ui::{self, Brief, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::StockDriftDto;

pub fn check(store: Till, tabs: impl IntoElement) -> impl IntoElement {
    let drift = load(
        store,
        || (),
        |s, ()| async move { api::sale::stock_verify(&s).await },
    );
    let rebuilt = signal(None::<usize>);
    let asking = signal(false);
    let working = signal(false);
    let busy = move || drift.busy() || working.get();
    let wrong = move || drift.get().map_or(0, |d| d.len());
    let owner = Owner::current();
    let rebuild = move || {
        asking.set(false);
        working.set(true);
        owner.run(|| {
            spawn(async move {
                let answer = store
                    .ask(|s| async move { api::sale::stock_rebuild(&s).await })
                    .await;
                working.set(false);
                match answer {
                    Ok(was) => {
                        rebuilt.set(Some(was.len()));
                        // Checked again, so what shows is what the figures say now.
                        drift.again();
                    }
                    Err(e) => store.report(&e),
                }
            });
        });
    };
    ui::page(
        Command::Stock.mark(),
        || t!("common.stock"),
        tabs,
        ui::scroller().flex_1().child(
            view()
                .px(ui::edge)
                .py_4()
                .gap_4()
                .max_w(px(760.0))
                .child(ui::heading(|| t!("stock.check_stock_figures")))
                .child(ui::muted(|| t!("stock.stock_on_hand_is_kept_as")))
                .child(dynamic(move || {
                    rebuilt.get().map(|n| {
                        ui::banner(
                            Tone::Good,
                            if n == 1 {
                                t!("stock.1_stock_figure_was_rebuilt_from")
                            } else {
                                t!("stock.n_stock_figures_were_rebuilt_from", n = n)
                            },
                        )
                        .into_element()
                    })
                }))
                .child(drift.show(move |d| found(store, d)))
                .child(
                    ui::row()
                        .gap_2()
                        .child(
                            ui::icon_button(
                                Kind::Secondary,
                                icons::REFRESH_CW,
                                move || {
                                    if busy() {
                                        t!("common.checking")
                                    } else {
                                        t!("stock.check_again")
                                    }
                                },
                                move || {
                                    rebuilt.set(None);
                                    drift.again();
                                },
                            )
                            .disabled(busy),
                        )
                        .child(when(
                            move || store.owns() && wrong() > 0,
                            move || {
                                ui::button(
                                    Kind::Danger,
                                    || t!("stock.rebuild_stock_figures"),
                                    move || asking.set(true),
                                )
                                .disabled(busy)
                            },
                        )),
                )
                .child(when(
                    move || asking.get(),
                    move || confirm(untracked(wrong), move || asking.set(false), rebuild),
                )),
        ),
    )
}

fn found(store: Till, drift: &[StockDriftDto]) -> View {
    if drift.is_empty() {
        return ui::banner(Tone::Good, || t!("stock.all_stock_figures_match_their_history"));
    }
    let n = drift.len();
    let what = if n == 1 {
        t!("stock.1_stock_figure_does_not_match")
    } else {
        t!("stock.n_stock_figures_do_not_match", n = n)
    };
    let next = if store.owns() {
        t!("stock.rebuilding_sets_each_one_to_the")
    } else {
        t!("stock.only_the_owner_can_rebuild_them")
    };
    let or = |text: &str, none: String| {
        if text.is_empty() { none } else { text.to_owned() }
    };
    let items = drift
        .iter()
        .map(|d| Brief {
            mark: None,
            title: or(&d.item_name, t!("stock.unknown_item")),
            detail: words::joined([
                d.sku.clone().unwrap_or_default(),
                or(&d.location_name, t!("stock.unknown_location")),
                words::bucket(&d.bucket),
            ]),
            value: format!("{} {}", t!("stock.recorded"), money::quantity(d.recorded)),
            state: Some((
                Tone::Neutral,
                format!(
                    "{} {}",
                    t!("stock.from_history"),
                    money::quantity(d.from_movements)
                ),
            )),
        })
        .collect();
    view()
        .gap_3()
        .child(ui::banner(Tone::Warning, format!("{what} {next}")))
        .child(ui::lines(|| t!("stock.stock_figures_that_do_not_match"), items))
}

fn confirm(
    n: usize,
    close: impl Fn() + Copy + 'static,
    rebuild: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    ui::modal(
        || t!("stock.rebuild_stock_figures_2"),
        Width::Small,
        close,
        view()
            .gap_4()
            .child(ui::body(if n == 1 {
                t!("stock.1_stock_figure_will_be_set")
            } else {
                t!("stock.n_stock_figures_will_be_set", n = n)
            }))
            .child(ui::muted(|| t!("stock.sales_returns_and_stock_documents_are")))
            .child(ui::dialog_actions(
                close,
                ui::button(Kind::Danger, || t!("stock.rebuild"), rebuild),
            )),
    )
}
