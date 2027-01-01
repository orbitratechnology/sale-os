//! The cash drawer (E15-T02): opened with a float, closed with a count, which is final. Meanwhile
//! cash goes to the safe, comes in or goes out without a sale. Counts are blind: the runtime sends
//! no expected cash while the drawer is open, unless the shop lets managers see it, and a cashier
//! never sees the difference.

use super::errors::describe;
use super::receipts::{self, Paper};
use super::records::load;
use super::state::{Screen, Till, till};
use super::words;
use crate::chart::{self, Part};
use crate::clock::moment;
use crate::till::shell::Command;
use crate::till::usual;
use crate::ui::{self, Holds, Kind, Mark, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::LiveRegion;
use nsh_core::prelude::*;
use pos_domain::cash::MovementKind;
use pos_domain::catalog::Tint;
use pos_domain::settlement::TenderKind;
use pos_domain::{ErrorCode, Money};
use pos_runtime::dto::{CashSessionDto, CashStateDto, ClosedCashDto, ReadTotalDto, SessionTotalsDto};
use pos_runtime::{ApiError, api};
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Drawer {
    till: Till,
    /// What is typed as the float or the count.
    amount: Signal<String>,
    note: Signal<String>,
    /// What the card machine and the bank's app say, for each way to pay that was used. Empty: not
    /// looked at.
    read: Signal<Vec<(TenderKind, Signal<String>)>>,
    /// Asks before closing, about this count.
    closing: Signal<Option<Count>>,
    parked: Signal<usize>,
    /// The way cash is about to move without a sale.
    moving: Signal<Option<MovementKind>>,
    closed: Signal<Option<Rc<ClosedCashDto>>>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
}

/// What was counted and read, before it is final.
#[derive(Debug, Clone, PartialEq)]
struct Count {
    cash: Money,
    read: Vec<ReadTotalDto>,
}

/// Where the total of a way to pay is read.
fn total_of(kind: TenderKind) -> String {
    match kind {
        TenderKind::Cash => t!("cash.counted"),
        TenderKind::CardExternal => t!("cash.total_of_the_card_machine"),
        TenderKind::QrExternal => t!("cash.qr_total_in_the_banks_app"),
        TenderKind::BankTransferExternal => t!("cash.transfers_in_the_banks_app"),
        TenderKind::OtherExternal => t!("cash.total_of_other_payments"),
    }
}

impl Drawer {
    /// What was typed for the other ways to pay; `None` where one of them is no amount.
    fn read(self) -> Option<Vec<ReadTotalDto>> {
        self.read.with_untracked(|all| {
            all.iter()
                .filter(|(_, typed)| typed.with_untracked(|t| !t.trim().is_empty()))
                .map(|(kind, typed)| {
                    let total = typed.with_untracked(|t| self.till.typed_money(t))?;
                    Some(ReadTotalDto { kind: *kind, total })
                })
                .collect()
        })
    }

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
        read: signal(Vec::new()),
        closing: signal(None),
        parked: signal(0),
        moving: signal(None),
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
        let Some(Count { cash: counted, read }) =
            d.closing.get_untracked().filter(|_| !d.busy.get_untracked())
        else {
            return;
        };
        d.busy.set(true);
        let note = Some(d.note.with_untracked(|n| n.trim().to_owned())).filter(|n| !n.is_empty());
        owner.run(|| {
            spawn(async move {
                let answer = store
                    .ask(move |s| async move { api::cash::cash_session_close(&s, counted, read, note).await })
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
            ))
            .child(dynamic(move || {
                d.moving
                    .get()
                    .map(|kind| untracked(|| move_cash(d, kind, move || state.again())).into_element())
            })),
    )
}

/// The one figure of the page.
fn large(field: nsh_core::element::Input) -> nsh_core::element::Input {
    field.min_h(|| px(60.0)).text_size(|| px(24.0)).rounded(px(16.0))
}

/// Keys to count with. A phone brings its own.
fn pad(amount: Signal<String>) -> impl IntoElement {
    when(
        || !ui::phone(),
        move || ui::number_pad(amount, || true, || if ui::low() { 46.0 } else { 54.0 }),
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
                    large(ui::text_input(name, d.till.amounts(), d.amount))
                        .placeholder(|| t!("cash.e_g_100_00"))
                        .auto_focus(true)
                        .on_submit(ui::entered(move |_| open())),
                ))
                .child(pad(d.amount))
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
        let Some(cash) = d.typed() else { return };
        let Some(read) = d.read() else {
            d.problem.set(Some(t!("cash.enter_an_amount_e_g_100")));
            return;
        };
        d.problem.set(None);
        d.closing.set(Some(Count { cash, read }));
    };
    // The card machine first: it is the one that stands there.
    let read: Vec<_> = [
        TenderKind::CardExternal,
        TenderKind::QrExternal,
        TenderKind::BankTransferExternal,
        TenderKind::OtherExternal,
    ]
    .into_iter()
    .filter(|k| now.to_check.contains(k))
    .map(|k| (k, signal(String::new())))
    .collect();
    d.read.set(read.clone());
    let some = !read.is_empty();
    let beside_it = read.clone();
    let wide = || window().width.0 >= 1000.0;
    let so_far = now
        .totals
        .as_ref()
        .zip(now.expected)
        .map(|(totals, expected)| standing(store, totals, expected));
    // Where there is width for it, beside the count, so that the button stays in view.
    let machines = when(
        move || some && wide(),
        move || ui::card().p_5().child(others(beside_it.clone(), ask)),
    );
    let beside = view()
        .gap_4()
        .child(machines)
        .child(moves(d, now))
        .children(so_far);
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
                    large(ui::text_input(name, d.till.amounts(), d.amount))
                        .placeholder(|| t!("cash.count_the_drawer"))
                        .auto_focus(true)
                        .on_submit(ui::entered(move |_| ask())),
                ))
                .child(pad(d.amount))
                .child(when(move || some && !wide(), move || others(read.clone(), ask)))
                .child(ui::field(
                    || t!("common.note_optional"),
                    ui::none,
                    ui::none,
                    ui::text_input(|| t!("common.note_optional"), Holds::Words(200), d.note)
                        .on_submit(ui::entered(move |_| ask())),
                ))
                .child(
                    ui::main_button(|| t!("cash.close_drawer"), ask)
                        .disabled(move || d.busy.get() || d.amount.with(|a| a.trim().is_empty())),
                ),
        )
        .child(beside.style_when(wide, |s| s.flex_1().min_w(px(0.0))))
}

