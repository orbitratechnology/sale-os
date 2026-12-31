//! Returns (E12-T04): find the sale, choose what comes back and where it goes, then refund, or
//! take its value to the till for other items. The runtime plans the refund and records it in one
//! transaction; the amounts here are its preview. A cashier's return asks for a manager.

use super::checkout::{Exchange, cart::cart};
use super::errors::describe;
use super::receipts::{self, Paper};
use super::record::Trail;
use super::records::{paged, settled};
use super::state::{Screen, Till, till};
use super::{marks, money, words};
use crate::till::camera;
use crate::till::shell::Command;
use crate::ui::{self, Brief, Kind, Tone, icons};
use nsh_core::LiveRegion;
use nsh_core::prelude::*;
use pos_domain::pricing::in_cash;
use pos_domain::returns::{Disposition, ReturnReason};
use pos_domain::settlement::TenderKind;
use pos_domain::{ErrorCode, Money, Quantity, ReturnId, SaleLineId};
use pos_runtime::api;
use pos_runtime::dto::{
    CompletedReturnDto, ReturnLineInputDto, ReturnPlanDto, ReturnableLineDto, ReturnableSaleDto, SaleRowDto,
    SalesFilterDto, TenderInputDto,
};
use std::collections::HashMap;

/// A line of the sale, as far as it comes back.
#[derive(Debug, Clone, PartialEq)]
struct Pick {
    quantity: String,
    to: Disposition,
}

#[derive(Clone, Copy)]
struct Returning {
    till: Till,
    owner: Owner,
    /// What is typed to find a sale.
    receipt: Signal<String>,
    sale: Signal<Option<ReturnableSaleDto>>,
    picks: Signal<HashMap<SaleLineId, Pick>>,
    /// What the runtime makes of the lines it was asked about.
    plan: Signal<Option<(Vec<ReturnLineInputDto>, ReturnPlanDto)>>,
    reason: Signal<ReturnReason>,
    note: Signal<String>,
    method: Signal<TenderKind>,
    reference: Signal<String>,
    problem: Signal<Option<String>>,
    /// The problem is that the drawer should not hold this much cash.
    lacking: Signal<bool>,
    busy: Signal<bool>,
    done: Signal<Option<CompletedReturnDto>>,
}

impl Returning {
    fn new(receipt: Option<String>) -> Self {
        Self {
            till: till(),
            owner: Owner::current(),
            receipt: signal(receipt.unwrap_or_default()),
            sale: signal(None),
            picks: signal(HashMap::new()),
            plan: signal(None),
            reason: signal(ReturnReason::ChangedMind),
            note: signal(String::new()),
            method: signal(TenderKind::Cash),
            reference: signal(String::new()),
            problem: signal(None),
            lacking: signal(false),
            busy: signal(false),
            done: signal(None),
        }
    }

    /// Back to finding a sale.
    fn restart(self) {
        batch(|| {
            self.receipt.set(String::new());
            self.sale.set(None);
            self.picks.set(HashMap::new());
            self.plan.set(None);
            self.reason.set(ReturnReason::ChangedMind);
            self.note.set(String::new());
            self.method.set(TenderKind::Cash);
            self.reference.set(String::new());
            self.problem.set(None);
            self.lacking.set(false);
            self.done.set(None);
        });
    }

