//! Selling, as the person at the till does it: with a scanner and the keyboard.
mod support;

use pos_domain::{Money, ScanEventId, UuidV7Generator};
use pos_runtime::api;
use pos_runtime::api::device::DeviceInputDto;
use pos_runtime::dto::ScanSourceDto;
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill};

const TEA: &str = "4791234567891";
const FIND: &str = "label:Scan, or type a name, SKU or code";

/// The till with its practice notice read and the scanner heard.
fn open(at: At) -> TestTill {
    let mut till = TestTill::stocked(at);
    if at == At::Till {
        till.see("Scan the first item");
        till.settle();
    }
    till
}

#[test]
fn a_scan_adds_and_the_next_one_counts_up() {
    let mut till = open(At::Till);
    till.scan(TEA);
    // The unit stays on the line of its number.
    till.see("Ceylon tea 100\u{a0}g");
    till.see("1 item");
    till.scan(TEA);
    till.see("2 items");
    let cart = till.cart();
    assert_eq!(cart.lines.len(), 1);
    assert_eq!(cart.total, Money::from_minor(50_000));
    till.see("500.00");
}

#[test]
fn a_scan_is_heard_after_a_press_on_a_button_and_does_not_press_it() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    // The keyboard is on "Remove" now; the scanner's Enter must not press it again.
    till.press("Quantity");
    till.keys(&["escape"]);
    till.settle();
    till.scan(TEA);
    till.see("2 items");
}

#[test]
fn an_unknown_code_says_so_and_offers_a_way_on() {
    let mut till = open(At::Till);
    till.scan("5000000000005");
    till.see("text:/No product with code 5000000000005/");
    till.see("Create product");
    till.see("It's on a product I have");
    till.settle();
    // A name nobody has is no barcode: it is looked for instead.
    till.scan("nosuchthing");
    till.see("text:/No product with code nosuchthing/");
    till.press("Search for it");
    till.see("text:/Nothing matches/");
}

#[test]
fn a_few_letters_and_enter_add_an_item() {
    let mut till = open(At::Till);
    till.keys(&["f2"]);
    till.settle();
    till.app.type_text(FIND, "mu").unwrap();
    till.see("1,200.00");
    till.keys(&["enter"]);
    till.see("1 item");
    assert_eq!(till.cart().lines[0].name, "Mug");
    // A SKU typed in full goes the way of a scan.
    till.keys(&["f2"]);
    till.settle();
    till.app.type_text(FIND, "TEA").unwrap();
    till.keys(&["enter"]);
    till.see("2 items");
}

#[test]
fn the_arrow_keys_choose_among_the_results() {
    let mut till = open(At::Till);
    till.keys(&["f2"]);
    till.settle();
    till.app.type_text(FIND, "ri").unwrap();
    till.see("Loose rice");
    let names: Vec<_> = till
        .run(api::sale::catalog_search(&till.services, "ri".into(), 8))
        .unwrap()
        .into_iter()
        .map(|h| h.name)
        .collect();
    assert!(names.len() > 1, "{names:?}");
    till.keys(&["down", "enter"]);
    till.see("1 item");
    assert_eq!(till.cart().lines[0].name, names[1]);
}

#[test]
fn quantity_and_discount_change_where_they_stand() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f3"]);
    till.settle();
    till.fill("label:Quantity for Ceylon tea 100 g", "4");
    till.keys(&["enter"]);
    till.see("4 items");
    till.settle();
    till.keys(&["f4"]);
    till.settle();
    till.app
        .type_text("label:Discount % for Ceylon tea 100 g", "5")
        .unwrap();
    till.keys(&["enter"]);
    till.see("950.00");
    assert_eq!(till.cart().total, Money::from_minor(95_000));
}

#[test]
fn removing_a_line_can_be_undone() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.scan(TEA);
    till.see("2 items");
    till.keys(&["delete"]);
    till.see("Removed Ceylon tea 100 g.");
    assert!(till.cart().lines.is_empty());
    till.press("Undo");
    till.see("2 items");
}

#[test]
fn exact_cash_takes_two_keys() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.see("Change due");
    till.settle();
    // The next customer's first scan closes the receipt.
    till.scan(TEA);
    till.see("Total due LKR");
    till.see("1 item");
    assert_eq!(till.cart().total, Money::from_minor(25_000));
}

#[test]
fn a_split_payment_and_the_change() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.press("Card (separate terminal)");
    till.settle();
    till.app.type_text("label:/Amount \\(LKR\\)/", "100").unwrap();
    till.keys(&["enter"]);
    till.see("Still due");
    till.see("150.00");
    till.see("Externally confirmed by operator");
    till.settle();
    till.app.type_text("label:Cash received (LKR)", "200").unwrap();
    till.keys(&["enter"]);
    till.see("Change due");
    till.see("50.00");
}

