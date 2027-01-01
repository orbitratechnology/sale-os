//! What must never go wrong quietly: money on a card terminal, a sale that is refused, a till
//! that is locked, what the cloud has and has not, and the paper trail.
mod support;

use nsh_core::prelude::*;
use nsh_testing::Headless;
use pos_app::till::sync_text;
use pos_runtime::api;
use pos_runtime::api::device::DeviceInputDto;
use pos_runtime::api::sync::SyncStatusDto;
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill};

const TEA: &str = "4791234567891";

fn open(at: At) -> TestTill {
    let mut till = TestTill::stocked(at);
    if at == At::Till {
        till.see("Scan the first item");
        till.settle();
    }
    till
}

/// A till with a card terminal that decides by the last two digits of the amount.
fn with_terminal() -> TestTill {
    let mut till = open(At::Till);
    till.run(async {
        let terminal = DeviceInputDto {
            device_id: None,
            kind: "payment_terminal".into(),
            role: Some("main".into()),
            name: "Terminal".into(),
            config: serde_json::json!({"provider": "sandbox"}),
            enabled: true,
            base_version: None,
        };
        api::device::device_save(&till.services, terminal).await.unwrap();
    });
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.press("Card (terminal)");
    till.see("Send to terminal");
    till.settle();
    till
}

fn send(till: &mut TestTill, amount: &str) {
    till.typed(amount);
    till.press("Send to terminal");
}

fn says(till: &TestTill, text: &str) -> bool {
    till.texts().iter().any(|t| t.contains(text))
}

#[test]
fn an_approved_card_completes_the_sale() {
    let mut till = with_terminal();
    till.press("Send to terminal");
    till.see("Sale completed");
}

#[test]
fn a_declined_card_pays_nothing() {
    let mut till = with_terminal();
    send(&mut till, "100.01");
    till.see("text:/^Declined: /");
    assert!(!says(&till, "Sale completed"));
    assert_eq!(till.cart().lines.len(), 1, "the cart is kept");
    till.see("Send to terminal");
}

#[test]
fn an_unknown_answer_is_settled_by_a_person_who_says_why() {
    let mut till = with_terminal();
    send(&mut till, "100.02");
    till.see("text:/^Outcome unknown/");
    assert!(!says(&till, "Declined"), "never taken for a refusal");
    till.press("It was not charged");
    till.settle();
    // Without a reason it is not recorded.
    till.keys(&["enter"]);
    till.settle();
    till.see("Record as not charged");
    till.app
        .type_text("label:Reason (it is kept)", "No slip came out")
        .unwrap();
    till.keys(&["enter"]);
    till.see("Send to terminal");
    let audit = till.run(async {
        let filter = serde_json::from_value(serde_json::json!(
            {"action": null, "userId": null, "from": null, "to": null}
        ))
        .unwrap();
        api::report::audit_list(&till.services, filter, None, Some(50))
            .await
            .unwrap()
    });
    assert!(format!("{audit:?}").contains("No slip came out"));
}

#[test]
fn a_card_number_is_refused_and_the_payment_stays_open() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.press("Card (separate terminal)");
    till.settle();
    till.app
        .type_text(
            "label:Reference (optional: approval code or transfer ID, never a card number)",
            "4242 4242 4242 4242",
        )
        .unwrap();
    till.keys(&["enter"]);
    till.see("text:/card number/");
    assert!(!says(&till, "Sale completed"));
    assert_eq!(till.cart().lines.len(), 1);
}

#[test]
fn a_receipt_is_saved_without_a_printer_and_cancelling_saves_nothing() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.press("Save as PDF");
    till.settle();
    assert!(!says(&till, ".pdf"), "{:?}", till.texts());
    for (button, name) in [("Save as PDF", "receipt.pdf"), ("Save A4 PDF", "a4.pdf")] {
        let path = till.dir.path().join(name);
        till.files.choose(path.clone());
        till.press(button);
        till.see(&format!("Saved {name}."));
        assert!(std::fs::read(path).unwrap().starts_with(b"%PDF"));
    }
}

#[test]
fn five_wrong_pins_lock_the_pad_for_a_while() {
    let mut till = open(At::SignIn);
    till.press("Kamala");
    till.see("role:group[PIN for Kamala]");
    till.settle();
    for _ in 0..5 {
        till.typed("9999");
        till.keys(&["enter"]);
        till.settle();
    }
    till.see("text:/^Too many wrong PINs. Try again in \\d+ s.$/");
    till.typed(CASHIER_PIN);
    till.keys(&["enter"]);
    till.settle();
    assert!(!till.app.shows("Cash drawer"), "the right PIN waits too");
}

