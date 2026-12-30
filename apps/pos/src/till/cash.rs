//! The cash drawer (E15-T02): opened with a float, closed with a count, which is final. A
//! cashier counts blind: the runtime sends that role no expected cash and no difference.

use super::errors::describe;
use super::receipts::{self, Paper};
use super::records::load;
use super::state::{Screen, Till, till};
use super::words;
use crate::chart::{self, Part};
use crate::till::shell::Command;
use crate::ui::{self, Kind, Mark, Tone, Width, icons};
use nsh_core::LiveRegion;
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::catalog::Tint;
use pos_runtime::dto::{CashSessionDto, CashStateDto, ClosedCashDto, SessionTotalsDto};
use pos_runtime::{ApiError, api};
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Drawer {
    till: Till,
    /// What is typed as the float or the count.
    amount: Signal<String>,
    note: Signal<String>,
    /// Asks before closing, about this count.
    closing: Signal<Option<Money>>,
    parked: Signal<usize>,
    closed: Signal<Option<Rc<ClosedCashDto>>>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
}

impl Drawer {
    fn typed(self) -> Option<Money> {
        let amount = self
            .amount
            .with_untracked(|a| self.till.typed_money(if a.trim().is_empty() { "0" } else { a }));
        if amount.is_none() {
            self.problem.set(Some(t!("cash.enter_an_amount_e_g_100")));
        }
        amount
    }

    fn settle<T>(self, answer: Result<T, ApiError>, then: impl FnOnce(T)) {
        batch(|| {
            self.busy.set(false);
            self.closing.set(None);
            match answer {
                Ok(value) => {
                    self.problem.set(None);
                    self.amount.set(String::new());
                    then(value);
                }
                Err(e) => self.problem.set(Some(describe(&e))),
            }
        });
    }
}

pub fn drawer() -> impl IntoElement {
    let store = till();
    let d = Drawer {
        till: store,
        amount: signal(String::new()),
        note: signal(String::new()),
        closing: signal(None),
        parked: signal(0),
        closed: signal(None),
        problem: signal(None),
        busy: signal(false),
    };
    let state = load(
        store,
        || (),
        |s, ()| async move { api::cash::cash_session_current(&s).await },
    );
    spawn(async move {
        // Parked carts outlive the drawer's session, so closing warns about them (POS-012).
        if let Ok(parked) = store
            .ask(|s| async move { api::sale::cart_parked_list(&s).await })
            .await
        {
            d.parked.set(parked.len());
        }
    });
    let owner = Owner::current();
    let open = move || {
        let Some(float) = d.typed().filter(|_| !d.busy.get_untracked()) else {
            return;
        };
        d.busy.set(true);
        owner.run(|| {
            spawn(async move {
                let answer = store
                    .ask(|s| async move { api::cash::cash_session_open(&s, float).await })
                    .await;
                d.settle(answer, |_| state.again());
            });
        });
    };
    let close = move || {
        let Some(counted) = d.closing.get_untracked().filter(|_| !d.busy.get_untracked()) else {
            return;
        };
        d.busy.set(true);
        let note = Some(d.note.with_untracked(|n| n.trim().to_owned())).filter(|n| !n.is_empty());
        owner.run(|| {
            spawn(async move {
                let answer = store
                    .ask(|s| async move { api::cash::cash_session_close(&s, counted, note).await })
                    .await;
                d.settle(answer, |closed| d.closed.set(Some(Rc::new(closed))));
            });
        });
    };
    ui::page(
        Command::Drawer.mark(),
        || t!("common.cash_drawer"),
        view(),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                ui::scroller()
                    .flex_1()
                    .child(view().px(ui::edge).py_4().child(dynamic(move || {
                        match d.closed.get() {
                            Some(closed) => Some(untracked(|| finished(store, &closed)).into_element()),
                            None => Some(
                                state
                                    .show(move |now| match &now.session {
                                        Some(session) => ui::anew().child(running(d, now, session)),
                                        None => ui::anew().child(start(d, now, open)),
                                    })
                                    .into_element(),
                            ),
                        }
                    }))),
            )
            .child(when(
                move || d.closing.with(Option::is_some),
                move || confirm(d, close),
            )),
    )
}

/// The one figure of the page.
fn large(field: nsh_core::element::Input) -> nsh_core::element::Input {
    field.min_h(|| px(60.0)).text_size(|| px(24.0)).rounded(px(16.0))
}

/// Keys to count with. A phone brings its own.
fn pad(d: Drawer) -> impl IntoElement {
    when(
        || !ui::phone(),
        move || ui::number_pad(d.amount, || true, || if ui::low() { 46.0 } else { 54.0 }),
    )
}