#[test]
fn a_barcode_in_the_cash_field_is_not_money() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.app.type_text("label:Cash received (LKR)", TEA).unwrap();
    till.keys(&["enter"]);
    till.see("That was a barcode, not an amount. Type the amount received.");
    assert_eq!(till.cart().lines.len(), 1);
}

#[test]
fn escape_leaves_payment_and_keeps_the_cart() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    till.keys(&["escape"]);
    till.see("Subtotal");
    till.settle();
    till.scan(TEA);
    till.see("2 items");
}

#[test]
fn a_sale_is_parked_with_one_key_and_comes_back_while_another_is_open() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f5"]);
    till.see("Sale parked.");
    till.see("Parked (1)");
    till.see("Scan the first item");
    // It can be named from the message.
    till.press("Name it");
    till.see("Name the parked sale");
    till.settle();
    till.app
        .type_text("label:Name to find it by", "Blue hat")
        .unwrap();
    till.keys(&["enter"]);
    till.settle();
    // The next customer is being served when the first is back.
    till.press("Rice cake");
    till.until("the rice cake", |t| t.cart().lines.len() == 1);
    till.keys(&["shift+f5"]);
    till.see("Blue hat");
    till.settle();
    till.keys(&["enter"]);
    till.until("the tea", |t| t.cart().total == Money::from_minor(25_000));
    till.see("Parked (1)");
    // The other one has no name: it is told by what is in it.
    till.settle();
    till.keys(&["shift+f5"]);
    till.see("role:dialog >> Rice cake");
}

#[test]
fn parking_is_undone_from_its_message() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f5"]);
    till.see("Sale parked.");
    till.press("Undo");
    till.until("the tea", |t| t.cart().total == Money::from_minor(25_000));
}

#[test]
fn every_way_to_pay_has_a_key() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    // From the field for the cash, which has the keyboard.
    for (key, shows) in [
        ("f3", "Card (separate terminal)"),
        ("f4", "Bank transfer"),
        ("f5", "QR payment"),
        ("shift+f5", "Other"),
        ("f2", "Cash received (LKR)"),
    ] {
        till.keys(&[key]);
        till.settle();
        assert!(
            till.texts().iter().any(|t| t == shows),
            "{key}: {:?}",
            till.texts()
        );
    }
    till.keys(&["enter"]);
    till.see("Sale completed");
    assert_eq!(till.cart().lines.len(), 0);
}

#[test]
fn the_sales_other_keys() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["shift+f4"]);
    till.see("Discount % (0 removes it)");
    till.keys(&["escape"]);
    till.settle();
    till.keys(&["shift+f8"]);
    till.see("New price for Ceylon tea 100 g");
    till.keys(&["escape"]);
    till.settle();
    till.keys(&["f1"]);
    till.see("role:dialog[Keys]");
    till.see("Exact amount in cash");
    till.keys(&["escape"]);
    till.settle();
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["mod+p"]);
    till.see("Printed.");
    till.keys(&["enter"]);
    till.settle();
    // While selling it is the last receipt.
    till.keys(&["mod+p"]);
    till.until("a reprint", |t| {
        t.dir
            .path()
            .join("virtual-printer/R01-000001-reprint.txt")
            .exists()
    });
}

#[test]
fn money_that_was_taken_is_there_after_a_step_back_and_a_restart() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["f3"]);
    till.settle();
    till.app.type_text("label:/Amount \\(LKR\\)/", "100").unwrap();
    till.keys(&["enter"]);
    till.see("Still due");
    // A scan does not get between the payments.
    till.settle();
    till.scan(TEA);
    till.see("text:/^Money is already recorded/");
    assert_eq!(till.cart().lines[0].quantity.milli(), 1000);
    till.keys(&["escape"]);
    till.see("Already paid");
    till.settle();
    // Now one more fits on the bill; the sale itself cannot be thrown away.
    till.scan(TEA);
    till.see("2 items");
    till.keys(&["f5"]);
    till.see("text:/^Money is recorded for this sale/");
    let mut till = till.reopened();
    till.see("Already paid");
    till.keys(&["f9"]);
    till.see("Still due");
    till.see("400.00");
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    let sale = till.run(async {
        let all = api::sale::sales_list(&till.services, Default::default(), None, None)
            .await
            .unwrap();
        api::sale::sales_get(&till.services, all.rows[0].sale_id)
            .await
            .unwrap()
    });
    assert_eq!(sale.tenders.len(), 2);
}

