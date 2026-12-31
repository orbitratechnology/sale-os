//! A receipt on screen, on paper and as a PDF. It is laid out by the runtime, so all three are
//! the same receipt.

use super::errors::describe;
use super::native::native;
use super::state::{Till, till};
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::{CashSessionId, ReturnId, SaleId};
use pos_runtime::api;
use pos_runtime::dto::{PdfPaperDto, PrintJobDto, ReceiptDto};
use pos_runtime::{ApiError, AppServices};
use std::future::Future;
use std::sync::Arc;

/// What is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    Sale(SaleId),
    Return(ReturnId),
    /// The tax invoice of a sale.
    TaxInvoice(SaleId),
    /// The Z summary of a drawer session; `None`: of the last one closed on this till.
    Z(Option<CashSessionId>),
}

impl Paper {
    async fn read(self, s: &AppServices, mm: u32) -> Result<Option<ReceiptDto>, ApiError> {
        Ok(match self {
            Paper::Sale(id) => Some(api::sale::receipt_get(s, Some(id), Some(mm)).await?),
            Paper::Return(id) => Some(api::sale::return_receipt_get(s, id, Some(mm)).await?),
            Paper::TaxInvoice(id) => api::sale::tax_invoice_get(s, id, Some(mm)).await?,
            Paper::Z(id) => Some(api::cash::cash_session_z_get(s, id, Some(mm)).await?),
        })
    }

    async fn print(self, s: &AppServices) -> Result<PrintJobDto, ApiError> {
        match self {
            Paper::Sale(id) => api::sale::receipt_print(s, Some(id)).await,
            Paper::Return(id) => api::sale::return_receipt_print(s, id).await,
            Paper::TaxInvoice(id) => api::sale::tax_invoice_print(s, id).await,
            Paper::Z(id) => api::cash::cash_session_z_print(s, id).await,
        }
    }

    async fn save(
        self,
        s: &AppServices,
        paper: PdfPaperDto,
    ) -> Result<Option<pos_runtime::dto::SavedFileDto>, ApiError> {
        match self {
            Paper::Sale(id) => api::sale::receipt_export_pdf(s, Some(id), None, paper).await,
            Paper::Return(id) => api::sale::receipt_export_pdf(s, None, Some(id), paper).await,
            Paper::TaxInvoice(id) => api::sale::tax_invoice_export_pdf(s, id, paper).await,
            Paper::Z(id) => api::cash::cash_session_z_export_pdf(s, id, paper).await,
        }
    }
}

/// Prints the last sale's receipt, from its key: what became of it comes as a message.
pub fn print_last(store: Till) {
    store.start(async move {
        match store
            .ask(|s| async move { api::sale::receipt_print(&s, None).await })
            .await
        {
            Ok(job) => match job.status.as_str() {
                "completed" => store.notices.done(t!("receipts.printed_2")),
                "unknown" => store
                    .notices
                    .problem(t!("receipts.print_status_unknown_did_it_print")),
                _ => store.notices.problem(failure(job.error_code.as_deref())),
            },
            Err(e) => store.report(&e),
        }
        native().look_for_waiting();
    });
}

/// Print and save. `at_once`: the shop prints every receipt by itself.
pub fn controls(paper: Paper, at_once: bool) -> impl IntoElement {
    controls_asked(paper, at_once, || 0)
}