/// The drawer is closed: the float opens it.
fn start(d: Drawer, now: &CashStateDto, open: impl Fn() + Copy + 'static) -> View {
    let currency = untracked(|| d.till.workspace().currency_code);
    let name = move || t!("cash.opening_float_currency", currency = currency);
    let needed = now.required;
    let last = signal(false);
    view()
        .gap_4()
        .w_full()
        .max_w(px(480.0))
        .self_center()
        .child(
            ui::card()
                .p_6()
                .gap_5()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("cash.open_the_drawer")))
                .child(if needed {
                    ui::banner(Tone::Warning, || {
                        format!(
                            "{} {}",
                            t!("cash.the_drawer_is_closed"),
                            t!("cash.sales_need_an_open_drawer_on")
                        )
                    })
                } else {
                    ui::marked(
                        icons::LOCK,
                        Tint::Slate,
                        ui::heading(|| t!("cash.the_drawer_is_closed")),
                    )
                })
                .child(ui::field(
                    name.clone(),
                    || Some(t!("cash.the_change_already_in_the_drawer")),
                    move || d.problem.get(),
                    large(ui::number_text(name, d.amount))
                        .placeholder(|| t!("cash.e_g_100_00"))
                        .auto_focus(true)
                        .on_submit(ui::entered(move |_| open())),
                ))
                .child(pad(d))
                .child(ui::main_button(|| t!("cash.open_drawer"), open).disabled(move || d.busy.get())),
        )
        .children(untracked(|| d.till.manages()).then(|| {
            view()
                .gap_4()
                .child(
                    ui::icon_button(
                        Kind::Ghost,
                        icons::RECEIPT,
                        move || {
                            if last.get() {
                                t!("cash.hide_last_z_summary")
                            } else {
                                t!("cash.last_z_summary")
                            }
                        },
                        move || last.update(|l| *l = !*l),
                    )
                    .self_start(),
                )
                .child(when(move || last.get(), || z(Paper::Z(None))))
        }))
}

fn z(paper: Paper) -> View {
    view()
        .gap_4()
        .child(receipts::controls(paper, false))
        .child(receipts::preview(paper))
}

/// The drawer is open: how it stands, and the count that closes it.
fn running(d: Drawer, now: &CashStateDto, s: &CashSessionDto) -> View {
    let store = d.till;
    let currency = untracked(|| store.workspace().currency_code);
    let name = move || t!("cash.counted_cash_currency", currency = currency);
    let ask = move || {
        if d.amount.with_untracked(|a| a.trim().is_empty()) {
            return;
        }
        if let Some(counted) = d.typed() {
            d.problem.set(None);
            d.closing.set(Some(counted));
        }
    };
    let wide = || window().width.0 >= 1000.0;
    let so_far = now
        .totals
        .as_ref()
        .zip(now.expected)
        .map(|(totals, expected)| standing(store, totals, expected));
    view()
        .gap_4()
        .style_when(wide, |s| s.flex_row().items_start())
        .child(
            ui::card()
                .p_5()
                .gap_4()
                .style_when(wide, |s| s.w(px(420.0)).flex_shrink(0.0))
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("cash.close_the_drawer")))
                .child(ui::marked(
                    icons::LOCK_OPEN,
                    Tint::Green,
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(ui::heading(|| t!("cash.the_drawer_is_open")))
                        .child(ui::caption(t!(
                            "cash.session_number_opened_time_by_name",
                            number = s.number,
                            time = s.opened_local,
                            name = s.opened_by_name,
                            amount = store.money(s.opening_float)
                        ))),
                ))
                .child(parked(d))
                .child(ui::field(
                    name.clone(),
                    ui::none,
                    move || d.problem.get(),
                    large(ui::number_text(name, d.amount))
                        .placeholder(|| t!("cash.count_the_drawer"))
                        .auto_focus(true)
                        .on_submit(ui::entered(move |_| ask())),
                ))
                .child(pad(d))
                .child(ui::field(
                    || t!("common.note_optional"),
                    ui::none,
                    ui::none,
                    ui::text_input(|| t!("common.note_optional"), d.note)
                        .max_length(200)
                        .on_submit(ui::entered(move |_| ask())),
                ))
                .child(
                    ui::main_button(|| t!("cash.close_drawer"), ask)
                        .disabled(move || d.busy.get() || d.amount.with(|a| a.trim().is_empty())),
                ),
        )
        .children(so_far.map(|v| v.style_when(wide, |s| s.flex_1().min_w(px(0.0)))))
}

fn parked(d: Drawer) -> impl IntoElement {
    dynamic(move || {
        let n = d.parked.get();
        (n > 0).then(|| {
            ui::banner(
                Tone::Warning,
                if n == 1 {
                    t!("cash.1_cart_is_parked_on_this")
                } else {
                    t!("cash.n_carts_are_parked_on_this", n = n)
                },
            )
            .into_element()
        })
    })
}