#[test]
fn a_cashier_needs_a_manager_for_a_large_discount() {
    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f4"]);
    till.settle();
    till.app
        .type_text("label:Discount % for Ceylon tea 100 g", "50")
        .unwrap();
    till.keys(&["enter"]);
    till.see("Reason (kept in the audit log)");
    till.settle();
    till.app
        .type_text("label:Reason (kept in the audit log)", "Torn box")
        .unwrap();
    till.keys(&["enter"]);
    till.see("This needs approval: a 50% discount.");
    till.see("Nuwan, enter your PIN to approve.");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("125.00");
    assert_eq!(till.cart().total, Money::from_minor(12_500));
    // Kamala is still the one selling.
    till.see("Kamala");
}

#[test]
fn a_manager_approves_with_a_card() {
    let mut till = open(At::SignIn);
    till.sign_in("Nuwan", OWNER_PIN);
    till.run(async {
        let all = api::app::staff_list(&till.services).await.unwrap();
        for (name, card) in [("Nuwan", "0087654321"), ("Kamala", "0012345678")] {
            let who = all.iter().find(|p| p.display_name == name).unwrap();
            api::app::staff_set_card(&till.services, who.user_id, who.version, Some(card.into()))
                .await
                .unwrap();
        }
    });
    till.keys(&["f12"]);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["shift+f8"]);
    till.settle();
    till.fill("label:Unit price (LKR)", "100");
    till.app
        .type_text("label:Reason (kept in the audit log)", "Torn box")
        .unwrap();
    till.keys(&["enter"]);
    till.see("This needs approval: a price change.");
    till.see("Or a manager holds their card to the reader.");
    // Their own card does not do.
    till.scan("0012345678");
    till.see("text:/cannot approve/");
    till.scan("0087654321");
    till.until("the new price", |t| t.cart().total == Money::from_minor(10_000));
    till.see("Kamala");
}

#[test]
fn an_approval_nobody_gives_changes_nothing() {
    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(TEA);
    till.see("1 item");
    till.press("Change price");
    till.settle();
    till.fill("label:Unit price (LKR)", "1");
    till.app
        .type_text("label:Reason (kept in the audit log)", "Friend")
        .unwrap();
    till.keys(&["enter"]);
    till.see("This needs approval: a price change.");
    till.settle();
    till.keys(&["escape"]);
    till.settle();
    assert_eq!(till.cart().total, Money::from_minor(25_000));
    till.scan(TEA);
    till.see("2 items");
}

#[test]
fn what_is_pressed_beside_the_bill_goes_on_it() {
    let mut till = open(At::Till);
    till.see("role:button[/^Rice cake/]");
    till.press("role:button[/^Rice cake/]");
    till.see("1 item");
    till.press("role:button[/^Rice cake/]");
    till.see("2 items");
    // Everything there is, not only what was marked as quick.
    till.press("All");
    till.press("role:button[/^Mug/]");
    till.see("3 items");
    assert_eq!(till.cart().total, Money::from_minor(123_000));
    // The next customer's first item starts their sale.
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.press("role:button[/^Mug/]");
    till.see("1 item");
    assert_eq!(till.cart().total, Money::from_minor(120_000));
}

/// One presses an item again and again in its middle: nothing there may take one back.
#[test]
fn every_layout_counts_each_press_on_an_item() {
    let mut till = open(At::Till);
    till.press("All");
    for (n, layout) in ["Gallery", "Tiles", "Compact", "List"].into_iter().enumerate() {
        till.press("role:button[Checkout layout]");
        till.press(&format!("role:dialog >> role:radio[/^{layout}/]"));
        till.press("Done");
        till.settle();
        for press in 1..=2 {
            till.press("role:button[/^Mug/]");
            till.until(&format!("{layout}, press {press}"), |till| {
                till.cart().lines[0].quantity.milli() == (n as i64 * 2 + press) * 1000
            });
        }
    }
    till.press("role:button[One fewer: Mug]");
    till.until("one taken back", |till| {
        till.cart().lines[0].quantity.milli() == 7000
    });
}

#[test]
fn a_shop_that_only_scans_hides_the_items_and_the_till_remembers() {
    let mut till = open(At::Till);
    till.see("role:button[/^Rice cake/]");
    till.keys(&["shift+f2"]);
    till.settle();
    assert_eq!(till.app.screen().count("role:button[/^Rice cake/]").unwrap(), 0);
    // The list has room for its headings again.
    till.scan(TEA);
    till.see("Qty");
    till.keys(&["f7"]);
    till.see("role:header[Returns]");
    till.press("role:button[Till]");
    till.see("Qty");
    assert_eq!(till.app.screen().count("role:button[/^Rice cake/]").unwrap(), 0);
    till.keys(&["shift+f2"]);
    till.see("role:button[/^Rice cake/]");
}

#[test]
fn a_phone_picks_items_in_a_dialog_that_stays_open() {
    let mut till = TestTill::on_a_phone();
    till.see("Quick items");
    till.press("Quick items");
    till.press("role:dialog >> role:button[/^Rice cake/]");
    till.see("Added Rice cake.");
    till.press("role:dialog >> role:button[/^Rice cake/]");
    till.settle();
    till.press("Done");
    assert_eq!(till.cart().total, Money::from_minor(3_000));
}