/// The same, which also prints each time `asked` changes.
pub fn controls_asked(paper: Paper, at_once: bool, asked: impl Fn() -> u32 + 'static) -> impl IntoElement {
    let store = till();
    let job = signal(None::<PrintJobDto>);
    let problem = signal(None::<String>);
    let busy = signal(false);
    let native = native();
    let run = move |work: PrintWork| {
        if busy.get_untracked() {
            return;
        }
        batch(|| {
            busy.set(true);
            problem.set(None);
        });
        // The till's own work: whoever goes on to the next customer meanwhile still hears of it.
        store.start(async move {
            let answer = store
                .ask(move |s| async move {
                    match work {
                        PrintWork::Print => paper.print(&s).await,
                        PrintWork::Retry(id) => api::sale::print_job_retry(&s, id).await,
                        PrintWork::Answer(id, printed) => api::sale::print_job_resolve(&s, id, printed).await,
                    }
                })
                .await;
            let printed = matches!(&answer, Ok(now) if now.status == "completed");
            // One that did not reach paper waits; one that did shows that the printer is back.
            native.printed(printed);
            if untracked(|| busy.try_get()).is_none() {
                return;
            }
            busy.set(false);
            match answer {
                Ok(now) => job.set(Some(now)),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    if at_once {
        run(PrintWork::Print);
    }
    let seen = stored(untracked(&asked));
    effect(move || {
        let now = asked();
        if seen.with(|n| std::mem::replace(n, now)) != now {
            untracked(|| run(PrintWork::Print));
        }
    });
    let state = computed(move || job.with(|j| j.as_ref().map(|j| (j.job_id, j.status.clone()))));
    view()
        .gap_2()
        .child(
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(
                    ui::icon_button(
                        Kind::Secondary,
                        icons::PRINTER,
                        move || {
                            if busy.get() {
                                t!("receipts.printing")
                            } else if job.with(Option::is_some) {
                                t!("receipts.print_another_copy")
                            } else {
                                t!("receipts.print_receipt")
                            }
                        },
                        move || run(PrintWork::Print),
                    )
                    .disabled(move || busy.get())
                    .flex_grow(1.0),
                )
                .child(save_button(store, paper)),
        )
        .child(dynamic(move || {
            let (id, status) = state.get()?;
            Some(untracked(|| match status.as_str() {
                "completed" => {
                    let again = job.with(|j| j.as_ref().is_some_and(|j| j.reprint));
                    ui::toned(Tone::Good, move || {
                        if again {
                            t!("receipts.reprint_printed")
                        } else {
                            t!("receipts.printed_2")
                        }
                    })
                    .text_sm()
                    .into_element()
                }
                // Nobody knows but the person looking at the printer.
                "unknown" => ui::banner(Tone::Warning, || t!("receipts.print_status_unknown_did_it_print"))
                    .flex_wrap()
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("receipts.printed"),
                        move || run(PrintWork::Answer(id, true)),
                    ))
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("receipts.not_printed_reprint"),
                        move || run(PrintWork::Answer(id, false)),
                    ))
                    .into_element(),
                _ => {
                    let code = job.with(|j| j.as_ref().and_then(|j| j.error_code.clone()));
                    ui::banner(Tone::Danger, move || failure(code.as_deref()))
                        .flex_wrap()
                        .child(ui::button(
                            Kind::Secondary,
                            || t!("receipts.try_again"),
                            move || run(PrintWork::Retry(id)),
                        ))
                        .into_element()
                }
            }))
        }))
        .child(dynamic(move || {
            problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
}

#[derive(Clone, Copy)]
enum PrintWork {
    Print,
    Retry(pos_domain::PrintJobId),
    Answer(pos_domain::PrintJobId, bool),
}

/// Why a receipt is not on paper.
pub fn failure(code: Option<&str>) -> String {
    match code {
        Some("paper_out") => t!("receipts.the_printer_is_out_of_paper"),
        Some("cover_open") => t!("receipts.the_printer_cover_is_open_close"),
        Some("disconnected") => t!("receipts.the_printer_is_not_connected_check"),
        _ => t!("receipts.the_printer_refused_the_receipt_check"),
    }
}

fn save_button(store: Till, paper: Paper) -> impl IntoElement {
    let save = move |size: PdfPaperDto| {
        save_file(store, move |s| async move { paper.save(&s, size).await });
    };
    ui::row()
        .flex_wrap()
        .gap_2()
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .child(
            ui::icon_button(
                Kind::Secondary,
                icons::FILE_DOWN,
                || t!("receipts.save_as_pdf"),
                move || save(PdfPaperDto::Receipt),
            )
            .flex_grow(1.0),
        )
        .child(
            ui::button(
                Kind::Secondary,
                || t!("receipts.save_a4_pdf"),
                move || save(PdfPaperDto::A4),
            )
            .flex_grow(1.0),
        )
}

/// Asks where, writes a file, and says where it went.
pub fn save_file<F>(store: Till, work: impl FnOnce(Arc<AppServices>) -> F + 'static)
where
    F: Future<Output = Result<Option<pos_runtime::dto::SavedFileDto>, ApiError>> + Send + 'static,
{
    store.start(async move {
        match store.ask(work).await {
            Ok(Some(file)) => store.notices.done(t!("common.saved_file", file = file.file_name)),
            Ok(None) => {} // changed their mind
            Err(e) => store
                .notices
                .problem(t!("receipts.the_pdf_was_not_saved_why", why = describe(&e))),
        }
    });
}

/// The receipt as it will be on paper of the chosen width.
pub fn preview(paper: Paper) -> impl IntoElement {
    let store = till();
    let wide = signal(true);
    let shown = signal(None::<Option<ReceiptDto>>);
    let problem = signal(None::<String>);
    effect(move || {
        let mm = if wide.get() { 80 } else { 58 };
        spawn(async move {
            match store.ask(move |s| async move { paper.read(&s, mm).await }).await {
                Ok(r) => shown.set(Some(r)),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    });
    view()
        .gap_3()
        .child(
            ui::row()
                .justify_between()
                .gap_3()
                .child(ui::muted(|| t!("receipts.paper_width")))
                .child(ui::segmented(
                    move || wide.get(),
                    vec![
                        (false, Box::new(|| "58 mm".to_owned()) as Box<dyn Fn() -> String>),
                        (true, Box::new(|| "80 mm".to_owned())),
                    ],
                    move |w| wide.set(w),
                )),
        )
        .child(dynamic(move || {
            problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .child(dynamic(move || {
            Some(match shown.get() {
                None => ui::muted(|| t!("receipts.loading_receipt")).into_element(),
                Some(None) => ui::muted(|| t!("receipts.no_tax_invoice_was_issued_for")).into_element(),
                Some(Some(r)) => sheet(&r),
            })
        }))
}

/// Around what is printed.
const EDGE: f32 = 14.0;

/// Paper: the columns stay columns, so the letters are all of one width. They are as small as the
/// amounts at the right need to be in sight; on less room than that it scrolls sideways.
fn sheet(r: &ReceiptDto) -> AnyElement {
    let name = format!("{} {}", t!("common.receipt"), r.receipt_number);
    let columns = r.lines.iter().map(|l| l.text.chars().count()).max().unwrap_or(0);
    let columns = f32::from(u8::try_from(columns).unwrap_or(48).max(32));
    let room = signal(0.0_f32);
    let size = computed(move || {
        // A letter is this share of its height wide.
        let fits = (room.get() - 2.0 * EDGE) / (columns * 0.605);
        fits.clamp(9.0, 12.5)
    });
    ui::scroller()
        .on_layout(move |at: &Bounds<Points>| room.set(at.size.width.0))
        .horizontal()
        .rounded(px(8.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .role(AccessibilityRole::Group)
        .label(SharedString::from(name))
        .child(view().p(px(EDGE)).children(r.lines.iter().map(move |l| {
            let bold = l.bold;
            ui::body(isolated(&l.text))
                .font_family("monospace")
                .text_size(move || px(size.get()))
                .line_height(move || px(size.get() * 1.4))
                .whitespace_nowrap()
                .font_weight(if bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
        })))
        .into_element()
}

/// Keeps every field of a line with right-to-left text in its own column, as the printer and the
/// PDF do: each field orders itself, and the runs of spaces between fields stay between them.
fn isolated(line: &str) -> String {
    let rtl =
        |c: char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}');
    if !line.chars().any(rtl) {
        return if line.is_empty() {
            " ".to_owned()
        } else {
            line.to_owned()
        };
    }
    let mut out = String::with_capacity(line.len() + 12);
    let mut field = String::new();
    let mut spaces = String::new();
    let close = |field: &mut String, out: &mut String| {
        if !field.is_empty() {
            out.push('\u{2068}');
            out.push_str(field);
            out.push('\u{2069}');
            field.clear();
        }
    };
    for c in line.chars() {
        if c == ' ' {
            spaces.push(c);
            continue;
        }
        if spaces.len() >= 2 {
            close(&mut field, &mut out);
            out.push_str(&spaces);
        } else {
            field.push_str(&spaces);
        }
        spaces.clear();
        field.push(c);
    }
    close(&mut field, &mut out);
    out.push_str(&spaces);
    out
}

#[cfg(test)]
mod tests {
    use super::isolated;

    #[test]
    fn right_to_left_fields_keep_their_columns() {
        assert_eq!(isolated("Tea 1     120.00"), "Tea 1     120.00");
        assert_eq!(
            isolated("שלום עולם     120.00"),
            "\u{2068}שלום עולם\u{2069}     \u{2068}120.00\u{2069}"
        );
        assert_eq!(isolated(""), " ");
    }
}