    fn find(self, number: &str) {
        let number = number.trim().to_owned();
        if number.is_empty() || self.busy.get_untracked() {
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        self.owner.run(|| {
            spawn(async move {
                let found = self
                    .till
                    .ask(move |s| async move { api::sale::return_find(&s, number).await })
                    .await;
                batch(|| {
                    self.busy.set(false);
                    match found {
                        Ok(sale) => self.open(sale),
                        Err(e) if e.code == ErrorCode::ValidationFailed => {
                            let at = e.details.filter(|d| d.field.as_deref() == Some("register"));
                            self.problem.set(Some(match at.and_then(|d| d.value) {
                                Some(code) => t!("returns.it_was_sold_at_till", code = code),
                                None => t!("returns.no_sale_with_that_receipt_number"),
                            }));
                        }
                        Err(e) => self.problem.set(Some(describe(&e))),
                    }
                });
            });
        });
    }

    fn open(self, sale: ReturnableSaleDto) {
        let picks = sale.lines.iter().map(|l| {
            let to = if l.track_stock {
                Disposition::Restock
            } else {
                Disposition::NoStockChange
            };
            let quantity = String::new();
            (l.sale_line_id, Pick { quantity, to })
        });
        self.picks.set(picks.collect());
        self.sale.set(Some(sale));
    }

    fn pick(self, line: SaleLineId, change: impl FnOnce(&mut Pick)) {
        self.picks.update(|p| {
            if let Some(pick) = p.get_mut(&line) {
                change(pick);
            }
        });
    }

    /// One more or one fewer, between nothing and all that can come back.
    fn step(self, line: &ReturnableLineDto, up: bool) {
        let most = line.available.milli();
        self.pick(line.sale_line_id, |p| {
            let now = money::typed_quantity(&p.quantity).map_or(0, Quantity::milli);
            let next = now
                .saturating_add(if up { 1000 } else { -1000 })
                .clamp(0, most.max(0));
            p.quantity = if next == 0 {
                String::new()
            } else {
                money::quantity(Quantity::from_milli(next))
            };
        });
    }

    fn everything(self) {
        let Some(sale) = self.sale.get_untracked() else {
            return;
        };
        batch(|| {
            for l in sale.lines.iter().filter(|l| !l.available.is_zero()) {
                self.pick(l.sale_line_id, |p| p.quantity = money::quantity(l.available));
            }
        });
    }

    /// The lines with a quantity; `None` when something typed is no number.
    fn lines(self) -> Option<Vec<ReturnLineInputDto>> {
        let mut out = Vec::new();
        self.sale.with(|sale| {
            for l in sale.iter().flat_map(|s| &s.lines) {
                let pick = self.picks.with(|p| p.get(&l.sale_line_id).cloned());
                let Some(pick) = pick.filter(|p| !p.quantity.trim().is_empty()) else {
                    continue;
                };
                let quantity = money::typed_quantity(&pick.quantity)?;
                if !quantity.is_zero() {
                    out.push(ReturnLineInputDto {
                        sale_line_id: l.sale_line_id,
                        quantity,
                        disposition: pick.to,
                    });
                }
            }
            Some(())
        })?;
        Some(out)
    }

    /// The plan, when it is for what is chosen now.
    fn planned(self) -> Option<ReturnPlanDto> {
        let lines = self.lines()?;
        self.plan.with(|p| {
            p.as_ref()
                .filter(|(of, _)| *of == lines)
                .map(|(_, plan)| plan.clone())
        })
    }

    /// Asks for a plan whenever what is chosen changes.
    fn follow(self) {
        effect(move || {
            let sale = self.sale.with(|s| s.as_ref().map(|s| s.sale_id));
            let (Some(sale), Some(lines)) = (sale, self.lines()) else {
                return;
            };
            if lines.is_empty() {
                return;
            }
            spawn(async move {
                let of = lines.clone();
                let answer = self
                    .till
                    .ask(move |s| async move { api::sale::return_preview(&s, sale, lines).await })
                    .await;
                // An answer to what was chosen before says nothing about now.
                if untracked(|| self.lines()).as_ref() != Some(&of) {
                    return;
                }
                batch(|| match answer {
                    Ok(plan) => {
                        self.plan.set(Some((of, plan)));
                        self.problem.set(None);
                    }
                    Err(e) => {
                        self.plan.set(None);
                        self.problem.set(Some(describe(&e)));
                    }
                });
            });
        });
    }

    /// What is given back: cash is rounded, anything else is not.
    fn gives(self, plan: &ReturnPlanDto) -> Money {
        if self.method.get() == TenderKind::Cash {
            in_cash(plan.total, plan.cash_step)
        } else {
            plan.total
        }
    }

    fn refund(self) {
        self.refund_from(false);
    }

    /// `beyond`: someone sees that the cash is there, although the drawer should not hold it.
    fn refund_from(self, beyond: bool) {
        let ready = untracked(|| {
            Some((
                self.sale.with(|s| s.as_ref().map(|s| s.sale_id))?,
                self.lines()?,
                self.planned()?,
            ))
        });
        let Some((sale, lines, plan)) = ready.filter(|_| !self.busy.get_untracked()) else {
            return;
        };
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
            self.lacking.set(false);
        });
        let (reason, note, method, reference) = untracked(|| {
            (
                self.reason.get(),
                filled(&self.note.get()),
                self.method.get(),
                filled(&self.reference.get()),
            )
        });
        let refund = TenderInputDto {
            kind: method,
            amount: untracked(|| self.gives(&plan)),
            reference: reference.filter(|_| method != TenderKind::Cash),
        };
        self.till.approved(
            move |s, token| {
                let (lines, note, refunds) = (lines.clone(), note.clone(), vec![refund.clone()]);
                async move {
                    api::sale::return_create(&s, sale, lines, reason, note, refunds, beyond, token).await
                }
            },
            move |answer| {
                // The till may show something else by now; the return is recorded all the same.
                if untracked(|| self.busy.try_get()).is_none() {
                    return;
                }
                batch(|| {
                    self.busy.set(false);
                    match answer {
                        Ok(done) => self.done.set(Some(done)),
                        Err(e) if e.code == ErrorCode::ApprovalRequired => {}
                        Err(e) => {
                            self.lacking.set(e.code == ErrorCode::CashNotInDrawer);
                            self.problem.set(Some(describe(&e)));
                        }
                    }
                });
            },
        );
    }

    fn exchange(self) {
        let ready = untracked(|| Some((self.sale.get()?, self.lines()?, self.planned()?)));
        let Some((sale, lines, plan)) = ready else { return };
        let items = lines
            .iter()
            .filter_map(|x| {
                let l = sale.lines.iter().find(|l| l.sale_line_id == x.sale_line_id)?;
                let name = words::item(&l.name, &l.label);
                Some(format!("{name} ×{}", money::quantity(x.quantity)))
            })
            .collect::<Vec<_>>()
            .join(", ");
        cart().begin_exchange(Exchange {
            sale: sale.sale_id,
            receipt_number: sale.receipt_number,
            lines,
            reason: self.reason.get_untracked(),
            note: filled(&self.note.get_untracked()),
            credit: plan.total,
            items,
        });
        self.till.go(Screen::Till);
    }
}

fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

pub fn returns(receipt: Option<String>) -> impl IntoElement {
    let r = Returning::new(receipt.clone());
    r.follow();
    if let Some(number) = receipt {
        r.find(&number);
    }
    // The barcode on a receipt is its number.
    r.till.take_scans(move |code| {
        if untracked(|| r.sale.with(Option::is_none) || r.done.with(Option::is_some)) {
            r.restart();
            r.receipt.set(code.clone());
            r.find(&code);
        }
    });
    r.till.on_back(move || {
        let inside = r.sale.with(Option::is_some);
        if inside {
            r.restart();
        }
        inside
    });
    let step = computed(move || {
        if r.done.with(Option::is_some) {
            2
        } else if r.sale.with(Option::is_some) {
            1
        } else {
            0
        }
    });
    dynamic(move || {
        Some(match step.get() {
            0 => untracked(|| find(r)).into_element(),
            1 => untracked(|| choose(r)).into_element(),
            _ => untracked(|| finished(r)).into_element(),
        })
    })
}

/// Which sale: its receipt, scanned or typed, or one of the latest.
fn find(r: Returning) -> impl IntoElement {
    let asked = settled(r.receipt);
    let list = paged(
        r.till,
        move || SalesFilterDto {
            from: None,
            to: None,
            receipt: filled(&asked.get()),
            cashier_user_id: None,
            tender: None,
        },
        |s, filter, after| async move {
            let page = api::sale::sales_list(&s, filter, after, None).await?;
            Ok((page.rows, page.next))
        },
    );
    let hint = || t!("returns.scan_the_receipt_or_type_e", receipt = "R01-000123");
    ui::page(
        Command::Returns.mark(),
        || t!("common.returns"),
        view(),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                view()
                    .gap_2()
                    .px(ui::edge)
                    .py_3()
                    .child(
                        ui::row()
                            .gap_2()
                            .child(
                                ui::text_input(|| t!("common.receipt_number"), r.receipt)
                                    .placeholder(hint)
                                    .auto_focus(!ui::touch())
                                    .flex_1()
                                    .max_w(px(420.0))
                                    .on_submit(move |text: &str| r.find(text)),
                            )
                            .child(camera::button())
                            .child(
                                ui::button(
                                    Kind::Primary,
                                    || t!("returns.find_sale"),
                                    move || r.find(&r.receipt.get_untracked()),
                                )
                                .disabled(move || r.busy.get() || r.receipt.with(|t| t.trim().is_empty())),
                            ),
                    )
                    .child(problem(r)),
            )
            .child(
                ui::table(
                    || t!("sales.sales_list"),
                    list,
                    vec![
                        ui::column(|| t!("sales.time"), 150.0, |s: &SaleRowDto| s.local_time.clone()),
                        ui::column(
                            || t!("common.receipt"),
                            140.0,
                            |s: &SaleRowDto| s.receipt_number.clone(),
                        )
                        .grow()
                        .leads(),
                        ui::column(
                            || t!("common.items"),
                            80.0,
                            |s: &SaleRowDto| money::quantity(s.item_count),
                        )
                        .figures(),
                        ui::column(
                            || t!("common.payment"),
                            160.0,
                            |s: &SaleRowDto| words::tenders(&s.tenders),
                        )
                        .marked(|s| marks::tenders(&s.tenders)),
                        ui::column(
                            || t!("common.total"),
                            130.0,
                            |s: &SaleRowDto| money::amount(s.total, s.currency_exponent),
                        )
                        .figures()
                        .leads(),
                    ],
                    |s| Brief {
                        mark: Some(marks::tenders(&s.tenders)),
                        title: s.receipt_number.clone(),
                        detail: words::joined([s.local_time.clone(), words::tenders(&s.tenders)]),
                        value: money::amount(s.total, s.currency_exponent),
                        state: None,
                    },
                )
                .empty(|| {
                    ui::empty(
                        icons::RECEIPT,
                        || t!("sales.no_sales_match"),
                        || t!("returns.only_sales_of_this_till_can"),
                    )
                })
                .on_open(move |s| r.find(&s.receipt_number))
                .show(),
            ),
    )
}