/// The other ways to pay, to type what their machines say. "Cash" pressed for a card shows here on
/// the same evening, and not at the end of the month.
fn others(read: Vec<(TenderKind, Signal<String>)>, ask: impl Fn() + Copy + 'static) -> View {
    view()
        .gap_3()
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("cash.card_and_qr")))
        .child(
            view()
                .child(ui::heading(|| t!("cash.card_and_qr")))
                .child(ui::caption(|| t!("cash.type_what_they_say_or_leave"))),
        )
        .child(
            ui::row()
                .flex_wrap()
                .items_start()
                .gap_3()
                .children(read.into_iter().map(|(kind, typed)| {
                    let name = move || total_of(kind);
                    ui::field(
                        name,
                        ui::none,
                        ui::none,
                        ui::text_input(name, Holds::Count(100_000), typed)
                            .on_submit(ui::entered(move |_| ask())),
                    )
                    .flex_1()
                    .min_w(px(210.0))
                })),
        )
}

/// The ways cash moves without a sale: its picture, its name, and what it is for.
type Way = (MovementKind, ImageAsset, Tint, fn() -> String, fn() -> String);
const WAYS: [Way; 3] = [
    (
        MovementKind::Drop,
        icons::VAULT,
        Tint::Blue,
        || t!("cash.cash_to_the_safe"),
        || t!("cash.so_that_the_drawer_never_holds"),
    ),
    (
        MovementKind::PaidIn,
        icons::ARROW_DOWN_TO_LINE,
        Tint::Green,
        || t!("cash.paid_in"),
        || t!("cash.such_as_change_from_the_bank"),
    ),
    (
        MovementKind::PaidOut,
        icons::ARROW_UP_FROM_LINE,
        Tint::Amber,
        || t!("cash.paid_out"),
        || t!("cash.such_as_a_supplier_or_the"),
    ),
];

