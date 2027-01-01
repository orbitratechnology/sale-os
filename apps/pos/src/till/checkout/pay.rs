//! Taking the money (E10-T03), in the panel beside the cart. Cash that covers the rest finishes
//! the sale with one key; a card or a transfer is recorded by the person at the till and never
//! shown as approved by a provider (PAY-003). The runtime settles; what is worked out here is a
//! preview of the same whole-number arithmetic.

use super::cart::{Cart, Exchange, Paid, PayWay, cart};
use super::terminal::terminal;
use crate::till::errors::describe;
use crate::till::marks;
use crate::till::qr::qr;
use crate::till::receipts::{self, Paper};
use crate::till::state::Till;
use crate::till::sync_text;
use crate::ui::{self, Holds, Kind, Known, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::{LiveRegion, prelude::*};
use pos_domain::catalog::Tint;
use pos_domain::pricing::in_cash as rounded;
use pos_domain::settlement::TenderKind;
use pos_domain::{ErrorCode, Money, PaymentAttemptId};
use pos_runtime::api;
use pos_runtime::api::payment::{PaymentAttemptDto, TerminalTenderDto};
use pos_runtime::dto::{CartViewDto, CompletedReturnDto, CompletedSaleDto, TenderInputDto};

#[derive(Debug, Clone, PartialEq)]
struct Tender {
    id: u32,
    kind: TenderKind,
    amount: i64,
    reference: Option<String>,
    /// Approved on the card terminal.
    attempt: Option<PaymentAttemptId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Method {
    External(TenderKind),
    Terminal,
}

#[derive(Debug, Clone, PartialEq)]
struct Done {
    sale: CompletedSaleDto,
    returned: Option<CompletedReturnDto>,
}

fn method_name(kind: TenderKind) -> String {
    match kind {
        TenderKind::Cash => t!("common.cash"),
        TenderKind::CardExternal => t!("common.card_separate_terminal"),
        TenderKind::BankTransferExternal => t!("common.bank_transfer"),
        TenderKind::QrExternal => t!("checkout.qr_payment"),
        TenderKind::OtherExternal => t!("common.other"),
    }
}

/// Whether the cash field takes the keyboard by itself: a tablet's own would cover the number pad.
const TYPES_CASH: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// Notes people pay with, in whole units.
const NOTES: [i64; 10] = [1, 5, 10, 20, 50, 100, 500, 1000, 2000, 5000];

/// Three amounts someone is likely to hand over, never the exact one, which has its own button:
/// the smallest single note that covers it, and round amounts under it; the next note when there
/// is room for it.
fn quick_cash(due: i64, exponent: u8) -> Vec<i64> {
    let unit = 10_i64.pow(u32::from(exponent));
    if due <= 0 {
        return Vec::new();
    }
    let notes = NOTES.map(|n| n * unit);
    let up = |step: i64| (due / step + i64::from(due % step != 0)).saturating_mul(step);
    let mut round: Vec<_> = notes
        .into_iter()
        // Nobody adds a note worth next to nothing beside the amount.
        .filter(|note| note * 20 >= due)
        .map(up)
        .filter(|a| *a != due)
        .collect();
    round.sort_unstable();
    round.dedup();
    let singles: Vec<_> = notes.into_iter().filter(|note| *note > due).collect();
    if let Some(one) = singles.first() {
        round.retain(|a| a < one);
        round.drain(..round.len().saturating_sub(2));
        round.extend(singles);
    }
    round.truncate(3);
    round
}

/// Whether `given` has at least one note more than anybody would hand over for `due`: without its
/// largest note it would still be enough. Mostly a zero too many was typed.
fn note_too_many(given: i64, due: i64, exponent: u8) -> bool {
    let unit = 10_i64.pow(u32::from(exponent));
    let largest = NOTES.iter().rev().map(|n| n * unit).find(|n| *n <= given);
    due > 0 && largest.is_some_and(|note| given - note >= due)
}

#[derive(Clone, Copy)]
struct Pay {
    cart: Cart,
    till: Till,
    /// The cart as it was when payment began; it does not change while paying.
    view: Stored<CartViewDto>,
    exchange: Stored<Option<Exchange>>,
    /// Minor units from here on: a screen counts what is still due.
    total: i64,
    /// What cash is rounded to, or zero.
    step: i64,
    credit: i64,
    exponent: u8,
    tenders: Signal<Vec<Tender>>,
    next: Stored<u32>,
    method: Signal<Option<Method>>,
    /// An attempt on the terminal that has not ended.
    resume: Signal<Option<PaymentAttemptDto>>,
    has_terminal: Signal<bool>,
    /// The terminal has an attempt that has not ended.
    running: Signal<bool>,
    cash: Signal<String>,
    cash_field: ElementRef,
    problem: Signal<Option<String>>,
    /// Cash that is more than anybody hands over: is that right?
    odd: Signal<Option<i64>>,
    /// An exchange pays back more cash than the drawer should hold.
    lacking: Signal<bool>,
    busy: Signal<bool>,
    done: Signal<Option<Done>>,
}

impl Pay {
    fn money(self, minor: i64) -> String {
        self.till.money(Money::from_minor(minor))
    }

    fn paid(self) -> i64 {
        self.tenders
            .with(|t| t.iter().fold(0_i64, |sum, t| sum.saturating_add(t.amount)))
    }

    /// What it comes to when all of it is cash.
    fn in_cash(self, minor: i64) -> i64 {
        rounded(Money::from_minor(minor), Money::from_minor(self.step)).minor()
    }

    /// Cash that is given or taken for all of it is rounded; anything else is to the last unit.
    fn all_cash(self) -> bool {
        self.method.with(Option::is_none)
            && self
                .tenders
                .with(|t| t.iter().all(|t| t.kind == TenderKind::Cash))
    }

    fn due(self) -> i64 {
        let total = if self.all_cash() {
            self.in_cash(self.total)
        } else {
            self.total
        };
        (total - self.paid()).max(0)
    }

    /// What was typed as cash, where it is an amount.
    fn typed(self) -> Option<i64> {
        self.cash
            .with(|t| self.till.typed_money(t))
            .map(Money::minor)
            .filter(|m| *m > 0)
    }

    /// What a payment made elsewhere can be found by: the till, and the end of the cart's number.
    fn bill(self) -> String {
        let id = self.view.with(|v| v.cart_id.to_string());
        let end = id.get(id.len().saturating_sub(6)..).unwrap_or(&id).to_uppercase();
        format!("{}-{end}", self.till.workspace().register_code)
    }

    fn settles_exchange(self) -> bool {
        self.exchange.with(|e| e.is_some())
    }

    fn currency(self) -> String {
        self.till.workspace().currency_code
    }

    fn tender(
        self,
        kind: TenderKind,
        amount: i64,
        reference: Option<String>,
        attempt: Option<PaymentAttemptId>,
    ) -> Tender {
        let id = self.next.with(|n| {
            *n += 1;
            *n
        });
        Tender {
            id,
            kind,
            amount,
            reference,
            attempt,
        }
    }

    /// What the terminal approved, and what the cart holds: the payments nobody has to remember.
    fn as_recorded(self) -> Vec<Tender> {
        let mut all: Vec<Tender> = self
            .tenders
            .with_untracked(|t| t.iter().filter(|t| t.attempt.is_some()).cloned().collect());
        let held = untracked(|| self.cart.read(|c| c.payments.clone())).unwrap_or_default();
        all.extend(
            held.into_iter()
                .map(|p| self.tender(p.kind, p.amount.minor(), p.reference, None)),
        );
        all
    }

    /// Keeps `list` with the cart, where a lock, a step back or a power cut cannot lose it; `then`
    /// runs once it is safe.
    fn record(self, list: Vec<Tender>, then: impl FnOnce() + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        let cart_id = self.view.with(|v| v.cart_id);
        let revision = self.cart.revision();
        let held = by_hand(&list);
        self.till.start(async move {
            let answer =
                self.till
                    .ask(move |s| async move {
                        api::sale::cart_record_payments(&s, cart_id, revision, held).await
                    })
                    .await;
            self.busy.try_set(false);
            match answer {
                Ok(view) => {
                    self.cart.took(view);
                    self.tenders.try_set(list);
                    then();
                }
                Err(e) => {
                    self.problem.try_set(Some(describe(&e)));
                }
            }
        });
    }

    fn add_cash(self) {
        if self.busy.get_untracked() {
            return;
        }
        let typed = self.cash.get_untracked();
        let due = untracked(|| self.due());
        if due == 0 {
            self.problem
                .set(Some(t!("checkout.the_sale_is_already_paid_remove")));
            return;
        }
        // A barcode pasted or typed into the box would be a fortune in change.
        let digits = typed.len() >= 8 && typed.bytes().all(|b| b.is_ascii_digit());
        let fortune = self
            .till
            .typed_money(&typed)
            .is_none_or(|m| m.minor() / 100 > due);
        if digits && fortune {
            self.cash.set(String::new());
            self.problem
                .set(Some(t!("checkout.that_was_a_barcode_not_an_amount")));
            return;
        }
        let minor = if typed.trim().is_empty() {
            Some(due)
        } else {
            self.till.typed_money(&typed).map(Money::minor)
        };
        match minor.filter(|m| *m > 0) {
            // A likely slip is asked about before the sale is over.
            Some(minor) if note_too_many(minor, due, self.exponent) => self.odd.set(Some(minor)),
            Some(minor) => self.take_cash(minor),
            None => self.problem.set(Some(t!("checkout.enter_the_cash_received_e_g"))),
        }
    }

    fn take_cash(self, minor: i64) {
        if self.busy.get_untracked() {
            return;
        }
        let covers = minor >= untracked(|| self.due());
        let mut list = self.tenders.get_untracked();
        list.push(self.tender(TenderKind::Cash, minor, None, None));
        if covers {
            // The sale records it, in the same moment.
            batch(|| {
                self.cash.set(String::new());
                self.problem.set(None);
                self.tenders.set(list);
            });
            self.complete();
        } else {
            self.record(list, move || {
                self.cash.try_set(String::new());
            });
        }
    }

    /// A payment taken elsewhere. It is safe with the cart before anything else happens.
    fn take_elsewhere(self, kind: TenderKind, minor: i64, reference: Option<String>) {
        let mut list = self.tenders.get_untracked();
        list.push(self.tender(kind, minor, reference, None));
        self.record(list, move || {
            self.method.try_set(None);
            if untracked(|| self.due()) == 0 {
                self.complete();
            }
        });
    }

    /// A payment that was not taken after all, or was given back.
    fn remove(self, id: u32) {
        let mut list = self.tenders.get_untracked();
        list.retain(|t| t.id != id);
        self.record(list, move || {
            // The button that had the keyboard is gone with the payment.
            if TYPES_CASH && self.method.get_untracked().is_none() {
                self.cash_field.focus();
            }
        });
    }

    fn choose(self, way: PayWay) {
        let closed = self.busy.get_untracked() || self.running.get_untracked();
        if closed || untracked(|| self.due()) == 0 && self.method.get_untracked().is_none() {
            return;
        }
        let terminal = untracked(|| self.has_terminal.get()) && !self.settles_exchange();
        let to = match way {
            PayWay::Cash => None,
            PayWay::Card if terminal => Some(Method::Terminal),
            PayWay::Card | PayWay::CardByHand => Some(Method::External(TenderKind::CardExternal)),
            PayWay::Transfer => Some(Method::External(TenderKind::BankTransferExternal)),
            PayWay::Qr => Some(Method::External(TenderKind::QrExternal)),
            PayWay::Other => Some(Method::External(TenderKind::OtherExternal)),
        };
        batch(|| {
            self.problem.set(None);
            self.method.set(to);
        });
    }

    fn complete(self) {
        self.complete_from(false);
    }

    /// `beyond`: someone sees that the cash an exchange pays back is there, although the drawer
    /// should not hold it.
    fn complete_from(self, beyond: bool) {
        if self.busy.get_untracked() {
            return;
        }
        let list = self.tenders.get_untracked();
        let others = by_hand(&list);
        let on_terminal: Vec<_> = list
            .into_iter()
            .filter_map(|t| {
                Some(TerminalTenderDto {
                    attempt_id: t.attempt?,
                    amount: Money::from_minor(t.amount),
                })
            })
            .collect();
        let (cart_id, revision) = (self.view.with(|v| v.cart_id), self.cart.revision());
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
            self.lacking.set(false);
        });
        let Some(back) = self.exchange.with(|e| e.clone()) else {
            let till = self.till;
            till.start(async move {
                let answer = till
                    .ask(move |s| async move {
                        let on_terminal = Some(on_terminal).filter(|t| !t.is_empty());
                        api::sale::checkout_complete(&s, cart_id, revision, others, on_terminal).await
                    })
                    .await;
                self.finish(answer.map(|sale| Done { sale, returned: None }));
            });
            return;
        };
        if !on_terminal.is_empty() {
            batch(|| {
                self.busy.set(false);
                self.problem
                    .set(Some(t!("checkout.an_exchange_cannot_be_settled_on")));
            });
            return;
        }
        self.till.approved(
            move |s, token| {
                let (back, others) = (back.clone(), others.clone());
                async move {
                    api::sale::exchange_complete(
                        &s,
                        back.sale,
                        back.lines,
                        back.reason,
                        back.note,
                        Vec::new(),
                        beyond,
                        token,
                        cart_id,
                        revision,
                        others,
                    )
                    .await
                }
            },
            move |answer| {
                self.finish(answer.map(|x| Done {
                    sale: x.sale,
                    returned: Some(x.ret),
                }));
            },
        );
    }

    fn finish(self, answer: Result<Done, pos_runtime::ApiError>) {
        match answer {
            Ok(done) => {
                let paid = Paid {
                    total: done.sale.total,
                    change: done.sale.change,
                    order: done
                        .sale
                        .order
                        .as_ref()
                        .filter(|o| o.table.is_none())
                        .and_then(|o| o.number),
                };
                // The sale is recorded whether or not this panel is still there to show it.
                if self.done.try_set(Some(done)) {
                    self.busy.set(false);
                    self.cart.sold(paid);
                } else {
                    self.cart.reload();
                }
            }
            Err(e) => {
                self.busy.try_set(false);
                // Cash that was to finish the sale is still in the cashier's hand.
                self.tenders.try_set(self.as_recorded());
                if e.code == ErrorCode::CartRevisionMismatch {
                    self.cart.reload();
                }
                if e.code != ErrorCode::ApprovalRequired {
                    self.lacking.try_set(e.code == ErrorCode::CashNotInDrawer);
                    self.problem.try_set(Some(describe(&e)));
                }
            }
        }
    }

    /// Escape and the arrow: out of a method, then back to the cart.
    fn back(self) {
        if self.busy.get_untracked() {
            return;
        }
        if self.method.get_untracked().is_some() {
            batch(|| {
                self.method.set(None);
                self.problem.set(None);
            });
        } else {
            self.cart.back_to_cart();
        }
    }

    /// What the terminal has already approved counts; what it has not answered is taken up again.
    fn read_terminal(self) {
        let cart_id = self.view.with(|v| v.cart_id);
        spawn(async move {
            let Ok(attempts) = self
                .till
                .ask(move |s| async move { api::payment::payment_attempts(&s, cart_id).await })
                .await
            else {
                return; // no terminal is set up
            };
            batch(|| {
                self.has_terminal.set(true);
                for a in attempts.iter().filter(|a| a.usable) {
                    self.count_attempt(a);
                }
                let open = attempts
                    .into_iter()
                    .find(|a| matches!(a.status.as_str(), "pending" | "reconciliation_required"));
                if let Some(open) = open {
                    self.resume.set(Some(open));
                    self.method.set(Some(Method::Terminal));
                }
            });
        });
    }

    fn count_attempt(self, a: &PaymentAttemptDto) {
        let known = self
            .tenders
            .with_untracked(|t| t.iter().any(|t| t.attempt == Some(a.attempt_id)));
        if !known {
            let tender = self.tender(
                TenderKind::CardExternal,
                a.amount.minor(),
                a.provider_ref.clone(),
                Some(a.attempt_id),
            );
            self.tenders.update(|t| t.push(tender));
        }
    }

    /// The customer has just paid on the terminal.
    fn approved(self, a: &PaymentAttemptDto) {
        batch(|| {
            self.count_attempt(a);
            self.resume.set(None);
            self.method.set(None);
        });
        if untracked(|| self.due()) == 0 {
            self.complete();
        }
    }
}

