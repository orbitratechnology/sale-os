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
        .type_text("label:Reason (kept in the audit log)", "No slip came out")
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
            "Synced",
            "Sync pending (3)",
            "Offline (3 pending)",
            "Attention needed (1 conflict, 2 refused)",
            "Device revoked · saved on this computer",
            "Update required · saved on this computer",
            "Not linked · saved on this computer",
            "Synced",
            "Saved on this device · Sync pending",
            "Saved on this device · The cloud refused it: see Settings → Cloud",
            "Saved on this device · Not linked to the cloud",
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