#[test]
fn the_owner_goes_live_once_and_only_the_owner() {
    let mut till = open(At::Till);
    till.see("Practice mode");
    till.press("Practice mode");
    till.see("Practice mode: sales here are not counted.");
    till.press("Go live…");
    till.see("Enter your owner PIN to confirm.");
    till.settle();
    till.typed("9999");
    till.keys(&["enter"]);
    till.settle();
    assert!(says(&till, "Practice mode"), "a wrong PIN changes nothing");
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.settle();
    till.see("Drawer closed");
    assert!(!says(&till, "Practice mode"), "{:?}", till.texts());

    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    // For a cashier it only says so.
    till.see("Practice mode");
    assert_eq!(till.app.screen().count("role:button[Practice mode]").unwrap(), 0);
    assert!(!says(&till, "Go live"));
}

#[test]
fn locked_data_opens_with_the_recovery_key_only() {
    let (mut till, recovery) = TestTill::locked();
    till.see("This till's data is locked");
    till.settle();
    let wrong: String = recovery.chars().map(|c| if c == '-' { c } else { '2' }).collect();
    till.fill("label:Recovery key", &wrong);
    till.see("Group 1 is not right. Look at it once more.");
    let refused = till.app.press("Unlock").unwrap_err();
    assert!(refused.to_string().contains("is disabled"));
    let another = pos_local_db::crypto::DbKey::from_bytes([0x2a; 32]).recovery_key();
    till.fill("label:Recovery key", &another);
    till.press("Unlock");
    till.settle();
    assert!(!says(&till, "Unlocked"), "{:?}", till.texts());
    till.fill("label:Recovery key", &recovery);
    till.press("Unlock");
    till.see("text:/^Unlocked/");
}

fn state(indicator: &str) -> SyncStatusDto {
    SyncStatusDto {
        link_state: "linked".into(),
        cloud_configured: true,
        part: api::shop::ShopPart::Alone,
        pending: 3,
        last_push_ok_at: None,
        last_pull_ok_at: None,
        last_error_code: None,
        clock_skew_warning: false,
        register_code: Some("R01".into()),
        indicator: indicator.into(),
        rejected: 2,
        conflicts: 1,
    }
}

/// AT-13: what is only here is never shown as if the cloud had it.
#[component]
fn Marks() -> impl IntoElement {
    let bar = [
        "synced",
        "pending",
        "offline",
        "attention",
        "revoked",
        "update_required",
        "not_linked",
    ]
    .map(|i| text(sync_text::indicator(&state(i))));
    let sales = [
        Some("synced"),
        Some("pending"),
        Some("attention"),
        Some("not_linked"),
        None,
    ]
    .map(|s| text(sync_text::sale(s)));
    view().children(bar).children(sales)
}

#[test]
fn pending_and_synchronized_never_read_the_same() {
    let root = pos_app::dress(nsh_testing::windowed_root::<Marks>());
    let mut config = nsh_engine::EngineConfig::new(root);
    config.environment.locale = nsh_core::platform::Locale::parse("en").unwrap();
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    let texts: Vec<String> = app.screen().texts().into_iter().map(|t| t.to_string()).collect();
    assert_eq!(
        texts,
        [
            "All sent",
            "Waiting to be sent (3)",
            "Offline (3 waiting)",
            "Attention needed (1 changed in two places, 2 not taken)",
            "Taken off the shop's list · saved on this computer",
            "Update required · saved on this computer",
            "Saved on this computer",
            "Saved here and sent",
            "Saved on this device · waiting to be sent",
            "Saved on this device · It was refused: see the settings",
            "Saved on this device",
            "Saved on this device",
        ]
    );
}

#[component]
fn FullDisk() -> impl IntoElement {
    let full = pos_runtime::ApiError::coded(pos_domain::ErrorCode::StoreDiskFull, "disk");
    text(pos_app::till::errors::describe(&full))
}

/// That the cart is kept is the write path's part (`crash-harness disk-full` in the nightly run).
#[test]
fn a_full_disk_says_that_nothing_was_saved() {
    let root = pos_app::dress(nsh_testing::windowed_root::<FullDisk>());
    let mut config = nsh_engine::EngineConfig::new(root);
    config.environment.locale = nsh_core::platform::Locale::parse("en").unwrap();
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    let says = app.screen().texts().first().unwrap().to_string();
    assert!(
        says.contains("disk full") && says.contains("Nothing was saved"),
        "{says}"
    );
}

/// A second product with a barcode, to tell a scan from what is already on the bill.
fn with_soap(till: &TestTill) {
    till.more_goods(1);
}

const SOAP: &str = "ITEM0001";

fn tea(till: &TestTill) -> i64 {
    till.cart().lines[0].quantity.milli()
}