/// The payments the operator recorded, as the runtime takes them. The terminal's are its own.
fn by_hand(list: &[Tender]) -> Vec<TenderInputDto> {
    list.iter()
        .filter(|t| t.attempt.is_none())
        .map(|t| TenderInputDto {
            kind: t.kind,
            amount: Money::from_minor(t.amount),
            reference: t.reference.clone(),
        })
        .collect()
}

pub fn pay() -> impl IntoElement {
    let c = cart();
    let Some(view_now) = untracked(|| c.view()) else {
        return view().into_element();
    };
    let exchange = untracked(|| c.exchange());
    let items = view_now.total.minor();
    let credit = exchange.as_ref().map_or(0, |e| e.credit.minor());
    let p = Pay {
        cart: c,
        till: c.till,
        exponent: view_now.currency_exponent,
        step: view_now.cash_step.minor(),
        total: (items - credit).max(0),
        credit,
        view: stored(view_now),
        exchange: stored(exchange),
        tenders: signal(Vec::new()),
        next: stored(0),
        method: signal(None),
        resume: signal(None),
        has_terminal: signal(false),
        running: signal(false),
        cash: signal(String::new()),
        cash_field: element_ref(),
        problem: signal(None),
        odd: signal(None),
        lacking: signal(false),
        busy: signal(false),
        done: signal(None),
    };
    p.tenders.set(p.as_recorded());
    c.on_step_back(move || p.back());
    c.on_pay_with(move |way| p.choose(way));
    c.hold_scans(move || {
        if p.running.get() || p.busy.get() {
            Some(t!("checkout.finish_the_card_payment_then_scan"))
        } else if !p.tenders.with(Vec::is_empty) {
            Some(t!("checkout.money_is_recorded_go_back_to_add"))
        } else if p.settles_exchange() {
            Some(t!("checkout.go_back_to_the_cart_then_scan"))
        } else {
            None
        }
    });
    p.read_terminal();
    if !p.settles_exchange() {
        // The customer's display. A missing or broken one never gets in the way.
        c.till.start(async move {
            let _ = c
                .till
                .ask(|s| async move { api::device::display_show_total(&s).await })
                .await;
        });
    }
    view()
        .flex_1()
        .min_h(px(0.0))
        .role(AccessibilityRole::Region)
        .label(|| SharedString::from(t!("common.payment")))
        .child(
            when(
                move || p.done.with(Option::is_some),
                move || dynamic(move || p.done.get().map(|d| untracked(|| completed(p, &d)))),
            )
            .otherwise(move || taking(p)),
        )
        .into_element()
}