fn problem(r: Returning) -> impl IntoElement {
    dynamic(move || {
        r.problem
            .get()
            .map(|p| ui::banner(Tone::Danger, p).into_element())
    })
}

/// What comes back, why, and how the money goes back.
fn choose(r: Returning) -> impl IntoElement {
    let sale = r.sale.get_untracked();
    let Some(sale) = sale else {
        return view();
    };
    let practice = if sale.mode == "sandbox" {
        format!(" · {}", t!("common.sandbox"))
    } else {
        String::new()
    };
    let name = format!("{} {}{practice}", t!("common.sale"), sale.receipt_number);
    let exponent = sale.currency_exponent;
    let first = sale
        .lines
        .iter()
        .find(|l| !l.available.is_zero())
        .map(|l| l.sale_line_id);
    let any_left = first.is_some();
    let items = view()
        .role(AccessibilityRole::Group)
        .label(|| SharedString::from(t!("common.items")))
        .children(sale.lines.iter().map(|l| line(r, l, exponent, first)));
    let wide = || window().width.0 >= 1000.0;
    ui::page_under(
        name,
        || t!("returns.different_sale"),
        move || r.restart(),
        view().children(any_left.then(|| {
            ui::button(
                Kind::Ghost,
                || t!("returns.return_everything"),
                move || r.everything(),
            )
        })),
        ui::scroller().flex_1().child(
            view()
                .px(ui::edge)
                .py_4()
                .gap_6()
                .style_when(wide, |s| s.flex_row().items_start())
                .child(items.style_when(wide, |s| s.flex_1()))
                .child(refund(r, exponent).style_when(wide, |s| s.w(px(360.0)))),
        ),
    )
}

