//! Which Sale OS this is, and the file that support asks for.

use super::{setting, stack};
use crate::till::records;
use crate::till::state::till;
use crate::ui::{self, Kind};
use nsh_core::prelude::*;
use pos_runtime::api::info;

pub(super) fn about() -> impl IntoElement {
    let store = till();
    let info = records::load(store, || (), |s, ()| async move { info::app_info(&s).await });
    info.show(move |i| {
        let version = i.version.clone();
        stack([
            setting(
                || "Sale OS".to_owned(),
                move || t!("settings.version_n", version = version),
                view(),
            )
            .into_element(),
            setting(
                || t!("settings.report_for_support"),
                || t!("settings.the_tills_state_and_logs_without"),
                ui::button(
                    Kind::Secondary,
                    || t!("settings.save_a_report"),
                    move || store.save_diagnostics(),
                ),
            )
            .into_element(),
        ])
    })
}