fn taking(p: Pay) -> impl IntoElement {
    let external = computed(move || p.method.with(Option::is_some));
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(phone_bar(
            ui::row()
                .min_h(px(64.0))
                .gap_2()
                .px_3()
                .child(
                    ui::tool_button(
                        icons::ARROW_LEFT,
                        || t!("checkout.back_to_cart"),
                        move || p.cart.back_to_cart(),
                    )
                    .disabled(move || p.busy.get()),
                )
                .child(
                    ui::heading(move || {
                        if p.settles_exchange() {
                            t!("checkout.settle_the_exchange")
                        } else {
                            t!("common.payment")
                        }
                    })
                    .text_xl()
                    .flex_1(),
                )
                .children(ui::key("escape")),
        ))
        .child(
            ui::scroller().flex_1().child(
                view()
                    .px_4()
                    .pb_2()
                    .gap(|| px(if ui::low() { 12.0 } else { 16.0 }))
                    .child(due(p))
                    .child(dynamic(move || {
                        p.problem
                            .get()
                            .map(|says| ui::banner(Tone::Danger, says).into_element())
                    }))
                    .child(when(
                        move || p.lacking.get(),
                        move || {
                            ui::button(
                                Kind::Secondary,
                                || t!("returns.the_cash_is_there_refund"),
                                move || p.complete_from(true),
                            )
                            .disabled(move || p.busy.get())
                        },
                    ))
                    .child(when(move || external.get() || p.due() > 0, move || ways(p)))
                    .child(dynamic(move || {
                        let method = p.method.get();
                        Some(untracked(|| match method {
                            Some(Method::External(kind)) => external_payment(p, kind).into_element(),
                            Some(Method::Terminal) => terminal(
                                p.view.with(|v| v.cart_id),
                                p.due(),
                                p.currency(),
                                p.resume.get(),
                                p.running,
                                move |a| p.approved(a),
                            )
                            .into_element(),
                            None => when(move || p.due() > 0, move || cash(p)).into_element(),
                        }))
                    })),
            ),
        )
        .child(dynamic(move || {
            p.odd
                .get()
                .map(|given| untracked(|| odd_cash(p, given)).into_element())
        }))
        // Where Pay was: pressing the same place twice takes the exact amount in cash.
        .child(when(
            move || !external.get(),
            move || view().px_4().pt_2().pb_4().child(finishes(p)),
        ))
}

