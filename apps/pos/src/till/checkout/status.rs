//! What the till depends on: the scanner, the drawer, the printer and the cloud. One pill says how
//! they are together, and what is wrong as soon as something is; behind it each is told apart.

use super::cart::{Ask, Cart, cart};
use super::order;
use crate::clock::moment;
use crate::till::errors::trouble_in_short;
use crate::till::native::native;
use crate::till::receipts::failure;
use crate::till::state::{Screen, Till};
use crate::till::sync_text;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::PrintJobId;
use pos_domain::catalog::Tint;
use pos_runtime::api;
use pos_runtime::api::device::PrinterStatusDto;
use pos_runtime::api::shop::ShopPart;

type Part = (ImageAsset, fn() -> String, Tone, String);

/// Heard in every field and dialog too, so there is only one thing to say of it.
fn scanner() -> Part {
    let (tone, says) = match native().scanner_down.get() {
        Some(name) => (Tone::Danger, t!("checkout.scanner_is_not_answering", name = name)),
        None => (Tone::Good, t!("checkout.scanner_ready")),
    };
    (icons::SCAN_BARCODE, || t!("settings.scanner"), tone, says)
}

/// Everything there is, the scanner first.
fn parts(c: Cart) -> Vec<Part> {
    let native = native();
    let mut all = vec![scanner()];
    if let Some(drawer) = c.drawer() {
        let (tone, says) = match drawer.session {
            Some(s) => (
                Tone::Good,
                format!("{} · {}", t!("checkout.drawer_open"), s.number),
            ),
            None if c.needs_drawer() => (Tone::Warning, t!("common.drawer_closed")),
            None => (Tone::Neutral, t!("common.drawer_closed")),
        };
        all.push((icons::INBOX, || t!("common.cash_drawer"), tone, says));
    }
    let waiting = native.waiting.with(Vec::len);
    let printer = native.printer.get().filter(|p| p.configured);
    if waiting > 0 {
        let says = if waiting == 1 {
            t!("receipts.1_receipt_waits")
        } else {
            t!("receipts.n_receipts_wait", n = waiting)
        };
        all.push((icons::PRINTER, || t!("checkout.printer"), Tone::Warning, says));
    } else if let Some(p) = printer {
        all.push((
            icons::PRINTER,
            || t!("checkout.printer"),
            printer_tone(&p),
            printer_text(&p),
        ));
    }
    let tickets = native.tickets.with(Vec::len);
    if tickets > 0 {
        let says = if tickets == 1 {
            t!("orders.1_ticket_waits")
        } else {
            t!("orders.n_tickets_wait", n = tickets)
        };
        all.push((icons::CHEF_HAT, || t!("orders.kitchen"), Tone::Danger, says));
    }
    let (tone, says) = native.sync.with(|s| match s {
        Some(s) => (sync_text::tone(s), sync_text::indicator(s)),
        None => (Tone::Neutral, t!("common.not_linked_saved_on_this_computer")),
    });
    let shop = native
        .sync
        .with(|s| s.as_ref().is_some_and(|s| s.part != ShopPart::Alone));
    all.push(if shop {
        (icons::MONITOR_SMARTPHONE, || t!("tills.main_till"), tone, says)
    } else {
        (icons::CLOUD, || t!("common.cloud"), tone, says)
    });
    if conflicts(c) {
        all.push((
            icons::ARROW_RIGHT_LEFT,
            || t!("sync.sync_conflicts"),
            Tone::Warning,
            t!("checkout.resolve_conflicts"),
        ));
    }
    all
}

/// Something was changed here and on another till, and someone here may settle it.
fn conflicts(c: Cart) -> bool {
    c.till.manages()
        && native()
            .sync
            .with(|s| s.as_ref().is_some_and(|s| s.conflicts > 0))
}

/// The worst of them; the scanner while all is well.
fn overall(c: Cart) -> (Tone, String) {
    let all = parts(c);
    let worst = [Tone::Danger, Tone::Warning]
        .into_iter()
        .find_map(|bad| all.iter().find(|(_, _, tone, _)| *tone == bad));
    worst
        .or(all.first())
        .map(|(_, _, tone, says)| (*tone, says.clone()))
        .unwrap_or_default()
}

pub fn pill() -> impl IntoElement {
    let c = cart();
    let now = computed(move || overall(c));
    ui::pill_button(
        move || now.with(|n| n.0),
        move || now.with(|n| n.1.clone()),
        move || c.ask(Ask::Status),
    )
}

