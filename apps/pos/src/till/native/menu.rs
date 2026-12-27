//! The application menu: every command, with its key, where the system shows menus.

use super::{Native, back_up};
use crate::till::shell::{Command, Group};
use crate::till::state::{Stage, Till};
use nsh_core::desktop::MenuRole;
use nsh_core::element::desktop::{MenuItem, set_application_menu};
use nsh_core::prelude::*;

pub(super) fn follow(native: Native) {
    let till = native.till;
    let overlays = use_context::<crate::ui::Overlays>();
    effect(move || {
        let open = till.stage() == Stage::Open;
        // Under a dialog the dialog comes first, as with keys.
        let waiting = overlays.is_some_and(crate::ui::Overlays::any) || till.waiting().is_some();
        let item = |command: Command| command_item(command, till, !waiting);
        let mut menus = Vec::new();
        let mut file = Vec::new();
        if open {
            if Command::Settings.offered(till) {
                file.push(item(Command::Settings));
            }
            if till.owns() {
                file.push(MenuItem::new(t!("native.back_up_now")).on_select(move || back_up(till)));
            }
            file.extend([item(Command::Lock), MenuItem::separator()]);
        }
        file.push(MenuItem::role(MenuRole::Close));
        menus.push(MenuItem::submenu(t!("native.file"), file));
        if open {
            menus.extend(Group::ALL.map(|group| {
                let items = group.commands().iter().copied();
                MenuItem::submenu(group.name(), items.filter(|c| c.offered(till)).map(item))
            }));
            menus.push(MenuItem::submenu(
                t!("native.help"),
                [MenuItem::new(t!("checkout.save_diagnostics")).on_select(move || till.save_diagnostics())],
            ));
        }
        set_application_menu(menus);
    });
}

fn command_item(command: Command, till: Till, enabled: bool) -> MenuItem {
    let item = MenuItem::new(command.name())
        .disabled(!enabled)
        .on_select(move || command.run(till));
    match command.key() {
        Some(key) => item.shortcut(key),
        None => item,
    }
}