/// More was typed than anybody hands over. Enter goes back to the number: pressed out of habit, it
/// must not wave a slip through.
fn odd_cash(p: Pay, given: i64) -> impl IntoElement {
    let back = move || {
        p.odd.set(None);
        p.cash_field.focus();
    };
    let act = element_ref();
    ui::focus_as_it_appears(act);
    let (amount, change) = (p.money(given), p.money(given - p.due()));
    let yes = amount.clone();
    ui::modal(
        || t!("checkout.is_that_right"),
        Width::Small,
        back,
        view()
            .gap_4()
            .child(ui::body(t!(
                "checkout.amount_was_typed_that_gives_change",
                amount = amount,
                due = p.money(p.due()),
                change = change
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
                            p.odd.set(None);
                            p.take_cash(given);
                        },
                    ))
                    .child(
                        ui::button(Kind::Primary, || t!("checkout.type_it_again"), back).element_ref(&act),
                    ),
            ),
    )
}

/// On a phone the panel is the whole screen, and keeps clear of what the phone has on top.
fn phone_bar(content: View) -> impl IntoElement {
    if untracked(ui::phone) {
        ui::bar(content).into_element()
    } else {
        content.into_element()
    }
}

/// What is still to be paid, with what was paid already.
fn due(p: Pay) -> impl IntoElement {
    let left = computed(move || p.due());
    let items = p.view.with(|v| v.total);
    let give_back = p.in_cash((p.credit - items.minor()).max(0));
    let receipt = p.exchange.with(|e| e.as_ref().map(|e| e.receipt_number.clone()));
    let row = |name: String, amount: String| {
        ui::row()
            .justify_between()
            .gap_3()
            .child(ui::muted(name).flex_shrink(1.0))
            .child(ui::figure(amount).font_weight(FontWeight::SEMIBOLD))
    };
    ui::inset()
        .rounded(px(18.0))
        .px_4()
        .py(|| px(if ui::low() { 8.0 } else { 14.0 }))
        .gap_2()
        // What came back pays first.
        .children(receipt.map(|receipt| {
            view()
                .gap(px(6.0))
                .child(row(t!("checkout.new_items"), p.till.money(items)))
                .child(row(
                    t!("checkout.returned_receipt", receipt = receipt),
                    format!("−{}", p.money(p.credit)),
                ))
                .child(ui::dashes())
        }))
        .child(
            view()
                .items_center()
                .child(ui::muted(move || {
                    if give_back > 0 {
                        t!("checkout.give_back_cash")
                    } else if p.tenders.with(Vec::is_empty) {
                        t!("checkout.total_due_currency", currency = p.currency())
                    } else {
                        t!("checkout.still_due")
                    }
                }))
                .child(ui::big(
                    move || {
                        if give_back > 0 {
                            p.money(give_back)
                        } else {
                            p.money(left.get())
                        }
                    },
                    48.0,
                )),
        )
        .child(when(
            move || p.all_cash() && p.in_cash(p.total) != p.total,
            move || {
                ui::caption(move || t!("checkout.rounded_from_amount", amount = p.money(p.total)))
                    .text_center()
            },
        ))
        .child(each(move || p.tenders.get(), |t| t.id, move |t, _| taken(p, t)))
}

