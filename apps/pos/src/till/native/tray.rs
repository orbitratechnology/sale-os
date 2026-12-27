//! The tray: how the till is, and what is needed without opening its window.

use super::{Native, back_up};
use crate::till::shell::Command;
use crate::till::state::{Screen, Stage};
use crate::till::sync_text;
use crate::ui::icons;
use nsh_core::element::desktop::{MenuItem, set_tray, tray};
use nsh_core::platform::Os;
use nsh_core::prelude::*;

/// The app's mark in colour, for the systems whose trays do not tint their icons.
const MARK: ImageAsset = asset!("tray.png");

pub(super) fn follow(native: Native) {
    let till = native.till;
    let sync = computed(move || native.sync.with(|s| s.as_ref().map(sync_text::indicator)));
    effect(move || {
        let open = till.stage() == Stage::Open;
        let mut items = vec![MenuItem::new(t!("native.open_sale_os")).on_select(move || native.show())];
        let says = match (open, sync.get()) {
            (true, Some(sync)) => sync,
            (true, None) => String::new(),
            (false, _) => t!("native.locked"),
        };
        if !says.is_empty() {
            items.push(MenuItem::new(says).disabled(true));
        }
        items.push(MenuItem::separator());
        if open {
            if till.manages() && native.sync.with(|s| s.as_ref().is_some_and(|s| s.conflicts > 0)) {
                items.push(
                    MenuItem::new(t!("checkout.resolve_conflicts")).on_select(move || {
                        native.show();
                        till.go(Screen::Conflicts);
                    }),
                );
            }
            if till.owns() {
                items.push(MenuItem::new(t!("native.back_up_now")).on_select(move || back_up(till)));
            }
            items.push(MenuItem::new(Command::Lock.name()).on_select(move || till.sign_out()));
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::new(t!("native.quit_sale_os")).on_select(move || native.quit()));

        let shop = till.workspace().business_name;
        let tip = if shop.is_empty() {
            "Sale OS".to_owned()
        } else {
            format!("Sale OS · {shop}")
        };
        let icon = if os() == Os::MacOs { icons::STORE } else { MARK };
        set_tray(
            tray()
                .icon(icon)
                .tooltip(tip)
                .menu(items)
                .on_click(move |_| native.show()),
        );
    });
}