/// Each of them, and what helps when one does not work.
pub fn dialog() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    ui::modal(
        || t!("common.status"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(
                ui::inset()
                    .px_4()
                    .py_2()
                    .role(AccessibilityRole::Group)
                    .label(|| SharedString::from(t!("common.status")))
                    .child(dynamic(move || {
                        Some(
                            view()
                                .children(parts(c).into_iter().map(|(src, name, tone, says)| {
                                    ui::row()
                                        .gap_3()
                                        .py_2()
                                        .min_h(ui::row_height)
                                        .child(ui::mark(src, Tint::Blue, ui::Slot::Small))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .child(ui::strong(name))
                                                .child(ui::toned(tone, says)),
                                        )
                                        .child(ui::dot(move || tone))
                                }))
                                .into_element(),
                        )
                    })),
            )
            .child(order::waiting())
            .child(waiting_receipts(store))
            .child(when(
                move || conflicts(c),
                move || {
                    ui::button(
                        Kind::Primary,
                        || t!("checkout.resolve_conflicts"),
                        move || {
                            c.close();
                            store.go(Screen::Conflicts);
                        },
                    )
                },
            ))
            .child(ui::icon_button(
                Kind::Secondary,
                icons::LIFE_BUOY,
                || t!("trouble.something_does_not_work"),
                move || c.ask(Ask::Trouble),
            )),
    )
}

/// As many receipts as the dialog lists; the rest follow as these are done with.
const LISTED: usize = 5;

/// The receipts that are not on paper: each can be printed, answered for, or let go.
fn waiting_receipts(store: Till) -> impl IntoElement {
    let native = native();
    let run = move |job: PrintJobId, what: Then| {
        store.start(async move {
            let answer = store
                .ask(move |s| async move {
                    match what {
                        Then::Print => api::sale::print_job_retry(&s, job).await,
                        Then::WasPrinted(yes) => api::sale::print_job_resolve(&s, job, yes).await,
                        Then::LetGo => api::sale::print_job_let_go(&s, job).await,
                    }
                })
                .await;
            match answer {
                Ok(job) if job.status == "failed" => {
                    store.notices.problem(failure(job.error_code.as_deref()));
                }
                Ok(_) => {}
                Err(e) => store.report(&e),
            }
            native.look_for_waiting();
        });
    };
    when(
        move || native.waiting.with(|w| !w.is_empty()),
        move || {
            view()
                .gap_2()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("receipts.waiting_receipts")))
                .child(ui::strong(|| t!("receipts.waiting_receipts")))
                .child(each(
                    move || {
                        native
                            .waiting
                            .with(|w| w.iter().take(LISTED).cloned().collect::<Vec<_>>())
                    },
                    |w| w.job_id,
                    move |w, _| {
                        let (job, sure) = untracked(|| w.with(|w| (w.job_id, w.never_printed)));
                        ui::row()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(140.0))
                                    .child(ui::body(move || w.with(|w| w.receipt_number.clone())))
                                    .child(ui::caption(move || {
                                        w.with(|w| {
                                            let why = if w.never_printed {
                                                failure(w.error_code.as_deref())
                                            } else {
                                                t!("receipts.did_it_print")
                                            };
                                            format!("{} · {why}", moment(&w.asked_at))
                                        })
                                    })),
                            )
                            .children(sure.then(|| {
                                ui::button(
                                    Kind::Secondary,
                                    || t!("receipts.print"),
                                    move || run(job, Then::Print),
                                )
                            }))
                            .children((!sure).then(|| {
                                ui::button(
                                    Kind::Secondary,
                                    || t!("receipts.printed"),
                                    move || run(job, Then::WasPrinted(true)),
                                )
                            }))
                            .children((!sure).then(|| {
                                ui::button(
                                    Kind::Secondary,
                                    || t!("receipts.not_printed_reprint"),
                                    move || run(job, Then::WasPrinted(false)),
                                )
                            }))
                            .child(ui::tool_button(
                                icons::X,
                                || t!("receipts.let_it_go"),
                                move || run(job, Then::LetGo),
                            ))
                    },
                ))
                .child(when(
                    move || {
                        native
                            .waiting
                            .with(|w| w.iter().filter(|w| w.never_printed).count() > 1)
                    },
                    move || {
                        ui::icon_button(
                            Kind::Primary,
                            icons::PRINTER,
                            || t!("receipts.print_them_all"),
                            move || native.print_waiting(false),
                        )
                    },
                ))
        },
    )
}

#[derive(Clone, Copy)]
enum Then {
    Print,
    WasPrinted(bool),
    LetGo,
}

fn printer_tone(p: &PrinterStatusDto) -> Tone {
    match p.state.as_str() {
        "ready" => Tone::Good,
        "warning" => Tone::Warning,
        "offline" => Tone::Danger,
        _ => Tone::Neutral,
    }
}

fn printer_text(p: &PrinterStatusDto) -> String {
    let or = |words: String| p.trouble.map_or(words, trouble_in_short);
    match p.state.as_str() {
        "ready" => t!("checkout.printer_ready"),
        "warning" => t!("checkout.printer_state", state = or(t!("checkout.check_it"))),
        "offline" => t!("checkout.printer_state", state = or(t!("common.offline"))),
        _ => t!("checkout.printer_set_up"),
    }
}