/// One payment that was taken.
fn taken(p: Pay, t: ReadSignal<Tender>) -> impl IntoElement {
    let what = move || t.with(|t| method_name(t.kind));
    let amount = move || t.with(|t| p.money(t.amount));
    ui::row()
        .gap_3()
        .min_h(px(52.0))
        .child(untracked(|| t.with(|t| marks::tender(t.kind))).show(ui::Slot::Small))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::strong(what).number_of_lines(1))
                .child(when(
                    move || t.with(|t| t.kind != TenderKind::Cash),
                    move || {
                        ui::caption(move || {
                            t.with(|t| {
                                let who = if t.attempt.is_some() {
                                    t!("checkout.approved_by_terminal")
                                } else {
                                    t!("common.externally_confirmed_by_operator")
                                };
                                match &t.reference {
                                    Some(r) => format!("{who} · {r}"),
                                    None => who,
                                }
                            })
                        })
                    },
                )),
        )
        .child(ui::figure(amount).font_weight(FontWeight::SEMIBOLD))
        .child(when(
            // Money already taken by the terminal is reversed there, not here.
            move || t.with(|t| t.attempt.is_none()),
            move || {
                ui::tool_button(
                    icons::X,
                    move || t!("checkout.remove_what_amount", what = what(), amount = amount()),
                    move || {
                        p.remove(t.with_untracked(|t| t.id));
                    },
                )
                .disabled(move || p.busy.get())
            },
        ))
}

/// The large button at the bottom: the exact amount, what was typed, or the end.
fn finishes(p: Pay) -> impl IntoElement {
    let covered = computed(move || p.due() == 0);
    when(covered, move || {
        let here = element_ref();
        ui::focus_as_it_appears(here);
        ui::main_button(
            move || {
                if p.settles_exchange() {
                    t!("checkout.complete_exchange")
                } else {
                    t!("checkout.complete_sale")
                }
            },
            move || p.complete(),
        )
        .element_ref(&here)
        .disabled(move || p.busy.get())
    })
    .otherwise(move || {
        ui::main_button(
            move || match p.typed() {
                Some(typed) => t!("checkout.take_amount", amount = p.money(typed)),
                None => t!("checkout.exact_amount", amount = p.money(p.due())),
            },
            move || p.add_cash(),
        )
        .child(ui::icon(icons::BANKNOTE, move || theme().primary_foreground))
        .disabled(move || p.busy.get())
    })
}

