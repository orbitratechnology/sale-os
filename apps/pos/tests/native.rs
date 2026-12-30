//! The system around the window: the tray, the menu, notifications, the customer's screen, and
//! closing. The platform here only records what the app asked for.
#![allow(clippy::disallowed_types)] // NSH gives event ids as floats.

mod support;

use nsh_core::desktop::{DesktopCommand, MenuItem, Tray};
use nsh_core::notifications::{Notification, NotificationCommand, NotificationEvent};
use nsh_core::{Command, EventKind, EventPayload, PayloadValue, ROOT_ID};
use pos_runtime::api;
use pos_runtime::dto::{ProductFilterDto, ProductStatusDto};
use std::time::Duration;
use support::{At, OWNER_PIN, TestTill};

fn shop(at: At) -> TestTill {
    let mut till = TestTill::stocked_with(at, |config| {
        config.environment.notifications = true;
    });
    till.settle();
    till
}

fn tray(till: &TestTill) -> Tray {
    till.app
        .screen()
        .commands()
        .iter()
        .rev()
        .find_map(|(_, c)| match c {
            Command::Desktop(d) => match d.as_ref() {
                DesktopCommand::SetTray(tray) => tray.clone(),
                _ => None,
            },
            _ => None,
        })
        .expect("the till has a tray icon")
}

fn labels(items: &[MenuItem]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            MenuItem::Action(a) => Some(a.label.clone()),
            MenuItem::Submenu { label, .. } => Some(label.clone()),
            MenuItem::Separator => None,
        })
        .collect()
}

/// Chooses an item of the tray's menu, as the system reports it.
fn choose(till: &mut TestTill, label: &str) {
    let id = tray(till)
        .menu
        .iter()
        .find_map(|i| match i {
            MenuItem::Action(a) if a.label == label => Some(a.id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {label:?} in {:?}", labels(&tray(till).menu)));
    till.app.engine().control().dispatch_event(
        ROOT_ID,
        EventKind::Menu,
        EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(id)))]),
    );
    till.settle();
}

fn menus(till: &TestTill) -> Vec<MenuItem> {
    till.app
        .screen()
        .commands()
        .iter()
        .rev()
        .find_map(|(_, c)| match c {
            Command::Desktop(d) => match d.as_ref() {
                DesktopCommand::SetMenu(Some(items)) => Some(items.to_vec()),
                _ => None,
            },
            _ => None,
        })
        .expect("the till has a menu")
}

fn told(till: &TestTill) -> Vec<Notification> {
    till.app
        .screen()
        .commands()
        .iter()
        .filter_map(|(_, c)| match c {
            Command::Notification(NotificationCommand::Show { notification, .. }) => {
                Some(notification.clone())
            }
            _ => None,
        })
        .collect()
}

fn press_notification(till: &mut TestTill, id: &str) {
    till.app.engine().control().dispatch_event(
        ROOT_ID,
        EventKind::Notification,
        EventPayload::Map(vec![(NotificationEvent::PRESSED, PayloadValue::Str(id.into()))]),
    );
    till.settle();
}

fn quits(till: &mut TestTill) {
    for _ in 0..100 {
        if till.app.quit() {
            return;
        }
        till.app.wait(Duration::from_millis(100)).unwrap();
    }
    panic!("the app is still there: {:?}", till.texts());
}

fn lock(till: &mut TestTill) {
    till.keys(&["f12"]);
    till.app
        .wait_for_gone("This sale", Duration::from_secs(5))
        .unwrap();
}

/// The shop has one person: the PIN is asked for at once.
fn unlock(till: &mut TestTill) {
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("This sale");
    till.settle();
}

/// The tea is sold down to its low-stock level.
fn tea_runs_low(till: &TestTill) {
    let all = ProductFilterDto {
        query: "tea".into(),
        status: ProductStatusDto::Active,
        track_stock: None,
        category_id: None,
        low_stock: false,
    };
    let row = till
        .run(api::sale::product_list(&till.services, all, 0, 1))
        .unwrap()
        .rows
        .remove(0);
    let tea = till
        .run(api::sale::product_get(&till.services, row.product_id))
        .unwrap();
    let mut input = support::edited(&tea);
    input.variants[0].track_stock = true;
    input.variants[0].low_stock_threshold = Some(pos_domain::Quantity::from_milli(5_000));
    till.run(api::sale::product_update(
        &till.services,
        row.product_id,
        tea.version,
        input,
    ))
    .unwrap();
}

#[test]
fn the_tray_follows_who_is_signed_in() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    let open = labels(&tray(&till).menu);
    for item in ["Open Sale OS", "Back up now", "Lock", "Quit Sale OS"] {
        assert!(open.iter().any(|l| l == item), "{item} in {open:?}");
    }

    choose(&mut till, "Back up now");
    till.see("Backup written");
    let made = till.run(api::backup::backup_status(&till.services)).unwrap();
    assert!(made.backups.iter().any(|b| b.kind == "manual"));

    choose(&mut till, "Lock");
    till.see("Nuwan");
    till.until("the tray of a locked till", |till| {
        labels(&tray(till).menu) == ["Open Sale OS", "Locked", "Quit Sale OS"]
    });
}