#[test]
fn the_receipt_is_shown_as_it_prints() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.press("Show receipt");
    till.see("text:/Nuwan Stores/");
    till.see("text:/VAT/");
}

#[test]
fn a_sale_left_open_is_offered_again_at_sign_in() {
    let mut till = open(At::SignIn);
    // The till stopped in the middle of a sale: it is in the database and nobody is signed in.
    till.run(async {
        let s = &till.services;
        let staff = api::app::auth_list_users(s).await.unwrap();
        let owner = staff.iter().find(|u| u.display_name == "Nuwan").unwrap();
        api::app::auth_login(s, owner.user_id, OWNER_PIN.into())
            .await
            .unwrap();
        api::sale::scan_submit(
            s,
            ScanEventId::generate(&UuidV7Generator),
            TEA.into(),
            ScanSourceDto::Scanner,
        )
        .await
        .unwrap();
        api::app::auth_logout(s).await.unwrap();
    });
    till.sign_in("Nuwan", OWNER_PIN);
    till.see("Recovered cart");
    till.press("Resume");
    till.settle();
    till.scan(TEA);
    till.see("2 items");
}

#[test]
fn without_a_scale_the_weight_is_a_quantity() {
    let mut till = open(At::Till);
    find_rice(&mut till);
    till.see("1 kg");
    till.keys(&["f3"]);
    till.settle();
    till.typed("1.25");
    till.keys(&["enter"]);
    till.see("1.25 kg");
    assert_eq!(till.cart().total, Money::from_minor(40_000));
}

#[test]
fn a_scale_that_cannot_be_read_leaves_typing_the_weight() {
    let mut till = open(At::Till);
    // A scale is set up, but nothing answers on its port.
    till.run(async {
        let scale = DeviceInputDto {
            device_id: None,
            kind: "scale".into(),
            role: None,
            name: "Counter scale".into(),
            config: serde_json::json!({"serial": {"port": "/dev/ttyNONE", "baud": 9600}}),
            enabled: true,
            base_version: None,
        };
        api::device::device_save(&till.services, scale).await.unwrap();
    });
    till.press("Products");
    till.press("Till");
    till.see("Scan the first item");
    till.settle();
    find_rice(&mut till);
    till.see("Weigh Loose rice");
    till.see("text:/The scale could not be read/");
    assert!(till.cart().lines.is_empty(), "nothing is sold unweighed");
    till.press("Type the weight");
    till.settle();
    till.typed("0.4");
    till.keys(&["enter"]);
    till.see("0.4 kg");
    assert_eq!(till.cart().total, Money::from_minor(12_800));
}

fn find_rice(till: &mut TestTill) {
    till.keys(&["f2"]);
    till.app.type_text(FIND, "loose").unwrap();
    till.see("Loose rice");
    till.keys(&["enter"]);
}

#[test]
fn a_phone_sells_with_the_same_steps() {
    let mut till = TestTill::on_a_phone();
    till.see("Scan the first item");
    let screen = till.app.screen();
    let scans = screen.count("role:button[Scan with the camera]");
    assert_eq!(scans.unwrap(), 0, "there is no camera to scan with");
    till.press("Quick items");
    till.see("role:dialog >> Rice cake");
    till.press("role:dialog >> Rice cake");
    till.see("Added Rice cake.");
    till.press("Done");
    till.settle();
    till.press("Pay");
    till.see("Cash received (LKR)");
    // The cart makes way: there is one thing to do.
    assert!(
        !till.texts().iter().any(|t| t == "Rice cake"),
        "{:?}",
        till.texts()
    );
    till.press("text:/^Exact/");
    till.see("Sale completed");
    till.press("New sale");
    till.see("Scan the first item");
}

#[test]
fn a_scan_is_heard_after_any_press() {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    // Each is a press that puts nothing on the bill and opens nothing that stays.
    let presses = ["All", "Quick items", "Commands"];
    for (n, what) in presses.iter().enumerate() {
        till.press(what);
        if *what == "Commands" {
            till.keys(&["escape"]);
        }
        till.scan("4791234567891");
        till.see(if n == 0 { "1 item" } else { "Ceylon tea 100\u{a0}g" });
        till.until(&format!("the scan after {what}"), |till| {
            till.cart().lines[0].quantity.milli() == (n as i64 + 1) * 1000
        });
    }
    // Typing goes on in the field that has the keyboard.
    till.keys(&["f2"]);
    till.scan("rice");
    assert_eq!(till.cart().lines[0].quantity.milli(), presses.len() as i64 * 1000);
}
