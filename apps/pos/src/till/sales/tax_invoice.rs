//! A sale's VAT tax invoice (D-02, Sri Lanka Gazette 2481/22). A VAT-registered buyer asks for
//! one; it states their TIN, name and address. One per sale; the runtime checks the TINs and
//! builds it from what the sale recorded.

use crate::till::errors::describe;
use crate::till::receipts::{self, Paper};
use crate::till::records::load;
use crate::till::state::Till;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::SaleId;
use pos_runtime::api;

pub fn panel(store: Till, id: SaleId, vat: bool) -> impl IntoElement {
    let invoice = load(
        store,
        move || id,
        |s, id| async move {
            let invoice = api::sale::tax_invoice_get(&s, id, None).await?;
            Ok(invoice.map(|i| i.receipt_number))
        },
    );
    let asking = signal(false);
    view()
        .gap_4()
        .child(invoice.show(move |number| {
            if let Some(number) = number {
                return view()
                    .gap_4()
                    .child(ui::body(t!("sales.issued_number", number = number)))
                    .child(receipts::controls(Paper::TaxInvoice(id), false))
                    .child(receipts::preview(Paper::TaxInvoice(id)));
            }
            if !vat {
                return view().child(ui::muted(|| t!("sales.no_vat_on_this_sale_so")));
            }
            view()
                .gap_3()
                .child(ui::muted(|| t!("sales.as_on_the_buyers_vat_registration")))
                .child(
                    ui::icon_button(
                        Kind::Primary,
                        icons::FILE_TEXT,
                        || t!("sales.issue_tax_invoice"),
                        move || asking.set(true),
                    )
                    .self_start(),
                )
        }))
        .child(when(
            move || asking.get(),
            move || issue(store, id, move || asking.set(false), move || invoice.again()),
        ))
}

fn issue(
    store: Till,
    id: SaleId,
    close: impl Fn() + Copy + 'static,
    issued: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let (tin, name, address) = (
        signal(String::new()),
        signal(String::new()),
        signal(String::new()),
    );
    let busy = signal(false);
    let problem = signal(None::<String>);
    let ready = move || {
        [tin, name, address]
            .iter()
            .all(|f| f.with(|v| !v.trim().is_empty()))
    };
    let submit = move || {
        if busy.get_untracked() || !untracked(ready) {
            return;
        }
        busy.set(true);
        let (tin, name, address) = untracked(|| (tin.get(), name.get(), address.get()));
        // Issued is issued: it must be seen through although the dialog closes.
        spawn(async move {
            let lines = address
                .lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect();
            let (tin, name) = (tin.trim().to_owned(), name.trim().to_owned());
            let answer = store
                .ask(move |s| async move { api::sale::tax_invoice_issue(&s, id, tin, name, lines).await })
                .await;
            busy.set(false);
            match answer {
                Ok(_) => {
                    issued();
                    close();
                }
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    ui::modal(
        || t!("sales.issue_a_tax_invoice"),
        Width::Small,
        close,
        view()
            .gap_4()
            .child(ui::muted(|| t!("sales.as_on_the_buyers_vat_registration")))
            .child(ui::field(
                || t!("sales.buyers_tin_9_digits"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("sales.buyers_tin_9_digits"), tin)
                    .keyboard_type(KeyboardType::Number)
                    .max_length(15)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::field(
                || t!("sales.buyers_name"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("sales.buyers_name"), name)
                    .max_length(120)
                    .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::field(
                || t!("sales.buyers_address_up_to_4_lines"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("sales.buyers_address_up_to_4_lines"), address)
                    .multiline(true)
                    .number_of_lines(3)
                    .max_length(330),
            ))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(ui::dialog_actions(
                close,
                ui::button(
                    Kind::Primary,
                    move || {
                        if busy.get() {
                            t!("sales.issuing")
                        } else {
                            t!("sales.issue_tax_invoice")
                        }
                    },
                    submit,
                )
                .disabled(move || busy.get() || !ready()),
            )),
    )
}
