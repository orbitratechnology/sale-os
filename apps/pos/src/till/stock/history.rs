//! How an item's stock got to where it is: every movement, newest first, with the sale, return
//! or document it came from.

use crate::till::record::{Record, Trail};
use crate::till::records::load;
use crate::till::state::Till;
use crate::till::{marks, money, words};
use crate::ui::{self, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::Quantity;
use pos_domain::VariantId;
use pos_runtime::api;
use pos_runtime::dto::StockHistoryDto;

/// The newest movements that are shown.
const LATEST: u32 = 200;

pub fn pane(store: Till, trail: Trail, item: VariantId, name: String) -> AnyElement {
    let moves = load(
        store,
        move || item,
        |s, item| async move { api::sale::stock_history(&s, item, LATEST).await },
    );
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
        view(),
    )
    .into_element()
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