/// Every way to pay, side by side. Cash is there first, because it is the most common.
/// A way to pay in one word, for a small button.
pub fn short_way(kind: TenderKind) -> String {
    match kind {
        TenderKind::Cash => t!("common.cash"),
        TenderKind::CardExternal => t!("checkout.card"),
        TenderKind::BankTransferExternal => t!("checkout.transfer"),
        TenderKind::QrExternal => t!("checkout.qr"),
        TenderKind::OtherExternal => t!("common.other"),
    }
}

#[derive(Clone, Copy)]
enum Short {
    Way(TenderKind),
    Terminal,
}

impl Short {
    fn says(self) -> String {
        match self {
            Self::Way(kind) => short_way(kind),
            Self::Terminal => t!("checkout.terminal"),
        }
    }
}

fn ways(p: Pay) -> impl IntoElement {
    let way = move |mark: ui::Mark, short: Short, name: Box<dyn Fn() -> String>, to: Option<Method>| {
        let on = computed(move || p.method.get() == to);
        // The card's own key is the terminal's where there is one.
        let key = move || match to {
            None => "f2",
            Some(Method::Terminal) => "f3",
            Some(Method::External(TenderKind::CardExternal)) => {
                if p.has_terminal.get() && !p.settles_exchange() {
                    "shift+f3"
                } else {
                    "f3"
                }
            }
            Some(Method::External(TenderKind::BankTransferExternal)) => "f4",
            Some(Method::External(TenderKind::QrExternal)) => "f5",
            Some(Method::External(_)) => "shift+f5",
        };
        ui::way_button(
            mark,
            move || short.says(),
            name,
            key,
            on,
            move || {
                batch(|| {
                    p.problem.set(None);
                    p.method.set(to);
                });
            },
        )
        .disabled(move || p.busy.get())
    };
    ui::row()
        .gap(px(6.0))
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("checkout.other_payment_methods")))
        .child(way(
            marks::tender(TenderKind::Cash),
            Short::Way(TenderKind::Cash),
            Box::new(|| method_name(TenderKind::Cash)),
            None,
        ))
        .child(when(
            move || p.has_terminal.get() && !p.settles_exchange(),
            move || {
                way(
                    ui::Mark::Icon(icons::SMARTPHONE, Tint::Blue),
                    Short::Terminal,
                    Box::new(|| t!("checkout.card_terminal")),
                    Some(Method::Terminal),
                )
            },
        ))
        .children(
            [
                TenderKind::CardExternal,
                TenderKind::BankTransferExternal,
                TenderKind::QrExternal,
                TenderKind::OtherExternal,
            ]
            .map(|k| {
                way(
                    marks::tender(k),
                    Short::Way(k),
                    Box::new(move || method_name(k)),
                    Some(Method::External(k)),
                )
            }),
        )
}