#[test]
fn the_menu_holds_what_this_person_may_do() {
    let mut till = shop(At::SignIn);
    till.see("Kamala");
    assert_eq!(labels(&menus(&till)), ["File"]);

    till.sign_in("Kamala", support::CASHIER_PIN);
    assert_eq!(
        labels(&menus(&till)),
        ["File", "Sell", "Stock", "Records", "Help"]
    );
    let records = menus(&till)
        .into_iter()
        .find_map(|m| match m {
            MenuItem::Submenu { label, items, .. } if label == "Records" => Some(labels(&items)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        records,
        ["Sales"],
        "reports and the audit log are not a cashier's"
    );
}

#[test]
fn closing_writes_a_backup_first() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    till.app.press_window_close("main").unwrap();
    quits(&mut till);
    let kinds = till.run(api::backup::backup_status(&till.services)).unwrap();
    let written = kinds.backups.iter().filter(|b| b.kind == "shutdown").count();
    assert_eq!(written, 1);
}

#[test]
fn the_window_can_close_to_the_tray() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    till.keys(&["ctrl+,"]);
    till.press("Business");
    till.press("This device");
    till.press("role:switch[Keep running when the window is closed]");
    till.app.press_window_close("main").unwrap();
    assert!(!till.app.quit());
    let visible = |till: &mut TestTill| till.app.window_state("main").unwrap().unwrap().visible;
    assert!(!visible(&mut till));

    // Starting Sale OS again brings it back.
    till.app.reopen().unwrap();
    assert!(visible(&mut till));

    till.app.quit_request().unwrap();
    quits(&mut till);
}

#[test]
fn a_product_that_runs_low_is_told_once_and_leads_to_the_stock() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    till.app.wait(Duration::from_secs(1)).unwrap();
    tea_runs_low(&till);
    // Who signs in next is told what became low meanwhile.
    lock(&mut till);
    unlock(&mut till);
    till.app.wait(Duration::from_secs(1)).unwrap();
    let low: Vec<_> = told(&till).into_iter().filter(|n| n.id == "stock").collect();
    assert_eq!(low.len(), 1, "{low:?}");
    assert_eq!(low[0].body, "Ceylon tea 100 g is running low.");

    lock(&mut till);
    unlock(&mut till);
    till.app.wait(Duration::from_secs(1)).unwrap();
    assert_eq!(told(&till).iter().filter(|n| n.id == "stock").count(), 1);

    press_notification(&mut till, "stock");
    till.see("Receive and adjust");
}

#[test]
fn a_notification_pressed_while_locked_asks_for_the_pin() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    lock(&mut till);
    assert!(
        till.app
            .screen()
            .commands()
            .iter()
            .any(|(_, c)| matches!(c, Command::Notification(NotificationCommand::CloseAll)))
    );
    press_notification(&mut till, "stock");
    unlock(&mut till);
    till.see("Scan the first item");
}

#[test]
fn the_customer_sees_the_cart_the_total_and_the_change() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    till.run(async {
        let key = "payments.qr_code";
        let all = api::app::settings_get(&till.services).await.unwrap();
        let now = all.iter().find(|s| s.key == key).unwrap().version;
        let code = "0002010102110216411111111111111126300012lk.lankaqr.0011000100200155204541153031445802LK5912NUWAN STORES6007COLOMBO6304CB8B";
        api::app::settings_update(&till.services, key.into(), code.into(), now)
            .await
            .unwrap();
    });
    till.keys(&["ctrl+,"]);
    till.press("Business");
    till.press("This device");
    till.press("role:switch[Customer screen]");
    till.settle();
    assert_eq!(till.app.window_ids().unwrap(), ["main", "customer"]);
    till.see("Welcome");

    till.keys(&["escape", "escape"]);
    till.scan("4791234567891");
    till.see("1 × 250.00");
    assert!(!till.app.shows("Welcome"));

    till.settle();
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    // Their bank app reads the shop's code from there too.
    till.keys(&["f5"]);
    till.see("Scan to pay");
    till.keys(&["f2"]);
    till.settle();
    assert!(!till.app.shows("Scan to pay"));
    till.app.type_text("label:Cash received (LKR)", "300").unwrap();
    till.keys(&["enter"]);
    till.see("Thank you");
    till.see("Total 250.00");

    // Closing it turns the choice off.
    till.app.press_window_close("customer").unwrap();
    assert_eq!(till.app.window_ids().unwrap(), ["main"]);
}

#[test]
fn a_backup_that_fails_is_known_until_one_succeeds() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    // A file where the folder should be, as when a disk is gone.
    let folder = till.dir.path().join("backups");
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap();
    }
    std::fs::write(&folder, "").unwrap();
    till.run(api::backup::backup_now(&till.services)).unwrap_err();
    assert!(till.services.backup_trouble());
    assert!(told(&till).is_empty(), "the till looks once a minute");

    std::fs::remove_file(&folder).unwrap();
    choose(&mut till, "Back up now");
    till.see("Backup written");
    assert!(!till.services.backup_trouble());
}

#[test]
fn reports_open_beside_the_till_and_close_with_the_session() {
    let mut till = shop(At::Till);
    till.see("Scan the first item");
    till.press("Reports");
    till.press("Open in its own window");
    till.settle();
    assert_eq!(till.app.window_ids().unwrap(), ["main", "reports"]);
    till.see("Daily sales");
    till.see("Scan the first item");

    choose(&mut till, "Lock");
    till.see("role:group[PIN for Nuwan]");
    assert_eq!(till.app.window_ids().unwrap(), ["main"]);
    unlock(&mut till);
    assert_eq!(till.app.window_ids().unwrap(), ["main"]);
}
