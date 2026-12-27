//! Which Sale OS this is, and the file that support asks for.

use crate::till::native::updates;
use crate::till::records;
use crate::till::state::till;
use crate::ui::{self, Kind, setting, stack};
use nsh_core::prelude::*;
use pos_runtime::api::info;

pub(super) fn about() -> impl IntoElement {
    let store = till();
    let info = records::load(store, || (), |s, ()| async move { info::app_info(&s).await });
    info.show(move |i| {
        let version = i.version.clone();
        let mut parts = vec![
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
        ];
        if updates::known() {
            parts.insert(1, updates().into_element());
        }
        stack(parts)
    })
}

fn updates() -> impl IntoElement {
    setting(
        || t!("settings.updates"),
        || t!("settings.sale_os_asks_before_it_installs"),
        ui::button(Kind::Secondary, || t!("settings.check_for_updates"), updates::ask),
    )
}
