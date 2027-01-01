//! When something at the counter does not work: a few steps anybody can take, the test that shows
//! whether they helped, and how to go on selling meanwhile. No till stands still for a device.

use super::cart::{Ask, Cart, cart};
use crate::till::errors::describe;
use crate::till::native::native;
use crate::till::receipts::failure;
use crate::till::state::Till;
use crate::ui::{self, Kind, Mark, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::api;
use pos_runtime::api::device::PrintedDto;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Printer,
    Drawer,
    Scanner,
    Scale,
    CardMachine,
}

impl What {
    const ALL: [Self; 5] = [
        Self::Printer,
        Self::Drawer,
        Self::Scanner,
        Self::Scale,
        Self::CardMachine,
    ];

    fn name(self) -> String {
        match self {
            Self::Printer => t!("trouble.the_receipt_does_not_print"),
            Self::Drawer => t!("trouble.the_drawer_does_not_open"),
            Self::Scanner => t!("trouble.a_code_does_not_scan"),
            Self::Scale => t!("trouble.the_scale_does_not_weigh"),
            Self::CardMachine => t!("trouble.the_card_machine_does_not_take"),
        }
    }

    fn mark(self) -> Mark {
        match self {
            Self::Printer => Mark::Icon(icons::PRINTER, Tint::Blue),
            Self::Drawer => Mark::Icon(icons::INBOX, Tint::Green),
            Self::Scanner => Mark::Icon(icons::SCAN_BARCODE, Tint::Violet),
            Self::Scale => Mark::Icon(icons::SCALE, Tint::Teal),
            Self::CardMachine => Mark::Icon(icons::CREDIT_CARD, Tint::Amber),
        }
    }

    /// What to look at, the likeliest first; the last says how to go on without it.
    fn steps(self) -> Vec<String> {
        match self {
            Self::Printer => vec![
                t!("trouble.printer_power"),
                t!("trouble.printer_paper"),
                t!("trouble.printer_cover"),
                t!("trouble.printer_meanwhile"),
            ],
            Self::Drawer => vec![
                t!("trouble.drawer_printer"),
                t!("trouble.drawer_cable"),
                t!("trouble.drawer_lock"),
                t!("trouble.drawer_meanwhile"),
            ],
            Self::Scanner => vec![
                t!("trouble.scanner_power"),
                t!("trouble.scanner_enter"),
                t!("trouble.scanner_meanwhile"),
            ],
            Self::Scale => vec![
                t!("trouble.scale_power"),
                t!("trouble.scale_zero"),
                t!("trouble.scale_meanwhile"),
            ],
            Self::CardMachine => vec![
                t!("trouble.card_declined"),
                t!("trouble.card_no_answer"),
                t!("trouble.card_wrong_amount"),
                t!("trouble.card_wrong_way"),
                t!("trouble.card_meanwhile"),
            ],
        }
    }
}

pub fn dialog() -> impl IntoElement {
    let c = cart();
    let about = signal(None::<What>);
    ui::modal(
        move || {
            about
                .get()
                .map_or_else(|| t!("trouble.something_does_not_work"), What::name)
        },
        Width::Small,
        move || c.close(),
        dynamic(move || {
            Some(match about.get() {
                None => untracked(|| choose(c, about)).into_element(),
                Some(what) => untracked(|| help(c, what, about)).into_element(),
            })
        }),
    )
}

fn choose(c: Cart, about: Signal<Option<What>>) -> impl IntoElement {
    let store = c.till;
    view()
        .gap_2()
        .children(What::ALL.map(|w| {
            ui::choice_button(w.mark(), move || w.name(), move || about.set(Some(w))).min_h(px(56.0))
        }))
        .child(
            ui::icon_button(
                Kind::Ghost,
                icons::LIFE_BUOY,
                || t!("checkout.save_diagnostics"),
                move || store.save_diagnostics(),
            )
            .self_start(),
        )
}

fn help(c: Cart, what: What, about: Signal<Option<What>>) -> impl IntoElement {
    let steps = what.steps();
    view()
        .gap_4()
        .child(
            view()
                .gap_3()
                .role(AccessibilityRole::List)
                .children(steps.into_iter().enumerate().map(|(i, says)| {
                    ui::row()
                        .items_start()
                        .gap_3()
                        .child(ui::strong(format!("{}.", i + 1)).w(px(22.0)).text_right())
                        .child(ui::body(says).flex_1())
                })),
        )
        .children(match what {
            What::Printer => Some(printer(c.till).into_element()),
            What::Drawer => Some(
                ui::button(
                    Kind::Secondary,
                    || t!("checkout.open_drawer"),
                    move || c.ask(Ask::NoSale),
                )
                .into_element(),
            ),
            _ => None,
        })
        .child(
            ui::icon_button(
                Kind::Ghost,
                icons::ARROW_LEFT,
                || t!("trouble.something_else"),
                move || about.set(None),
            )
            .self_start(),
        )
}