/// What the customer gave: typed, pressed on the number pad, or one of the likely amounts.
fn cash(p: Pay) -> impl IntoElement {
    let label = move || t!("checkout.cash_received_currency", currency = p.currency());
    let quick = computed(move || quick_cash(p.due(), p.exponent));
    // Beside a keyboard, only where nothing has to move for it.
    let pad = computed(|| ui::touch() || (!ui::phone() && window().height.0 >= 720.0));
    let change = move || {
        p.typed()
            .map(|t| t - p.due())
            .filter(|c| *c > 0)
            .map(|c| t!("checkout.amount_back", amount = p.money(c)))
    };
    let likely = move || {
        each(
            quick,
            |a| *a,
            move |a, _| {
                let amount = a.get_untracked();
                ui::pad_key(move || p.money(amount), move || p.take_cash(amount))
                    .bg(ui::selected)
                    .child(
                        ui::figure(p.money(amount))
                            .font_weight(FontWeight::BOLD)
                            .number_of_lines(1),
                    )
                    .disabled(move || p.busy.get())
            },
        )
    };
    view()
        .gap_3()
        .child(ui::field(
            label,
            move || (!pad.get()).then(|| t!("checkout.type_the_amount_the_customer_gave", key = "Enter")),
            ui::none,
            view()
                .child(
                    ui::told_box(
                        label,
                        p.till.amounts(),
                        move || p.cash.get(),
                        move |next| p.cash.set(next),
                    )
                    .known_as(&p.cash_field)
                    .auto_focus(TYPES_CASH)
                    .on_submit(ui::entered(move |_| p.add_cash()))
                    .disabled(move || p.busy.get())
                    .min_h(|| px(56.0))
                    .rounded(px(16.0))
                    .text_right()
                    .text_size(|| px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .tabular_nums(),
                )
                // In the field, where nothing below has to move for it.
                .child(
                    ui::row()
                        .absolute()
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .left(px(16.0))
                        .items_center()
                        .pointer_events(nsh_core::PointerEvents::None)
                        .child(dynamic(move || {
                            change().map(|says| ui::toned(Tone::Good, says).into_element())
                        })),
                ),
        ))
        .child(
            when(pad, move || {
                ui::row()
                    .items_stretch()
                    .gap_2()
                    .child(
                        ui::number_pad(p.cash, || true, || if ui::low() { 46.0 } else { 56.0 })
                            .flex_grow(3.0)
                            .w(px(0.0)),
                    )
                    .child(view().flex_1().w(px(0.0)).gap_2().child(likely()))
            })
            .otherwise(move || ui::row().gap_2().child(likely())),
        )
}

/// Money taken somewhere else, which the person at the till has seen arrive.
fn external_payment(p: Pay, kind: TenderKind) -> impl IntoElement {
    let amount = signal(String::new());
    // The shop's own code, with the amount in it.
    let code = (kind == TenderKind::QrExternal)
        .then(|| untracked(|| p.till.payment_code()))
        .flatten();
    let bill = p.bill();
    let reference = signal(if code.is_some() {
        bill.clone()
    } else {
        String::new()
    });
    let problem = signal(None::<String>);
    let read = move |text: &str| -> Option<i64> {
        if text.trim().is_empty() {
            Some(p.due())
        } else {
            p.till.typed_money(text).map(Money::minor)
        }
    };
    let covers = computed(move || amount.with(|a| read(a)) == Some(p.due()));
    let shown = stored(code.clone());
    let made = computed(move || {
        let minor = amount.with(|a| read(a)).filter(|m| (1..=p.due()).contains(m))?;
        let what = Money::from_minor(minor);
        shown.with(|c| {
            let (code, currency) = c.as_ref()?;
            Some((code.for_payment(what, *currency, &bill).ok()?, what))
        })
    });
    if code.is_some() {
        p.cart.show_pay_code(move || made.get());
    }
    let submit = move || {
        let due = untracked(|| p.due());
        let minor = untracked(|| read(&amount.get()));
        match minor.filter(|m| *m > 0) {
            None => problem.set(Some(t!("checkout.enter_the_amount_charged"))),
            Some(m) if m > due => problem.set(Some(t!("checkout.a_card_or_transfer_cannot_be"))),
            Some(m) => {
                let reference = reference.with_untracked(|r| r.trim().to_owned());
                p.take_elsewhere(kind, m, Some(reference).filter(|r| !r.is_empty()));
            }
        }
    };
    let label = move || {
        t!(
            "checkout.amount_currency_empty_the_rest_amount",
            currency = p.currency(),
            amount = p.money(p.due())
        )
    };
    let note = || t!("checkout.reference_optional_approval_code_or_transfer");
    let finish = ui::main_button(
        move || {
            if covers.get() {
                t!("checkout.complete_sale")
            } else {
                t!("checkout.record_what", what = method_name(kind))
            }
        },
        submit,
    )
    .disabled(move || p.busy.get());
    let has_code = code.is_some();
    let (first, last) = if has_code {
        // Right under the code: what is pressed once the money is there.
        (Some(finish), None)
    } else {
        (None, Some(finish))
    };
    view()
        .gap_4()
        .children((!has_code).then(|| ui::heading(method_name(kind))))
        .children(code.as_ref().map(|(code, _)| to_scan(p, made, code.name())))
        .children(
            (kind == TenderKind::QrExternal && code.is_none() && untracked(|| p.till.owns())).then(|| {
                ui::link(
                    || t!("checkout.show_the_amount_in_a_code"),
                    move || {
                        p.till.go(crate::till::state::Screen::Settings {
                            group: Some("checkout".into()),
                        });
                    },
                )
            }),
        )
        .child(ui::muted(move || {
            if shown.with(|c| c.is_some()) {
                t!("checkout.take_it_as_paid_once_your")
            } else if kind == TenderKind::CardExternal {
                t!("checkout.take_the_payment_on_the_card")
            } else {
                t!("checkout.take_the_payment_on_the_customers")
            }
        }))
        .children(first)
        .child(ui::field(
            label,
            ui::none,
            move || problem.get(),
            ui::text_input(label, p.till.amounts(), amount)
                .auto_focus(true)
                .on_submit(ui::entered(move |_| submit())),
        ))
        .child(ui::field(
            note,
            ui::none,
            ui::none,
            ui::text_input(note, Holds::Words(64), reference)
                .auto_correct(false)
                .on_submit(ui::entered(move |_| submit())),
        ))
        .children(last)
}

/// The shop's code for the customer's bank app, with who is paid and how much.
fn to_scan(p: Pay, made: Memo<Option<(String, Money)>>, name: &str) -> impl IntoElement {
    let name = name.to_owned();
    let lanka = untracked(|| p.till.payment_code()).is_some_and(|(code, _)| code.is_lanka_qr());
    let amount = move || made.with(|m| m.as_ref().map(|m| p.till.money(m.1)).unwrap_or_default());
    ui::inset()
        .rounded(px(18.0))
        .p_4()
        .flex_row()
        .items_center()
        .gap_4()
        .child(qr(
            move || t!("checkout.payment_code_for_amount", amount = amount()),
            move || made.with(|m| m.as_ref().map(|m| m.0.clone())),
            || if ui::low() { 148.0 } else { 184.0 },
        ))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .children(lanka.then(|| ui::logo(ui::Brand::LankaQr, 44.0)))
                .child(ui::strong(|| t!("checkout.the_customer_scans_this")))
                .child(ui::sized(ui::figure(amount), 22.0).font_weight(FontWeight::BOLD))
                .child(ui::caption(name)),
        )
}