fn line(r: Returning, l: &ReturnableLineDto, exponent: u8, first: Option<SaleLineId>) -> impl IntoElement {
    let id = l.sale_line_id;
    let name = words::item(&l.name, &l.label);
    let gone = l.available.is_zero();
    let detail = words::joined([
        format!("{} {}", t!("returns.sold"), money::quantity(l.sold)),
        if l.returned.is_zero() {
            String::new()
        } else {
            format!("{} {}", t!("common.returned"), money::quantity(l.returned))
        },
        format!("{} {}", t!("returns.paid"), money::amount(l.total, exponent)),
    ]);
    let (more, fewer) = (l.clone(), l.clone());
    let (asks, goes) = (name.clone(), name.clone());
    let left = money::quantity(l.available);
    let track = l.track_stock;
    ui::row()
        .flex_wrap()
        .gap_3()
        .py_3()
        .border_b_1()
        .border_color(move || nsh_base::theme().border)
        .style_when(gone, |s| s.opacity(0.55))
        .child(
            view()
                .flex_1()
                .min_w(px(180.0))
                .gap(px(2.0))
                .child(ui::strong(name))
                .child(ui::caption(detail)),
        )
        .children(gone.then(|| ui::muted(|| t!("returns.all_returned"))))
        .children((!gone).then(|| {
            ui::row()
                .gap_1()
                .child(ui::tool_button(
                    icons::MINUS,
                    || t!("checkout.one_fewer"),
                    move || r.step(&fewer, false),
                ))
                .child(
                    ui::told_box(
                        move || t!("returns.quantity_to_return_name", name = asks),
                        true,
                        move || {
                            r.picks
                                .with(|p| p.get(&id).map(|p| p.quantity.clone()).unwrap_or_default())
                        },
                        move |next| r.pick(id, |p| p.quantity.clone_from(&next)),
                    )
                    .placeholder(move || t!("returns.up_to_qty", qty = left))
                    .keyboard_type(KeyboardType::Decimal)
                    .auto_focus(first == Some(id))
                    .text_center()
                    .tabular_nums()
                    .w(px(96.0)),
                )
                .child(ui::tool_button(
                    icons::PLUS,
                    || t!("checkout.one_more"),
                    move || r.step(&more, true),
                ))
        }))
        .children((!gone && track).then(|| {
            ui::choice(
                move || t!("returns.where_it_goes_name", name = goes),
                || {
                    words::DISPOSITIONS
                        .iter()
                        .map(|d| (d.as_str().to_owned(), words::disposition(*d)))
                        .collect()
                },
                move || {
                    r.picks
                        .with(|p| p.get(&id).map(|p| p.to.as_str().to_owned()).unwrap_or_default())
                },
                move |v| {
                    if let Some(to) = words::DISPOSITIONS.into_iter().find(|d| d.as_str() == v) {
                        r.pick(id, |p| p.to = to);
                    }
                },
            )
            .w(px(150.0))
        }))
        .children((!gone && !track).then(|| view().w(px(150.0)).child(ui::muted(|| t!("returns.no_stock")))))
}

const METHODS: [TenderKind; 4] = [
    TenderKind::Cash,
    TenderKind::CardExternal,
    TenderKind::BankTransferExternal,
    TenderKind::OtherExternal,
];

fn method(kind: TenderKind) -> String {
    if kind == TenderKind::CardExternal {
        t!("common.card_separate_terminal")
    } else {
        words::tender(kind)
    }
}