fn way(kind: MovementKind) -> Way {
    WAYS.into_iter().find(|w| w.0 == kind).unwrap_or(WAYS[0])
}

/// Cash that moves without a sale, and what has moved in this session.
fn moves(d: Drawer, now: &CashStateDto) -> View {
    let store = d.till;
    let moved = now.movements.iter().rev().map(|m| {
        let (_, mark, tint, name, _) = way(m.kind);
        let amount = store.money(m.amount);
        let amount = if m.kind == MovementKind::PaidIn {
            amount
        } else {
            words::less(&amount)
        };
        let who = [
            Some(moment(&m.made_at)),
            Some(m.made_by_name.clone()),
            m.reason.clone(),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        ui::row()
            .gap_3()
            .py_2()
            .accessible(true)
            .label(SharedString::from(format!("{} {amount} {who}", name())))
            .child(Mark::Icon(mark, tint).show(ui::Slot::Small))
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(ui::strong(name()))
                    .child(ui::caption(who).number_of_lines(2)),
            )
            .child(ui::figure(amount).font_weight(FontWeight::SEMIBOLD))
    });
    ui::card()
        .p_5()
        .gap_4()
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("cash.cash_without_a_sale")))
        .child(ui::heading(|| t!("cash.cash_without_a_sale")))
        .child(
            ui::row()
                .flex_wrap()
                .items_stretch()
                .gap_3()
                .children(WAYS.into_iter().map(|(kind, mark, tint, name, what_for)| {
                    ui::frameless(move || {
                        batch(|| {
                            d.problem.set(None);
                            d.moving.set(Some(kind));
                        });
                    })
                    .accessibility_label(move || Some(SharedString::from(name())))
                    .flex_1()
                    .min_w(px(170.0))
                    .p_3()
                    .gap_3()
                    .rounded(px(16.0))
                    .bg(move || theme().muted)
                    .hover(|s| s.bg(ui::selected))
                    .active(|s| s.scale(ui::PRESSED))
                    .child(Mark::Icon(mark, tint).show(ui::Slot::Small))
                    .child(view().child(ui::strong(name)).child(ui::caption(what_for)))
                })),
        )
        .children(
            (now.blind && untracked(|| store.manages()))
                .then(|| ui::caption(|| t!("cash.what_should_be_in_it_shows"))),
        )
        .children(moved)
}