/// The change, large; the receipt; the next customer.
fn completed(p: Pay, d: &Done) -> AnyElement {
    let sale = d.sale.clone();
    let id = sale.sale_id;
    let next = element_ref();
    ui::focus_as_it_appears(next);
    let receipt = signal(false);
    let change = p.till.money(sale.change);
    let back = d.returned.clone();
    let title = if back.is_some() {
        t!("checkout.exchange_completed")
    } else {
        t!("checkout.sale_completed")
    };
    let change_name = if back.is_some() {
        t!("checkout.give_back")
    } else {
        t!("checkout.change_due")
    };
    let extra = |tone: Tone, says: String| ui::toned(tone, says);
    view()
        .flex_1()
        .child(phone_bar(
            ui::row()
                .min_h(px(64.0))
                .gap(px(10.0))
                .px_5()
                .child(ui::icon(icons::CIRCLE_CHECK, move || Tone::Good.ink()).size(px(24.0)))
                .child(ui::heading(title).text_xl().flex_1()),
        ))
        .child(
            ui::scroller().flex_1().child(
                view()
                    .px_4()
                    .pb_4()
                    .gap_4()
                    .child(
                        // What the cashier's hand does next: nothing on the screen is as large.
                        view()
                            .bind_motion(&motion().entering(ui::arrives()))
                            .items_center()
                            .px_4()
                            .py_6()
                            .rounded(px(20.0))
                            .bg(|| Tone::Good.soft())
                            .accessible(true)
                            .accessibility_live_region(|| LiveRegion::Assertive)
                            .label(SharedString::from(format!("{change_name} {change}")))
                            .child(ui::sized(ui::toned(Tone::Good, change_name), 16.0))
                            .child(
                                ui::big(move || change.clone(), 60.0).text_color(move || Tone::Good.ink()),
                            ),
                    )
                    .children(
                        sale.order
                            .as_ref()
                            .filter(|o| o.table.is_none())
                            .and_then(|o| o.number)
                            .map(super::order::number),
                    )
                    .child(
                        view()
                            .gap_1()
                            .px_2()
                            .child(ui::body(format!(
                                "{} {} · {}",
                                t!("common.receipt"),
                                sale.receipt_number,
                                t!("checkout.total_amount", amount = p.till.money(sale.total))
                            )))
                            .children(back.as_ref().map(|r| {
                                ui::body(format!(
                                    "{} {} · {}",
                                    t!("common.return"),
                                    r.return_number,
                                    t!(
                                        "checkout.amount_back_spent_on_the_new",
                                        amount = p.till.money(r.total)
                                    )
                                ))
                            }))
                            .child(sync_text::mark(p.till, id, untracked(|| p.till.sandbox())))
                            .children(
                                (sale.drawer == "opened")
                                    .then(|| extra(Tone::Neutral, t!("checkout.cash_drawer_opened"))),
                            )
                            .children(
                                (sale.drawer == "failed").then(|| {
                                    extra(Tone::Danger, t!("checkout.the_cash_drawer_did_not_open"))
                                }),
                            )
                            .children((sale.negative_stock_items > 0).then(|| {
                                let n = sale.negative_stock_items;
                                extra(
                                    Tone::Warning,
                                    if n == 1 {
                                        t!("checkout.1_item_went_below_zero_stock")
                                    } else {
                                        t!("checkout.n_items_went_below_zero_stock", n = n)
                                    },
                                )
                            })),
                    )
                    .child(receipts::controls_asked(
                        Paper::Sale(id),
                        sale.auto_print,
                        move || p.cart.print_asked(),
                    ))
                    .children(
                        back.as_ref()
                            .map(|r| receipts::controls(Paper::Return(r.return_id), false)),
                    )
                    .child(ui::button(
                        Kind::Ghost,
                        move || {
                            if receipt.get() {
                                t!("common.hide_receipt")
                            } else {
                                t!("common.show_receipt")
                            }
                        },
                        move || receipt.update(|r| *r = !*r),
                    ))
                    .child(when(
                        move || receipt.get(),
                        move || receipts::preview(Paper::Sale(id)),
                    )),
            ),
        )
        .child(
            view().px_4().pt_2().pb_4().child(
                ui::main_button(|| t!("checkout.new_sale"), move || p.cart.next_sale())
                    .element_ref(&next)
                    .children(ui::hint("enter")),
            ),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::{note_too_many, quick_cash};

    #[test]
    fn a_zero_too_many_is_noticed_and_notes_people_use_are_not() {
        let odd = |given: i64, due: i64| note_too_many(given * 100, due * 100, 2);
        for (given, due) in [
            (20_000, 1_850),
            (10_000, 950),
            (1_500, 95),
            (200, 12),
            (15_000, 1_850),
        ] {
            assert!(odd(given, due), "{given} for {due}");
        }
        // One note that covers it, notes that add up, and coins on top for round change.
        for (given, due) in [
            (5_000, 1_850),
            (2_000, 1_850),
            (5_000, 20),
            (1_000, 950),
            (2_350, 1_850),
            (5_100, 3_050),
            (600, 400),
            (10_000, 9_200),
            (1_850, 1_850),
        ] {
            assert!(!odd(given, due), "{given} for {due}");
        }
        assert!(!odd(500, 0));
    }

    #[test]
    fn quick_amounts_are_what_people_hand_over() {
        assert_eq!(quick_cash(1_234, 2), [1_300, 1_500, 2_000]);
        assert_eq!(quick_cash(2_050, 2), [3_000, 4_000, 5_000]);
        assert_eq!(quick_cash(78_000, 2), [80_000, 100_000, 200_000]);
        // The 1,000 note is always there for what it covers.
        assert_eq!(quick_cash(81_000, 2), [85_000, 90_000, 100_000]);
        assert_eq!(quick_cash(114_500, 2), [120_000, 150_000, 200_000]);
        assert_eq!(quick_cash(735_000, 2), [750_000, 800_000, 1_000_000]);
        // A currency without minor units.
        assert_eq!(quick_cash(980, 0), [1_000, 2_000, 5_000]);
        assert!(quick_cash(0, 2).is_empty());
    }
}
