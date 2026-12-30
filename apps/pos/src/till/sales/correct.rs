//! "Cash" was pressed for a card: says how a payment of a finished sale really came in (POS-018).
//! The sale and its receipt stay as they are; the drawer and the reports count it as what it was.

use crate::till::checkout::short_way;
use crate::till::errors::describe;
use crate::till::state::Till;
use crate::till::{marks, money, words};
use crate::ui::{self, Kind, Tone, Width};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::settlement::TenderKind;
use pos_runtime::api;
use pos_runtime::dto::{SaleDetailDto, SaleTenderDto};

const WAYS: [TenderKind; 5] = [
    TenderKind::Cash,
    TenderKind::CardExternal,
    TenderKind::QrExternal,
    TenderKind::BankTransferExternal,
    TenderKind::OtherExternal,
];

/// What a terminal confirmed stays as it is.
pub fn can_be(t: &SaleTenderDto) -> bool {
    t.confirmation_source == "operator" && t.status == "confirmed"
}

/// `close` hears whether something changed.
pub fn correct(store: Till, sale: &SaleDetailDto, close: impl Fn(bool) + Copy + 'static) -> AnyElement {
    let id = sale.sale_id;
    let exponent = sale.currency_exponent;
    let paid: Vec<SaleTenderDto> = sale.tenders.iter().filter(|t| can_be(t)).cloned().collect();
    let which = signal(paid.first().map(|t| t.tender_id));
    let to = signal(None::<TenderKind>);
    let reference = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);
    let several = paid.len() > 1;
    let named: Vec<(String, String)> = paid
        .iter()
        .map(|t| {
            let says = format!(
                "{} · {}",
                words::tender(t.kind),
                money::amount(t.amount, exponent)
            );
            (t.tender_id.to_string(), says)
        })
        .collect();
    let now = computed(move || {
        paid.iter()
            .find(|t| Some(t.tender_id) == which.get())
            .map(|t| t.kind)
    });
    let save = move || {
        let (Some(tender), Some(kind)) = (which.get_untracked(), to.get_untracked()) else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        batch(|| {
            busy.set(true);
            problem.set(None);
        });
        let slip = Some(reference.with_untracked(|r| r.trim().to_owned()))
            .filter(|r| !r.is_empty() && kind != TenderKind::Cash);
        store.approved(
            move |s, token| {
                let slip = slip.clone();
                async move { api::sale::sale_correct_payment(&s, id, tender, kind, slip, token).await }
            },
            move |answer| {
                busy.try_set(false);
                match answer {
                    Ok(_) => {
                        store.notices.done(t!("sales.payment_corrected"));
                        close(true);
                    }
                    // Nobody approved it; that is no fault.
                    Err(e) if e.code == ErrorCode::ApprovalRequired => {}
                    Err(e) => {
                        problem.try_set(Some(describe(&e)));
                    }
                }
            },
        );
    };
    ui::modal(
        || t!("sales.change_how_it_was_paid"),
        Width::Small,
        move || close(false),
        view()
            .gap_4()
            .children(several.then(|| {
                ui::field(
                    || t!("sales.which_payment"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("sales.which_payment"),
                        move || named.clone(),
                        move || which.get().map(|w| w.to_string()).unwrap_or_default(),
                        move |v| {
                            batch(|| {
                                which.set(v.parse().ok());
                                to.set(None);
                            });
                        },
                    ),
                )
            }))
            .child(ui::strong(|| t!("sales.it_was_paid_by")))
            .child(
                ui::row()
                    .role(AccessibilityRole::Group)
                    .label(|| SharedString::from(t!("sales.it_was_paid_by")))
                    .gap(px(6.0))
                    .child(each(
                        move || {
                            WAYS.into_iter()
                                .filter(|k| Some(*k) != now.get())
                                .collect::<Vec<_>>()
                        },
                        |k| *k,
                        move |k: ReadSignal<TenderKind>, _| {
                            let kind = k.get_untracked();
                            ui::way_button(
                                marks::tender(kind),
                                move || short_way(kind),
                                move || words::tender(kind),
                                || "",
                                computed(move || to.get() == Some(kind)),
                                move || to.set(Some(kind)),
                            )
                        },
                    )),
            )
            .child(when(
                move || to.get().is_some_and(|k| k != TenderKind::Cash),
                move || {
                    ui::field(
                        || t!("common.reference_optional"),
                        || Some(t!("returns.terminal_approval_code_never_the_card")),
                        ui::none,
                        ui::text_input(|| t!("common.reference_optional"), reference)
                            .max_length(64)
                            .on_submit(ui::entered(move |_| save())),
                    )
                },
            ))
            .child(ui::muted(|| t!("sales.the_sale_and_its_receipt_stay")))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(ui::dialog_actions(
                move || close(false),
                ui::button(Kind::Primary, || t!("common.save"), save)
                    .disabled(move || busy.get() || to.get().is_none()),
            )),
    )
    .into_element()
}