/// A code goes on the bill, not into the quantity that was being typed.
#[test]
fn a_scan_while_a_quantity_is_typed_adds_the_item() {
    let mut till = open(At::Till);
    with_soap(&till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f3"]);
    till.settle();
    till.scan(SOAP);
    till.until("the second item", |t| t.cart().lines.len() == 2);
    assert_eq!(tea(&till), 1000, "the quantity stays as it was");

    // What was typed before the scan is meant for the line.
    till.keys(&["up", "f3"]);
    till.settle();
    till.app.press_key("mod+a").unwrap();
    till.typed("4");
    till.scan(TEA);
    till.until("four and one more", |t| tea(t) == 5000);
}

#[test]
fn a_scan_with_a_dialog_open_closes_it_and_adds_the_item() {
    let mut till = open(At::Till);
    with_soap(&till);
    till.scan(TEA);
    till.see("1 item");
    // One with a field, one with only buttons.
    for (n, open) in ["Change price", "Layout"].iter().enumerate() {
        if *open == "Layout" {
            till.press("Checkout layout");
        } else {
            till.press(open);
        }
        till.see("role:dialog");
        till.settle();
        till.scan(SOAP);
        till.until(&format!("the scan over {open}"), |t| {
            t.cart()
                .lines
                .get(1)
                .is_some_and(|l| l.quantity.milli() == (n as i64 + 1) * 1000)
        });
        till.settle();
        assert_eq!(till.app.screen().count("role:dialog").unwrap(), 0, "{open}");
    }
}

#[test]
fn a_scan_before_any_money_is_taken_goes_on_the_bill() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    till.scan(TEA);
    till.until("one more", |t| tea(t) == 2000);
    till.see("Subtotal");
    assert!(!says(&till, "Sale completed"));
}

#[test]
fn a_scan_never_presses_a_button_that_closes_the_drawer() {
    let mut till = open(At::Till);
    till.keys(&["f10"]);
    till.see("Opening float (LKR)");
    till.settle();
    till.fill("label:Opening float (LKR)", "100");
    till.keys(&["enter"]);
    till.see("Counted cash (LKR)");
    till.settle();
    till.fill("label:Counted cash (LKR)", "100");
    till.press("Close drawer");
    till.see("Close the drawer?");
    till.settle();
    till.scan(TEA);
    till.settle();
    let now = till.run(api::cash::cash_session_current(&till.services)).unwrap();
    assert!(now.session.is_some_and(|s| s.open), "{:?}", till.texts());
    assert!(says(&till, "Close the drawer?"), "{:?}", till.texts());
}

/// A network printer that nobody answers for yet, and its port.
fn with_a_printer_that_is_off(till: &TestTill) -> u16 {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    with_a_printer_at(till, port);
    port
}

fn with_a_printer_at(till: &TestTill, port: u16) {
    till.run(async {
        let printer = DeviceInputDto {
            device_id: None,
            kind: "receipt_printer".into(),
            role: Some("main".into()),
            name: "Counter".into(),
            config: serde_json::json!({
                "connection": {"kind": "network", "host": "127.0.0.1", "port": port},
                "profileId": "generic-escpos-80mm-48",
                "statusQuery": false,
            }),
            enabled: true,
            base_version: None,
        };
        api::device::device_save(&till.services, printer).await.unwrap();
    });
}

/// A printer that takes its time to say no, as Windows does about one that is off: nobody waits for
/// it, and the till still remembers the receipt.
#[test]
fn a_receipt_is_remembered_by_a_till_that_went_on() {
    let mut till = open(At::Till);
    // Nobody takes the connections, and after these there is no room for more: the next one hangs.
    let full = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = full.local_addr().unwrap();
    let held: Vec<_> = (0..5_000)
        .map_while(|_| std::net::TcpStream::connect_timeout(&at, std::time::Duration::from_millis(80)).ok())
        .collect();
    with_a_printer_at(&till, at.port());
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.app.press_key("mod+p").unwrap();
    till.app.wait(std::time::Duration::from_millis(200)).unwrap();
    // The next customer is served before the printer has said anything.
    till.app.press_key("enter").unwrap();
    till.see("Scan the first item");
    assert!(!says(&till, "waiting to print"), "{:?}", till.texts());
    till.app.wait(std::time::Duration::from_secs(6)).unwrap();
    till.see("text:/waiting to print|might not have printed/");
    drop((held, full));
}

#[test]
fn a_receipt_that_did_not_print_is_not_forgotten() {
    use std::io::Read;
    let mut till = open(At::Till);
    let port = with_a_printer_that_is_off(&till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["mod+p"]);
    till.see("text:/not connected/");
    // The next customer comes first.
    till.keys(&["enter"]);
    till.see("1 receipt is waiting to print");
    till.scan(TEA);
    till.see("1 item");
    // Someone turns the printer on.
    let printer = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let paper = std::thread::spawn(move || {
        let mut all = Vec::new();
        for _ in 0..4 {
            let (mut line, _) = printer.accept().unwrap();
            line.read_to_end(&mut all).unwrap();
            if String::from_utf8_lossy(&all).contains("R01-000001") {
                break;
            }
        }
        all
    });
    till.press("1 receipt is waiting to print");
    till.see("Receipts waiting to print");
    till.settle();
    till.press("role:dialog >> Print");
    till.until("nothing waits", |t| {
        t.run(api::sale::receipts_waiting(&t.services))
            .unwrap()
            .is_empty()
    });
    let paper = String::from_utf8_lossy(&paper.join().unwrap()).into_owned();
    assert!(!paper.contains("REPRINT"), "the first copy is the original");
    assert_eq!(till.cart().lines.len(), 1, "the sale goes on");
}