/// How much, and what for. The drawer opens for it.
fn move_cash(d: Drawer, kind: MovementKind, then: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store = d.till;
    let (_, _, _, name, what_for) = way(kind);
    let currency = untracked(|| store.workspace().currency_code);
    let label = move || t!("cash.amount_currency", currency = currency);
    let (amount, reason) = (signal(String::new()), signal(String::new()));
    // The page behind keeps its own.
    let problem = signal(None::<(&'static str, String)>);
    let says = move |field: &'static str| {
        move || problem.with(|p| p.as_ref().filter(|p| p.0 == field).map(|p| p.1.clone()))
    };
    let close = move || d.moving.set(None);
    let needs_reason = kind != MovementKind::Drop;
    let go = move || {
        if d.busy.get_untracked() {
            return;
        }
        let much = amount
            .with_untracked(|a| store.typed_money(a))
            .filter(|m| m.minor() > 0);
        let why = reason.with_untracked(|r| r.trim().to_owned());
        let Some(much) = much else {
            problem.set(Some(("amount", t!("cash.enter_an_amount_e_g_100"))));
            return;
        };
        if needs_reason && why.is_empty() {
            problem.set(Some(("reason", t!("cash.say_what_the_money_is_for"))));
            return;
        }
        batch(|| {
            problem.set(None);
            d.busy.set(true);
        });
        store.approved(
            move |s, token| {
                let why = Some(why.clone()).filter(|w| !w.is_empty());
                async move { api::cash::cash_move(&s, kind, much, why, token).await }
            },
            move |answer| {
                d.busy.try_set(false);
                match answer {
                    Ok(_) => {
                        d.moving.try_set(None);
                        store.notices.done(t!(
                            "cash.what_amount_is_recorded",
                            what = name(),
                            amount = store.money(much)
                        ));
                        then();
                    }
                    // Nobody approved it; that is no fault.
                    Err(e) if e.code == ErrorCode::ApprovalRequired => {}
                    Err(e) => {
                        problem.try_set(Some(("reason", describe(&e))));
                    }
                }
            },
        );
    };
    ui::modal(
        name,
        Width::Small,
        close,
        view()
            .gap_4()
            .child(ui::muted(what_for))
            .child(ui::field(
                label.clone(),
                ui::none,
                says("amount"),
                large(ui::text_input(label, store.amounts(), amount))
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| go())),
            ))
            .child(pad(amount))
            .child(ui::field(
                move || {
                    if needs_reason {
                        t!("cash.what_the_money_is_for")
                    } else {
                        t!("common.note_optional")
                    }
                },
                ui::none,
                says("reason"),
                ui::text_input(|| t!("cash.what_the_money_is_for"), Holds::Words(200), reason)
                    .on_submit(ui::entered(move |_| go())),
            ))
            .children(needs_reason.then(|| {
                let all = if kind == MovementKind::PaidIn {
                    usual::PAID_IN
                } else {
                    usual::PAID_OUT
                };
                ui::usual(reason, usual::texts(all))
            }))
            .child(ui::dialog_actions(
                close,
                ui::button(Kind::Primary, || t!("common.save"), go).disabled(move || d.busy.get()),
            )),
    )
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
    let count = d.closing.get_untracked();
    let amount = count.as_ref().map(|c| c.cash).unwrap_or_default();
    let read = count.map(|c| c.read).unwrap_or_default();
    // What nobody looked at is said before it is final.
    let unread: Vec<String> = d.read.with_untracked(|all| {
        all.iter()
            .filter(|(kind, _)| !read.iter().any(|r| r.kind == *kind))
            .map(|(kind, _)| words::tender(*kind))
            .collect()
    });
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
            .children((!read.is_empty()).then(|| {
                view().children(
                    read.into_iter()
                        .map(|r| ui::fact(total_of(r.kind), d.till.money(r.total))),
                )
            }))
            .children(
                (!unread.is_empty())
                    .then(|| ui::muted(t!("cash.not_checked_kinds", kinds = unread.join(", ")))),
            )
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
        .children((!c.checked.is_empty()).then(|| {
            view()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("cash.card_and_qr")))
                .children(c.checked.iter().map(|x| {
                    let off = x.variance().unwrap_or_default();
                    let (tone, says) = against(store, off);
                    ui::row()
                        .justify_between()
                        .gap_3()
                        .py(px(3.0))
                        .child(
                            view()
                                .flex_1()
                                .child(ui::strong(words::tender(x.kind)))
                                .child(ui::toned(tone, says)),
                        )
                        .child(ui::figure(store.money(x.counted)))
                }))
        }))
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

/// How a machine's total compares with the till's.
fn against(store: Till, difference: Money) -> (Tone, String) {
    let amount = store.money(Money::from_minor(difference.minor().saturating_abs()));
    if difference.is_zero() {
        (Tone::Good, t!("cash.the_same_as_the_till"))
    } else if difference.is_negative() {
        (
            Tone::Danger,
            t!("cash.amount_less_than_the_till", amount = amount),
        )
    } else {
        (
            Tone::Warning,
            t!("cash.amount_more_than_the_till", amount = amount),
        )
    }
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
