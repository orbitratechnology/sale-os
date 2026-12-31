//! Everything a key, the sidebar, the menu or the palette can do, once: its name, its key, who
//! may do it and what it does. `docs/keyboard.md` lists the same keys.

use crate::till::state::{Screen, Till};
use crate::ui::{Mark, icons};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    Till,
    Returns,
    Sales,
    Drawer,
    Products,
    Stock,
    Reports,
    Audit,
    Settings,
    Lock,
}

/// How the sidebar groups the screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Sell,
    Stock,
    Records,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Sell, Group::Stock, Group::Records];

    pub fn name(self) -> String {
        match self {
            Group::Sell => t!("shell.sell"),
            Group::Stock => t!("common.stock"),
            Group::Records => t!("shell.records"),
        }
    }

    pub fn commands(self) -> &'static [Command] {
        match self {
            Group::Sell => &[Command::Till, Command::Returns, Command::Drawer],
            Group::Stock => &[Command::Products, Command::Stock],
            Group::Records => &[Command::Sales, Command::Reports, Command::Audit],
        }
    }
}

impl Command {
    pub const ALL: [Command; 10] = [
        Command::Till,
        Command::Returns,
        Command::Drawer,
        Command::Products,
        Command::Stock,
        Command::Sales,
        Command::Reports,
        Command::Audit,
        Command::Settings,
        Command::Lock,
    ];

    pub fn name(self) -> String {
        match self {
            Command::Till => t!("common.till"),
            Command::Returns => t!("common.returns"),
            Command::Sales => t!("common.sales"),
            Command::Drawer => t!("common.cash_drawer"),
            Command::Products => t!("common.products"),
            Command::Stock => t!("common.stock"),
            Command::Reports => t!("common.reports"),
            Command::Audit => t!("common.audit_log"),
            Command::Settings => t!("common.settings"),
            Command::Lock => t!("common.lock"),
        }
    }

    pub fn key(self) -> Option<&'static str> {
        Some(match self {
            Command::Returns => "f7",
            Command::Sales => "f8",
            Command::Drawer => "f10",
            Command::Products => "f6",
            // F11 is the system's full-screen key and cannot be bound.
            Command::Stock => "shift+f6",
            Command::Lock => "f12",
            Command::Settings => "mod+,",
            Command::Till | Command::Reports | Command::Audit => return None,
        })
    }

    pub fn icon(self) -> ImageAsset {
        match self {
            Command::Till => icons::SCAN_BARCODE,
            Command::Returns => icons::UNDO_2,
            Command::Sales => icons::RECEIPT,
            Command::Drawer => icons::INBOX,
            Command::Products => icons::PACKAGE,
            Command::Stock => icons::BOXES,
            Command::Reports => icons::CHART_COLUMN,
            Command::Audit => icons::CLIPBOARD_LIST,
            Command::Settings => icons::SETTINGS,
            Command::Lock => icons::LOCK,
        }
    }

    /// A quiet colour per part of the shop, so that the eye finds its group.
    pub fn tint(self) -> Tint {
        match self {
            Command::Till | Command::Returns | Command::Drawer => Tint::Blue,
            Command::Products | Command::Stock => Tint::Amber,
            Command::Sales | Command::Reports | Command::Audit => Tint::Teal,
            Command::Settings | Command::Lock => Tint::Slate,
        }
    }

    /// Before the title of its screen.
    pub fn mark(self) -> Mark {
        Mark::Icon(self.icon(), self.tint())
    }

    /// Whether this person sees it. The runtime decides what they may do.
    pub fn offered(self, store: Till) -> bool {
        match self {
            Command::Reports | Command::Settings => store.manages(),
            Command::Audit => store.owns(),
            _ => true,
        }
    }

    /// Whether its screen is the one that is open.
    pub fn current(self, store: Till) -> bool {
        match store.screen() {
            Screen::Till => self == Command::Till,
            Screen::Returns { .. } => self == Command::Returns,
            Screen::Sales => self == Command::Sales,
            Screen::Drawer => self == Command::Drawer,
            Screen::Products
            | Screen::Categories
            | Screen::Deals
            | Screen::Import
            | Screen::Labels { .. }
            | Screen::Editor { .. } => self == Command::Products,
            Screen::Stock => self == Command::Stock,
            Screen::Reports => self == Command::Reports,
            Screen::Audit => self == Command::Audit,
            Screen::Settings { .. } | Screen::Conflicts => self == Command::Settings,
        }
    }

    pub fn run(self, store: Till) {
        match self {
            Command::Till => store.go(Screen::Till),
            Command::Returns => store.go(Screen::Returns { receipt: None }),
            Command::Sales => store.go(Screen::Sales),
            Command::Drawer => store.go(Screen::Drawer),
            Command::Products => store.go(Screen::Products),
            Command::Stock => store.go(Screen::Stock),
            Command::Reports => store.go(Screen::Reports),
            Command::Audit => store.go(Screen::Audit),
            Command::Settings => store.go(Screen::Settings { group: None }),
            Command::Lock => store.sign_out(),
        }
    }
}

/// Binds the window's keys while the till is open. They wait while a dialog is.
pub fn bind_keys(store: Till, waiting: impl Fn() -> bool + Clone + 'static) {
    for command in Command::ALL {
        let Some(key) = command.key() else { continue };
        let waiting = waiting.clone();
        on_key(key, move |_| {
            if !untracked(&waiting) && untracked(|| command.offered(store)) {
                command.run(store);
            }
        });
    }
    // Bound only while there is a step to take: under a dialog Escape is the dialog's.
    let inside = computed(move || !store.at_till() && !waiting());
    effect(move || {
        if inside.get() {
            // Also from a text field: there is nothing else Escape does in one.
            let always = KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..KeyOptions::default()
            };
            on_key_with("escape", always, move |_| store.back());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::keymap::Keystroke;
    use nsh_core::platform::Os;
    use std::collections::HashSet;

    #[test]
    fn every_key_is_free_on_every_system_and_used_once() {
        for os in [Os::Windows, Os::MacOs, Os::Linux, Os::Android, Os::Ios] {
            let mut used = HashSet::new();
            for command in Command::ALL {
                let Some(key) = command.key() else { continue };
                let key = Keystroke::parse(key, os).unwrap_or_else(|e| panic!("{command:?}: {e}"));
                assert_eq!(key.reserved(os), None, "{command:?} on {os:?}");
                assert!(used.insert(format!("{key:?}")), "{command:?} shares its key");
            }
        }
    }

    #[test]
    fn the_sidebar_shows_every_screen_once() {
        let shown: Vec<Command> = Group::ALL.iter().flat_map(|g| g.commands()).copied().collect();
        for command in Command::ALL {
            let beside = matches!(command, Command::Settings | Command::Lock);
            let times = shown.iter().filter(|c| **c == command).count();
            assert_eq!(times, usize::from(!beside), "{command:?}");
        }
    }
}
