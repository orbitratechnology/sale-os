//! A card payment on the terminal (PAY-009, PAY-010). The till follows the attempt until the
//! terminal answers. No answer is never taken for a refusal: someone looks at the terminal, and
//! says what happened.

use crate::till::errors::describe;
use crate::till::state::till;
use crate::ui::{self, Holds, Kind, Tone};
use nsh_core::{LiveRegion, prelude::*};
use pos_domain::CartId;
use pos_domain::Money;
use pos_runtime::api;
use pos_runtime::api::payment::{PaymentAttemptDto, ResolutionDto};
use std::rc::Rc;
use std::time::Duration;

const ASK_EVERY: Duration = Duration::from_secs(1);
/// After this many questions the till waits for the person instead.
const PATIENCE: u32 = 150;

pub fn terminal(
    cart: CartId,
    due: i64,
    currency: String,
    resume: Option<PaymentAttemptDto>,
    running: Signal<bool>,
    on_approved: impl Fn(&PaymentAttemptDto) + 'static,
) -> impl IntoElement {
    let store = till();
    let attempt = signal(resume);
    let amount = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);
    let slow = signal(false);
    let on_approved: Rc<dyn Fn(&PaymentAttemptDto)> = Rc::new(on_approved);

    // Follows an attempt until the terminal has answered.
    let follow = {
        let done = on_approved.clone();
        move |id| {
            let done = done.clone();
            spawn(async move {
                for n in 0.. {
                    timer(ASK_EVERY).await;
                    match store
                        .ask(move |s| async move { api::payment::payment_poll(&s, id).await })
                        .await
                    {
                        Ok(now) => {
                            if now.usable {
                                done(&now);
                                return;
                            }
                            let waiting = now.status == "pending";
                            attempt.set(Some(now));
                            if !waiting {
                                return;
                            }
                        }
                        Err(e) => problem.set(Some(describe(&e))),
                    }
                    if n >= PATIENCE {
                        slow.set(true);
                        return;
                    }
                }
            });
        }
    };
    if let Some(a) = attempt.get_untracked().filter(|a| a.status == "pending") {
        follow(a.attempt_id);
    }
    // Every other answer: an approval pays, a pending one is followed.
    let heard = {
        let follow = follow.clone();
        move |answer: Result<PaymentAttemptDto, pos_runtime::ApiError>| {
            busy.set(false);
            match answer {
                Ok(a) if a.usable => on_approved(&a),
                Ok(a) => {
                    if a.status == "pending" {
                        slow.set(false);
                        follow(a.attempt_id);
                    }
                    attempt.set(Some(a));
                }
                Err(e) => problem.set(Some(describe(&e))),
            }
        }
    };
    let heard: Rc<dyn Fn(_)> = Rc::new(heard);

    let start = {
        let heard = heard.clone();
        move || {
            if busy.get_untracked() {
                return;
            }
            let typed = amount.get_untracked();
            let minor = if typed.trim().is_empty() {
                Some(due)
            } else {
                store.typed_money(&typed).map(Money::minor)
            };
            let charge = match minor.filter(|m| *m > 0) {
                None => {
                    problem.set(Some(t!("checkout.enter_the_amount_to_charge")));
                    return;
                }
                Some(m) if m > due => {
                    problem.set(Some(t!("checkout.a_card_payment_cannot_be_more")));
                    return;
                }
                Some(m) => Money::from_minor(m),
            };
            batch(|| {
                busy.set(true);
                problem.set(None);
            });
            let heard = heard.clone();
            spawn(async move {
                heard(
                    store
                        .ask(move |s| async move { api::payment::payment_start(&s, cart, charge).await })
                        .await,
                );
            });
        }
    };
    let id = move || attempt.with_untracked(|a| a.as_ref().map(|a| a.attempt_id));
    let cancel = {
        let heard = heard.clone();
        move || {
            let Some(id) = id() else { return };
            busy.set(true);
            let heard = heard.clone();
            spawn(async move {
                heard(
                    store
                        .ask(move |s| async move { api::payment::payment_cancel(&s, id).await })
                        .await,
                );
            });
        }
    };
    let ask_again = {
        let heard = heard.clone();
        move || {
            let Some(id) = id() else { return };
            busy.set(true);
            let heard = heard.clone();
            spawn(async move {
                heard(
                    store
                        .ask(move |s| async move { api::payment::payment_poll(&s, id).await })
                        .await,
                );
            });
        }
    };

    let status = computed(move || {
        attempt.with(|a| a.as_ref().map_or_else(|| "none".to_owned(), |a| a.status.clone()))
    });
    effect(move || {
        let open = status.with(|s| matches!(s.as_str(), "pending" | "reconciliation_required"));
        running.set(open || busy.get());
    });
    cleanup(move || {
        running.try_set(false);
    });
    let label = {
        let (currency, amount) = (currency, store.money(Money::from_minor(due)));
        move || {
            t!(
                "checkout.amount_to_charge_currency_empty_the",
                currency = currency.clone(),
                amount = amount.clone()
            )
        }
    };
    view()
        .gap_4()
        .child(ui::strong(|| t!("checkout.card_on_terminal")))
        .child(dynamic(move || {
            problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .child(dynamic(move || {
            let status = status.get();
            let (start, cancel, ask_again, heard) =
                (start.clone(), cancel.clone(), ask_again.clone(), heard.clone());
            let label = label.clone();
            Some(untracked(|| match status.as_str() {
                "none" | "declined" | "cancelled" => {
                    let why = attempt.with(|a| a.as_ref().and_then(|a| a.reason.clone()));
                    let (enter, named) = (start.clone(), label.clone());
                    view()
                        .gap_4()
                        .children((status != "none").then(|| {
                            ui::banner(
                                Tone::Danger,
                                if status == "declined" {
                                    t!(
                                        "checkout.declined_reason",
                                        reason = why.unwrap_or_else(|| t!("checkout.by_the_card_issuer"))
                                    )
                                } else {
                                    t!("checkout.cancelled_nothing_was_charged")
                                },
                            )
                        }))
                        .child(ui::field(
                            label,
                            ui::none,
                            ui::none,
                            ui::text_input(named, store.amounts(), amount)
                                .auto_focus(true)
                                .on_submit(ui::entered(move |_| enter())),
                        ))
                        .child(
                            ui::main_button(
                                move || {
                                    if busy.get() {
                                        t!("checkout.sending")
                                    } else {
                                        t!("checkout.send_to_terminal")
                                    }
                                },
                                start,
                            )
                            .disabled(move || busy.get()),
                        )
                        .into_element()
                }
                "pending" => {
                    let sent =
                        attempt.with(|a| a.as_ref().map(|a| store.money(a.amount)).unwrap_or_default());
                    view()
                        .gap_4()
                        .accessibility_live_region(|| LiveRegion::Polite)
                        .child(
                            ui::row().gap_3().child(ui::loading().flex_grow(0.0)).child(
                                ui::body(t!("checkout.amount_sent_to_the_terminal_waiting", amount = sent))
                                    .flex_1(),
                            ),
                        )
                        .child(when(
                            move || slow.get(),
                            move || {
                                let again = ask_again.clone();
                                view()
                                    .gap_3()
                                    .child(ui::banner(Tone::Warning, || {
                                        t!("checkout.no_answer_yet_check_the_terminal")
                                    }))
                                    .child(ui::button(
                                        Kind::Secondary,
                                        || t!("checkout.ask_the_terminal_again"),
                                        again,
                                    ))
                            },
                        ))
                        .child(
                            ui::button(Kind::Secondary, || t!("checkout.cancel_on_terminal"), cancel)
                                .disabled(move || busy.get()),
                        )
                        .into_element()
                }
                "reconciliation_required" => {
                    unknown(attempt, busy, problem, ask_again, move |a| heard(a)).into_element()
                }
                "approved" => ui::body(|| t!("checkout.approved")).into_element(),
                "reversed" => ui::body(|| t!("checkout.the_payment_is_reversed")).into_element(),
                other => ui::body(t!(
                    "checkout.the_payment_is_status",
                    status = other.replace('_', " ")
                ))
                .into_element(),
            }))
        }))
}

/// The terminal did not say how it ended. A person does, with a reason; a cashier needs a manager.
fn unknown(
    attempt: Signal<Option<PaymentAttemptDto>>,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    ask_again: impl Fn() + Clone + 'static,
    heard: impl Fn(Result<PaymentAttemptDto, pos_runtime::ApiError>) + Clone + 'static,
) -> impl IntoElement {
    let store = till();
    // `Some(true)`: it was approved.
    let says = signal(None::<bool>);
    let reference = signal(String::new());
    let why = signal(String::new());
    let submit = move || {
        let reason = why.with_untracked(|w| w.trim().to_owned());
        let Some(id) = attempt.with_untracked(|a| a.as_ref().map(|a| a.attempt_id)) else {
            return;
        };
        let Some(approved) = says.get_untracked().filter(|_| !reason.is_empty()) else {
            return;
        };
        let resolution = ResolutionDto {
            outcome: if approved { "approved" } else { "declined" }.to_owned(),
            reference: Some(reference.with_untracked(|r| r.trim().to_owned()))
                .filter(|r| approved && !r.is_empty()),
        };
        batch(|| {
            busy.set(true);
            problem.set(None);
        });
        let heard = heard.clone();
        store.approved(
            move |s, token| {
                let (resolution, reason) = (resolution.clone(), reason.clone());
                async move { api::payment::payment_resolve(&s, id, resolution, reason, token).await }
            },
            move |answer| match answer {
                Err(e) if e.code == pos_domain::ErrorCode::ApprovalRequired => {
                    busy.try_set(false);
                }
                other => heard(other),
            },
        );
    };
    let reason = attempt.with_untracked(|a| a.as_ref().and_then(|a| a.reason.clone()));
    view()
        .gap_4()
        .child(ui::banner(
            Tone::Warning,
            format!(
                "{} {} {}",
                t!("checkout.outcome_unknown"),
                reason.unwrap_or_else(|| t!("checkout.the_terminal_did_not_confirm")),
                t!("checkout.the_card_may_have_been_charged")
            ),
        ))
        .child(
            when(
                move || says.with(Option::is_none),
                move || {
                    let again = ask_again.clone();
                    view()
                        .gap_2()
                        .child(
                            ui::button(Kind::Primary, || t!("checkout.ask_the_terminal_again"), again)
                                .disabled(move || busy.get()),
                        )
                        .child(ui::button(
                            Kind::Secondary,
                            || t!("checkout.it_was_approved"),
                            move || says.set(Some(true)),
                        ))
                        .child(ui::button(
                            Kind::Secondary,
                            || t!("checkout.it_was_not_charged"),
                            move || says.set(Some(false)),
                        ))
                },
            )
            .otherwise(move || {
                let (enter, press) = (submit.clone(), submit.clone());
                let slip = || t!("checkout.reference_from_the_slip_optional_never");
                let kept = || t!("checkout.reason_kept_in_the_audit_log");
                view()
                    .gap_4()
                    .child(when(
                        move || says.get() == Some(true),
                        move || {
                            ui::field(
                                slip,
                                ui::none,
                                ui::none,
                                ui::text_input(slip, Holds::Words(64), reference).auto_correct(false),
                            )
                        },
                    ))
                    .child(ui::field(
                        kept,
                        ui::none,
                        ui::none,
                        ui::text_input(kept, Holds::Words(200), why)
                            .auto_focus(true)
                            .on_submit(ui::entered(move |_| enter())),
                    ))
                    .child(
                        ui::row()
                            .justify_end()
                            .gap_2()
                            .child(ui::button(
                                Kind::Ghost,
                                || t!("common.back"),
                                move || says.set(None),
                            ))
                            .child(
                                ui::button(
                                    Kind::Primary,
                                    move || {
                                        if says.get() == Some(true) {
                                            t!("checkout.record_as_approved")
                                        } else {
                                            t!("checkout.record_as_not_charged")
                                        }
                                    },
                                    press,
                                )
                                .disabled(move || busy.get() || why.with(|w| w.trim().is_empty())),
                            ),
                    )
            }),
        )
}
