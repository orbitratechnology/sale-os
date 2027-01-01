//! How an item's stock got to where it is: every movement, newest first, with the sale, return
//! or document it came from.

use crate::till::errors::describe;
use crate::till::record::{Record, Trail};
use crate::till::records::load;
use crate::till::state::Till;
use crate::till::{marks, money, words};
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::stock_docs::{AdjustReason, DocumentType};
use pos_domain::{Quantity, VariantId};
use pos_runtime::dto::{DocumentDraftDto, DocumentLineInputDto, StockHistoryDto};
use pos_runtime::{ApiError, AppServices, api};
use std::sync::Arc;

/// The newest movements that are shown.
const LATEST: u32 = 200;

pub fn pane(store: Till, trail: Trail, item: VariantId, name: String) -> AnyElement {
    let moves = load(
        store,
        move || item,
        |s, item| async move { api::sale::stock_history(&s, item, LATEST).await },
    );
    let counting = signal(false);
    let called = name.clone();
    ui::pane(
        name.clone(),
        trail.way_back(),
        move || trail.close(),
        moves.show(move |moves| {
            if moves.is_empty() {
                return ui::empty(
                    icons::HISTORY,
                    || t!("stock.no_movements_yet"),
                    || t!("stock.sales_and_stock_documents_show_here"),
                );
            }
            let name = name.clone();
            view()
                .role(AccessibilityRole::Group)
                .label(move || SharedString::from(t!("stock.history_name", name = name)))
                .children(moves.iter().map(|m| movement(trail, m)))
        }),
        // Who counts the goods is who may say that the figure is wrong.
        when(
            move || store.manages(),
            move || {
                ui::pane_actions()
                    .child(ui::icon_button(
                        Kind::Secondary,
                        icons::CLIPBOARD_CHECK,
                        || t!("stock.correct_the_count"),
                        move || counting.set(true),
                    ))
                    .child(when(counting, {
                        let called = called.clone();
                        move || {
                            count(store, item, called.clone(), move |corrected| {
                                counting.set(false);
                                if corrected {
                                    moves.again();
                                    trail.changed();
                                }
                            })
                        }
                    }))
            },
        ),
    )
    .into_element()
}

/// Asks what is really there, and records the difference as a count correction. `then` hears whether
/// anything changed.
fn count(
    store: Till,
    item: VariantId,
    name: String,
    then: impl Fn(bool) + Copy + 'static,
) -> impl IntoElement {
    let typed = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let there = money::typed_quantity(&typed.get_untracked()).filter(|q| !q.is_negative());
        let Some(there) = there else {
            problem.set(Some(t!("catalog.enter_a_number_e_g_5")));
            return;
        };
        busy.set(true);
        store.start(async move {
            let done = store.ask(move |s| corrected(s, item, there)).await;
            busy.try_set(false);
            match done {
                Ok(by) => {
                    store.notices.done(if by.is_zero() {
                        t!("stock.the_count_was_right")
                    } else {
                        t!("stock.corrected_by_n", n = change(by).1)
                    });
                    then(!by.is_zero());
                }
                Err(e) => {
                    problem.try_set(Some(describe(&e)));
                }
            }
        });
    };
    ui::modal(
        || t!("stock.correct_the_count"),
        Width::Small,
        move || then(false),
        view()
            .gap_4()
            .child(ui::strong(name))
            .child(ui::field(
                || t!("stock.how_many_are_there_now"),
                || Some(t!("stock.count_what_is_on_the_shelf")),
                move || problem.get(),
                ui::text_input(|| t!("stock.how_many_are_there_now"), Holds::Quantity, typed)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| submit())),
            ))
            .child(ui::dialog_actions(
                move || then(false),
                ui::button(Kind::Primary, || t!("stock.correct_the_count"), submit)
                    .disabled(move || busy.get()),
            )),
    )
}

/// Makes the stock of `item` what was counted; answers with the difference.
async fn corrected(s: Arc<AppServices>, item: VariantId, there: Quantity) -> Result<Quantity, ApiError> {
    let now = api::sale::stock_overview(&s, false)
        .await?
        .rows
        .into_iter()
        .find(|r| r.variant_id == item)
        .map(|r| r.sellable)
        .unwrap_or_default();
    let by = there.checked_sub(now).map_err(ApiError::internal)?;
    if !by.is_zero() {
        let draft = DocumentDraftDto {
            doc_type: DocumentType::Adjustment,
            reason: Some(AdjustReason::CountCorrection),
            supplier_name: None,
            reference: None,
            note: None,
            lines: vec![DocumentLineInputDto {
                variant_id: item,
                quantity: by,
                unit_cost: None,
            }],
        };
        api::sale::inventory_post_document(&s, draft).await?;
    }
    Ok(by)
}

fn movement(trail: Trail, m: &StockHistoryDto) -> impl IntoElement {
    let record = Record::of(&m.source_type, &m.source_id).filter(|_| !m.source_number.is_empty());
    let opens = record.is_some();
    let (tone, delta) = change(m.delta);
    let detail = words::joined([
        m.local_time.clone(),
        m.source_number.clone(),
        m.actor_name.clone(),
        if m.bucket == "damaged" {
            words::bucket(&m.bucket)
        } else {
            String::new()
        },
    ]);
    nsh_base::button()
        .on_press(move || {
            if let Some(record) = record.clone() {
                trail.follow(record);
            }
        })
        .disabled(!opens)
        .flex_row()
        .items_center()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(move || nsh_base::theme().border)
        .hover(move |s| {
            if opens {
                s.bg(move || nsh_base::theme().accent)
            } else {
                s
            }
        })
        .focus_visible(|s| s.bg(move || nsh_base::theme().accent))
        .child(marks::movement(&m.movement_type).show(ui::Slot::Small))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(ui::strong(words::movement(&m.movement_type)))
                .child(ui::caption(detail)),
        )
        .child(ui::toned(tone, delta).tabular_nums())
        .children(opens.then(|| ui::quiet_icon(icons::CHEVRON_RIGHT)))
}

/// A change with its sign.
pub fn change(delta: Quantity) -> (Tone, String) {
    let size = money::quantity(Quantity::from_milli(delta.milli().saturating_abs()));
    if delta.is_negative() {
        (Tone::Danger, format!("−{size}"))
    } else {
        (Tone::Good, format!("+{size}"))
    }
}