/// The session so far, for managers.
fn standing(store: Till, totals: &SessionTotalsDto, expected: Money) -> View {
    let refunds = store.money(totals.refunds_total);
    let paid: Vec<Part> = totals
        .tenders
        .iter()
        .map(|x| {
            Part::paid(
                x.kind,
                format!("{} ({})", words::tender(x.kind), x.count),
                x.amount,
            )
        })
        .collect();
    let exponent = untracked(|| store.workspace().currency_exponent);
    view()
        .gap_4()
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("cash.so_far")))
        .child(
            ui::row()
                .flex_wrap()
                .items_stretch()
                .gap_4()
                .child(ui::headline(
                    Mark::Icon(icons::BANKNOTE, Tint::Green),
                    t!("cash.expected_in_the_drawer"),
                    store.money(expected),
                    String::new(),
                ))
                .child(ui::headline(
                    Mark::Icon(icons::RECEIPT, Tint::Blue),
                    t!("common.sales_n", n = totals.sales_count),
                    store.money(totals.sales_total),
                    String::new(),
                ))
                .child(ui::headline(
                    Mark::Icon(icons::UNDO_2, Tint::Violet),
                    t!("cash.returns_n", n = totals.returns_count),
                    if totals.refunds_total.is_zero() {
                        refunds
                    } else {
                        words::less(&refunds)
                    },
                    String::new(),
                )),
        )
        .children(
            paid.iter()
                .any(|p| p.minor > 0)
                .then(|| chart::made_of(|| t!("reports.payment_mix"), &paid, exponent)),
        )
}

fn confirm(d: Drawer, close: impl Fn() + Copy + 'static) -> impl IntoElement {
    let amount = d.closing.get_untracked().unwrap_or_default();
    let cancel = move || d.closing.set(None);
    let act = element_ref();
    ui::focus_as_it_appears(act);
    ui::modal(
        || t!("cash.close_the_drawer_2"),
        Width::Small,
        cancel,
        view()
            .gap_4()
            .child(ui::body(t!(
                "cash.counted_amount_closing_is_final_the",
                amount = d.till.money(amount)
            )))
            .child(parked(d))
            .child(ui::dialog_actions(
                cancel,
                ui::button(Kind::Primary, || t!("cash.close_drawer"), close)
                    .element_ref(&act)
                    .disabled(move || d.busy.get()),
            )),
    )
}

/// Closed: what was counted, and for a manager how that compares, with the Z summary.
fn finished(store: Till, c: &ClosedCashDto) -> View {
    let counted = store.money(c.counted);
    let spoken = format!("{} {counted}", t!("cash.counted"));
    let compared = c.expected.zip(c.variance);
    let next = element_ref();
    ui::focus_as_it_appears(next);
    let card = ui::card()
        .p_6()
        .gap_5()
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("common.drawer_closed")))
        .child(ui::marked(
            icons::LOCK,
            Tint::Green,
            ui::heading(t!("cash.session_number_is_closed", number = c.session.number)),
        ))
        .child(
            view()
                .accessible(true)
                .accessibility_live_region(|| LiveRegion::Assertive)
                .label(SharedString::from(spoken))
                .child(ui::muted(|| t!("cash.counted")))
                .child(ui::big(move || counted.clone(), 44.0)),
        )
        .child(match compared {
            Some((expected, difference)) => {
                let (tone, says) = variance(store, difference);
                view()
                    .role(AccessibilityRole::Group)
                    .label(|| SharedString::from(t!("cash.count_against_expected")))
                    .child(ui::fact(|| t!("cash.expected"), store.money(expected)))
                    .child(
                        ui::row()
                            .justify_between()
                            .py(px(3.0))
                            .child(ui::strong(|| t!("cash.variance")))
                            .child(
                                ui::toned(tone, says)
                                    .tabular_nums()
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
            }
            None => view().child(ui::muted(|| t!("cash.a_manager_will_check_the_count"))),
        })
        .child(
            ui::main_button(|| t!("common.back_to_till"), move || store.go(Screen::Till)).element_ref(&next),
        );
    view()
        .gap_5()
        .w_full()
        .max_w(px(560.0))
        .self_center()
        .child(card)
        .children(untracked(|| store.manages()).then(|| z(Paper::Z(Some(c.session.cash_session_id)))))
}

fn variance(store: Till, difference: Money) -> (Tone, String) {
    let amount = store.money(Money::from_minor(difference.minor().saturating_abs()));
    if difference.is_zero() {
        (Tone::Good, t!("common.none"))
    } else if difference.is_negative() {
        (Tone::Danger, t!("cash.amount_short", amount = amount))
    } else {
        (Tone::Warning, t!("cash.amount_over", amount = amount))
    }
}