fn refund(r: Returning, exponent: u8) -> View {
    let planned = computed(move || r.planned());
    let shown =
        move |part: fn(&ReturnPlanDto) -> Money| planned.with(|p| p.as_ref().map_or(Money::ZERO, part));
    let gives = move || planned.with(|p| p.as_ref().map_or(Money::ZERO, |p| r.gives(p)));
    let total = move || money::amount(gives(), exponent);
    let rounded = computed(move || shown(|p| p.total) != gives());
    let external = move || r.method.get() != TenderKind::Cash;
    let currency = untracked(|| r.till.workspace().currency_code);
    ui::card()
        .p_4()
        .gap_4()
        .child(ui::field(
            || t!("common.reason"),
            ui::none,
            ui::none,
            ui::choice(
                || t!("common.reason"),
                || {
                    words::RETURN_REASONS
                        .iter()
                        .map(|x| (x.as_str().to_owned(), words::return_reason(*x)))
                        .collect()
                },
                move || r.reason.get().as_str().to_owned(),
                move |v| {
                    if let Some(x) = words::RETURN_REASONS.into_iter().find(|x| x.as_str() == v) {
                        r.reason.set(x);
                    }
                },
            ),
        ))
        .child(ui::field(
            || t!("common.note_optional"),
            ui::none,
            ui::none,
            ui::text_input(|| t!("common.note_optional"), r.note).max_length(200),
        ))
        .child(ui::field(
            || t!("returns.refund_by"),
            ui::none,
            ui::none,
            ui::choice(
                || t!("returns.refund_by"),
                || {
                    METHODS
                        .iter()
                        .map(|k| (k.as_str().to_owned(), method(*k)))
                        .collect()
                },
                move || r.method.get().as_str().to_owned(),
                move |v| {
                    if let Some(k) = METHODS.into_iter().find(|k| k.as_str() == v) {
                        r.method.set(k);
                    }
                },
            ),
        ))
        .child(when(external, move || {
            ui::field(
                || t!("common.reference_optional"),
                || Some(t!("returns.terminal_approval_code_never_the_card")),
                ui::none,
                ui::text_input(|| t!("common.reference_optional"), r.reference),
            )
        }))
        .child(ui::rule())
        .child(
            view()
                .accessibility_live_region(|| LiveRegion::Polite)
                .child(ui::fact(
                    || t!("returns.tax_refunded_included"),
                    move || money::amount(shown(|p| p.tax), exponent),
                ))
                .child(when(rounded, move || {
                    ui::fact(
                        || t!("returns.before_rounding"),
                        move || money::amount(shown(|p| p.total), exponent),
                    )
                }))
                .child(
                    ui::row()
                        .justify_between()
                        .child(ui::strong(move || {
                            t!("returns.refund_currency", currency = currency)
                        }))
                        .child(ui::sized(ui::figure(total), 24.0).font_weight(FontWeight::BOLD)),
                ),
        )
        .child(when(
            move || external() && planned.with(Option::is_some),
            move || ui::muted(move || t!("returns.refund_amount_on_the_separate_terminal", amount = total())),
        ))
        .child(when(
            move || r.lines().is_none(),
            || ui::toned(Tone::Danger, || t!("returns.quantities_must_be_numbers_e_g")),
        ))
        .child(problem(r))
        .child(when(
            move || r.lacking.get() && r.method.get() == TenderKind::Cash,
            move || {
                ui::button(
                    Kind::Secondary,
                    || t!("returns.the_cash_is_there_refund"),
                    move || r.refund_from(true),
                )
                .disabled(move || r.busy.get())
            },
        ))
        .child(
            view()
                .gap_2()
                .child(
                    ui::main_button(
                        move || {
                            if planned.with(Option::is_some) {
                                t!("returns.refund_amount", amount = total())
                            } else {
                                t!("common.refund")
                            }
                        },
                        move || r.refund(),
                    )
                    .disabled(move || r.busy.get() || planned.with(Option::is_none)),
                )
                .child(
                    ui::icon_button(
                        Kind::Secondary,
                        icons::ARROW_RIGHT_LEFT,
                        || t!("returns.exchange_for_other_items"),
                        move || r.exchange(),
                    )
                    .disabled(move || r.busy.get() || planned.with(Option::is_none)),
                ),
        )
}

fn finished(r: Returning) -> impl IntoElement {
    let Some(done) = r.done.get_untracked() else {
        return view();
    };
    let paper = Paper::Return(done.return_id);
    let next = element_ref();
    ui::focus_as_it_appears(next);
    let amount = money::amount(done.total, done.currency_exponent);
    let spoken = format!("{} {amount}", t!("common.refund"));
    ui::page(
        Command::Returns.mark(),
        || t!("returns.return_completed"),
        ui::row()
            .gap_2()
            .child(ui::button(
                Kind::Secondary,
                || t!("returns.another_return"),
                move || r.restart(),
            ))
            .child(
                ui::button(
                    Kind::Primary,
                    || t!("common.back_to_till"),
                    move || r.till.go(Screen::Till),
                )
                .element_ref(&next),
            ),
        ui::scroller().flex_1().child(
            view()
                .px(ui::edge)
                .py_4()
                .gap_4()
                .max_w(px(560.0))
                .child(
                    view()
                        .accessible(true)
                        .accessibility_live_region(|| LiveRegion::Assertive)
                        .label(SharedString::from(spoken))
                        .child(ui::muted(|| t!("common.refund")))
                        .child(ui::big(move || amount.clone(), 44.0)),
                )
                .child(ui::body(words::joined([
                    t!(
                        "returns.return_number_for_receipt_receipt",
                        number = done.return_number,
                        receipt = done.original_receipt_number
                    ),
                    if done.approved {
                        t!("returns.approved_by_a_manager")
                    } else {
                        String::new()
                    },
                ])))
                .child(receipts::controls(paper, false))
                .child(receipts::preview(paper)),
        ),
    )
}

/// A return as it was recorded: its refund receipt, which can be printed again.
pub fn pane(trail: Trail, id: ReturnId) -> AnyElement {
    ui::pane(
        || t!("common.return"),
        trail.way_back(),
        move || trail.close(),
        view()
            .gap_4()
            .child(receipts::controls(Paper::Return(id), false))
            .child(receipts::preview(Paper::Return(id))),
        view(),
    )
    .into_element()
}
