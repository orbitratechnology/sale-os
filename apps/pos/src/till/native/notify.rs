//! Notifications: what someone away from the till would want to know. They name no customer and
//! no amount, each has a setting, and only people who can act on one get it.

use super::{Choice, Native};
use crate::till::checkout::cart::Cart;
use crate::till::state::{Screen, Stage, Till};
use crate::till::words::without_a_copy;
use nsh_core::notifications::Notification;
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use pos_runtime::BackupNotice;
use pos_runtime::api;
use pos_runtime::dto::{ProductFilterDto, ProductStatusDto};
use std::collections::HashSet;
use std::time::Duration;

const BACKUPS: Duration = Duration::from_secs(60);
const STOCK: Duration = Duration::from_secs(300);
/// As many low products as are told apart.
const MANY: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    Stock,
    Printer,
    Backup,
    Conflicts,
}

impl Topic {
    pub const ALL: [Topic; 4] = [Topic::Printer, Topic::Stock, Topic::Backup, Topic::Conflicts];

    /// The notification's id: a newer one of the same kind takes its place.
    fn id(self) -> &'static str {
        match self {
            Topic::Stock => "stock",
            Topic::Printer => "printer",
            Topic::Backup => "backup",
            Topic::Conflicts => "conflicts",
        }
    }

    pub(super) fn kept_as(self) -> &'static str {
        match self {
            Topic::Stock => "tell-stock",
            Topic::Printer => "tell-printer",
            Topic::Backup => "tell-backup",
            Topic::Conflicts => "tell-conflicts",
        }
    }

    pub fn name(self) -> String {
        match self {
            Topic::Stock => t!("native.low_stock"),
            Topic::Printer => t!("native.printer_trouble"),
            Topic::Backup => t!("native.failed_backups"),
            Topic::Conflicts => t!("native.sync_conflicts"),
        }
    }

    pub fn help(self) -> String {
        match self {
            Topic::Stock => t!("native.low_stock_help"),
            Topic::Printer => t!("native.printer_trouble_help"),
            Topic::Backup => t!("native.failed_backups_help"),
            Topic::Conflicts => t!("native.sync_conflicts_help"),
        }
    }

    /// Everyone can put paper in the printer; the rest is for who runs the shop.
    fn concerns(self, till: Till) -> bool {
        self == Topic::Printer || till.manages()
    }

    /// The till itself shows these: they are only for when it is out of sight.
    fn on_the_till(self) -> bool {
        matches!(self, Topic::Printer | Topic::Conflicts)
    }

    /// Where pressing it leads.
    fn screen(self, till: Till) -> Option<Screen> {
        match self {
            Topic::Stock => Some(Screen::Stock),
            Topic::Conflicts if till.manages() => Some(Screen::Conflicts),
            Topic::Backup if till.owns() => Some(Screen::Settings {
                group: Some("backups".into()),
            }),
            _ => None,
        }
    }

    fn tell(self, till: Till, title: String, body: String) {
        let wanted = Choice::Tell(self).on() && self.concerns(till);
        if !wanted || self.on_the_till() && lifecycle() == Lifecycle::Active {
            return;
        }
        spawn(async move {
            if !show_notification(Notification::new(self.id(), title, body)).await {
                tracing::info!("the system did not take the {} notification", self.id());
            }
        });
    }
}

/// Watches for what is worth telling while someone is signed in.
pub(super) fn watch(native: Native, cart: Cart) {
    printer(native);
    conflicts(native);
    backups(native.till);
    stock(native, cart);
}

fn printer(native: Native) {
    let trouble = computed(move || {
        native.printer.with(|p| {
            p.as_ref()
                .filter(|p| p.configured && matches!(p.state.as_str(), "warning" | "offline"))
                .map(|p| p.message.clone().unwrap_or_default())
        })
    });
    effect(move || match trouble.get() {
        Some(message) => untracked(|| {
            let body = if message.is_empty() {
                t!("native.printer_does_not_answer")
            } else {
                message
            };
            Topic::Printer.tell(native.till, t!("native.printer_needs_attention"), body);
        }),
        // Fixed: what was said about it no longer holds.
        None => close_notification(Topic::Printer.id()),
    });
}

fn conflicts(native: Native) {
    let open = computed(move || native.sync.with(|s| s.as_ref().map(|s| s.conflicts)));
    let before = stored(0);
    effect(move || {
        let Some(now) = open.get() else { return };
        let more = before.with(|b| std::mem::replace(b, now)) < now;
        if more {
            untracked(|| {
                Topic::Conflicts.tell(
                    native.till,
                    t!("app.sync_conflicts"),
                    t!("native.changed_here_and_elsewhere"),
                );
            });
        } else if now == 0 {
            close_notification(Topic::Conflicts.id());
        }
    });
}

fn backups(till: Till) {
    spawn(async move {
        let mut before = None;
        loop {
            let now = till.with_services(pos_runtime::AppServices::backup_notice);
            // How many days it is by now is no news.
            let news = now.map(|n| std::mem::discriminant(&n));
            if let Some(notice) = now.filter(|_| news != before) {
                let title = match notice {
                    BackupNotice::Failed => t!("native.backup_failed"),
                    BackupNotice::Old { days } => without_a_copy(days),
                };
                let body = if untracked(|| till.owns()) {
                    t!("native.backup_failed_owner")
                } else {
                    t!("native.backup_failed_manager")
                };
                untracked(|| Topic::Backup.tell(till, title, body));
            } else if now.is_none() && before.is_some() {
                close_notification(Topic::Backup.id());
            }
            before = news;
            timer(BACKUPS).await;
        }
    });
}

/// Tells of products that became low since the last look. What was low when the till opened is on
/// the Stock screen.
fn stock(native: Native, cart: Cart) {
    if !untracked(|| native.till.manages()) {
        return;
    }
    spawn(async move {
        loop {
            look_at_stock(native).await;
            timer(STOCK).await;
        }
    });
    // A sale is what makes most products low.
    let sold = computed(move || cart.done());
    effect(move || {
        if sold.get() {
            spawn(look_at_stock(native));
        }
    });
}

async fn look_at_stock(native: Native) {
    let till = native.till;
    let low = ProductFilterDto {
        query: String::new(),
        status: ProductStatusDto::Active,
        track_stock: Some(true),
        category_id: None,
        low_stock: true,
    };
    let page = till
        .ask(|s| async move { api::sale::product_list(&s, low, 0, MANY).await })
        .await;
    let Ok(page) = page else { return };
    let now: HashSet<_> = page.rows.iter().map(|r| r.product_id).collect();
    let Some(before) = native.low.with(|l| l.replace(now)) else {
        return;
    };
    let new: Vec<&str> = page
        .rows
        .iter()
        .filter(|r| !before.contains(&r.product_id))
        .map(|r| r.name.as_str())
        .collect();
    let body = match new[..] {
        [] => return,
        [one] => t!("native.is_running_low", name = one),
        _ => t!("native.are_running_low", count = new.len()),
    };
    untracked(|| Topic::Stock.tell(till, t!("native.time_to_restock"), body));
}

/// Pressing a notification brings the till to the front, at what it was about.
pub(super) fn open_pressed(native: Native) {
    spawn(async move {
        loop {
            let id = next_notification_press().await;
            let Some(topic) = Topic::ALL.into_iter().find(|t| t.id() == id) else {
                continue;
            };
            untracked(|| {
                native.show();
                let till = native.till;
                // Nobody is signed in: the PIN comes first.
                if till.stage() == Stage::Open
                    && let Some(screen) = topic.screen(till)
                {
                    till.go(screen);
                }
            });
        }
    });
}