/// A test print, for who may set printers up, and the printer's new address where it is on the
/// network and does not answer.
fn printer(store: Till) -> impl IntoElement {
    let busy = signal(false);
    // Whether it went well, and what there is to say.
    let said = signal(None::<(bool, String)>);
    let found = signal(Vec::<(String, String)>::new());
    let run = move |what: Step| {
        if busy.get_untracked() {
            return;
        }
        batch(|| {
            busy.set(true);
            said.set(None);
            found.set(Vec::new());
        });
        store.start(async move {
            match what {
                Step::Test => {
                    let answer = store
                        .ask(|s| async move { api::device::printer_test(&s).await })
                        .await;
                    said.try_set(Some(match answer {
                        Ok(PrintedDto::Printed) => (true, t!("trouble.it_printed")),
                        Ok(PrintedDto::Failed { why }) => (false, failure(Some(&why))),
                        Ok(PrintedDto::Uncertain) => (false, t!("settings.the_printer_did_not_confirm")),
                        Err(e) => (false, describe(&e)),
                    }));
                }
                Step::Look => {
                    let answer = store
                        .ask(|s| async move { api::device::printer_look_for(&s).await })
                        .await;
                    match answer {
                        Ok(list) if list.is_empty() => {
                            said.try_set(Some((false, t!("trouble.no_printer_answers"))));
                        }
                        Ok(list) => {
                            found.try_set(
                                list.into_iter()
                                    .map(|p| {
                                        let model = p
                                            .identified
                                            .map(|i| {
                                                crate::till::words::joined(
                                                    [i.maker, i.model].into_iter().flatten(),
                                                )
                                            })
                                            .unwrap_or_default();
                                        (p.host, model)
                                    })
                                    .collect(),
                            );
                        }
                        Err(e) => {
                            said.try_set(Some((false, describe(&e))));
                        }
                    }
                }
            }
            busy.try_set(false);
        });
    };
    let take = move |host: String| {
        busy.set(true);
        let at = host.clone();
        store.approved(
            move |s, token| {
                let host = at.clone();
                async move { api::device::printer_use_address(&s, host, token).await }
            },
            move |answer| {
                busy.try_set(false);
                match answer {
                    Ok(_) => {
                        found.try_set(Vec::new());
                        said.try_set(Some((true, t!("trouble.printing_there_now"))));
                        native().look_for_waiting();
                    }
                    Err(e) if e.code == ErrorCode::ApprovalRequired => {}
                    Err(e) => {
                        said.try_set(Some((false, describe(&e))));
                    }
                }
            },
        );
    };
    view()
        .gap_3()
        .child(
            ui::row()
                .flex_wrap()
                .gap_2()
                .children(untracked(|| store.manages()).then(|| {
                    ui::button(
                        Kind::Secondary,
                        || t!("settings.test_print"),
                        move || run(Step::Test),
                    )
                    .disabled(move || busy.get())
                }))
                .children(on_network().then(|| {
                    ui::button(
                        Kind::Secondary,
                        move || {
                            if busy.get() {
                                t!("trouble.looking")
                            } else {
                                t!("trouble.look_for_it_on_the_network")
                            }
                        },
                        move || run(Step::Look),
                    )
                    .disabled(move || busy.get())
                })),
        )
        .child(dynamic(move || {
            said.get().map(|(good, says)| {
                ui::banner(if good { Tone::Good } else { Tone::Warning }, says).into_element()
            })
        }))
        .child(when(
            move || found.with(|f| !f.is_empty()),
            move || {
                view()
                    .gap_2()
                    .child(ui::strong(|| t!("trouble.these_answer_which_is_it")))
                    .child(each(
                        move || found.get(),
                        |(host, _)| host.clone(),
                        move |p: ReadSignal<(String, String)>, _| {
                            let (host, model) = p.get_untracked();
                            let says = crate::till::words::joined([host.clone(), model]);
                            ui::choice_button(Mark::Icon(icons::PRINTER, Tint::Blue), says, move || {
                                take(host.clone())
                            })
                            .disabled(move || busy.get())
                        },
                    ))
            },
        ))
}

#[derive(Clone, Copy)]
enum Step {
    Test,
    Look,
}

/// The till reaches its printer over the network.
fn on_network() -> bool {
    native()
        .printer
        .with_untracked(|p| p.as_ref().is_some_and(|p| p.adapter == "escpos_net"))
}
