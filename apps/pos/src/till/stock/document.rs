//! A posted stock document: who posted it, why, and what it changed. It cannot be edited; a new
//! one corrects it.

use super::history::change;
use crate::till::record::Trail;
use crate::till::records::load;
use crate::till::state::Till;
use crate::till::words;
use crate::ui::{self, Brief};
use nsh_core::prelude::*;
use pos_domain::InventoryDocumentId;
use pos_runtime::api;
use pos_runtime::dto::StockDocumentDto;

pub fn pane(store: Till, trail: Trail, id: InventoryDocumentId) -> AnyElement {
    let doc = load(
        store,
        move || id,
        |s, id| async move { api::sale::stock_document_get(&s, id).await },
    );
    ui::pane(
        move || {
            doc.get().map_or_else(
                || t!("common.stock_document"),
                |d| format!("{} {}", words::stored_document(&d.doc_type), d.document_no),
            )
        },
        trail.way_back(),
        move || trail.close(),
        doc.show(move |d| shown(store, d)),
        view(),
    )
    .into_element()
}

fn shown(store: Till, d: &StockDocumentDto) -> View {
    let about: Vec<View> = [
        (
            t!("common.reason"),
            d.reason.as_deref().map(words::stored_adjust_reason),
        ),
        (t!("records.supplier"), d.supplier_name.clone()),
        (t!("records.reference"), d.reference.clone()),
        (t!("common.note"), d.note.clone()),
    ]
    .into_iter()
    .filter_map(|(name, value)| {
        let value = value.filter(|v| !v.is_empty())?;
        Some(
            ui::row()
                .items_start()
                .justify_between()
                .gap_4()
                .py(px(3.0))
                .child(ui::muted(name))
                .child(ui::body(value).flex_shrink(1.0).text_right()),
        )
    })
    .collect();
    let items = d
        .lines
        .iter()
        .map(|l| Brief {
            mark: Some(ui::Mark::Product(l.look)),
            title: l.name.clone(),
            detail: words::joined([
                l.sku.clone().unwrap_or_default(),
                words::bucket(&l.bucket),
                l.unit_cost
                    .map(|c| format!("{} {}", t!("records.unit_cost"), store.money(c)))
                    .unwrap_or_default(),
            ]),
            value: String::new(),
            state: Some(change(l.delta)),
        })
        .collect();
    view()
        .gap_4()
        .child(ui::muted(words::joined([
            d.local_time.clone(),
            t!("records.posted_by_name", name = d.actor_name),
            d.approver_name
                .as_ref()
                .map(|n| t!("common.approved_by_name", name = n))
                .unwrap_or_default(),
        ])))
        .children((!about.is_empty()).then(|| {
            view()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("records.about_this_document")))
                .children(about)
        }))
        .child(ui::lines(|| t!("common.lines"), items))
        .child(ui::caption(|| t!("records.a_posted_document_cannot_be_changed")))
}
