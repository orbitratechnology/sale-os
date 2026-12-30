//! Slips at the counter: what the till notices, asks about, and lets people put right.
mod support;

use pos_domain::Money;
use pos_domain::catalog::BarcodeQualifier;
use pos_domain::settlement::TenderKind;
use pos_runtime::api;
use pos_runtime::dto::{BarcodeInputDto, ProductFilterDto, ProductStatusDto, SaleDetailDto};
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill, edited};

const TEA: &str = "4791234567891";
const TEA_NAME: &str = "Ceylon tea 100 g";

fn open(at: At) -> TestTill {
    let mut till = TestTill::stocked(at);
    if at == At::Till {
        till.see("Scan the first item");
        till.settle();
    }
    till
}

fn m(minor: i64) -> Money {
    Money::from_minor(minor)
}

/// A tea on the bill, and the payment open.
fn paying(till: &mut TestTill) {
    till.scan(TEA);
    till.see("1 item");
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
}

fn sales(till: &TestTill) -> Vec<SaleDetailDto> {
    till.run(async {
        let all = api::sale::sales_list(&till.services, Default::default(), None, None)
            .await
            .unwrap();
        let mut found = Vec::new();
        for s in all.rows {
            found.push(api::sale::sales_get(&till.services, s.sale_id).await.unwrap());
        }
        found
    })
}

fn drawer_with(till: &TestTill, float: i64) {
    till.run(api::cash::cash_session_open(&till.services, m(float)))
        .unwrap();
}

#[test]
fn a_zero_too_many_in_the_cash_is_asked_about() {
    let mut till = open(At::Till);
    paying(&mut till);
    till.typed("20000");
    till.keys(&["enter"]);
    till.see("Is that right?");
    till.see("20,000.00 was typed for 250.00. That gives 19,750.00 change.");
    // Enter out of habit goes back to the number.
    till.settle();
    till.keys(&["enter"]);
    till.settle();
    assert!(!till.app.shows("Is that right?"));
    assert!(sales(&till).is_empty());
    till.fill("label:Cash received (LKR)", "2000");
    till.keys(&["enter"]);
    till.see("1,750.00");
    till.see("Sale completed");
    assert_eq!(sales(&till)[0].change, m(175_000));
}

#[test]
fn the_change_shows_while_the_cash_is_typed() {
    let mut till = open(At::Till);
    paying(&mut till);
    till.typed("1000");
    till.see("750.00 back");
    till.typed("0");
    till.see("9,750.00 back");
}

#[test]
fn a_price_under_the_cost_is_said_beside_it() {
    let mut till = open(At::Till);
    till.keys(&["f6"]);
    till.see(TEA_NAME);
    till.settle();
    till.press(TEA_NAME);
    till.see("Cost (LKR)");
    till.settle();
    assert!(!till.app.shows("Below cost"));
    till.fill(&format!("label:Cost for {TEA_NAME}"), "260");
    till.see("Below cost");
    till.fill(&format!("label:Cost for {TEA_NAME}"), "200");
    till.settle();
    assert!(!till.app.shows("Below cost"));
}

#[test]
fn whoever_really_has_that_much_cash_says_so() {
    let mut till = open(At::Till);
    paying(&mut till);
    till.typed("20000");
    till.keys(&["enter"]);
    till.see("Is that right?");
    till.settle();
    till.press("Yes, 20,000.00");
    till.see("Sale completed");
    assert_eq!(sales(&till)[0].change, m(1_975_000));
}

#[test]
fn a_great_many_of_one_thing_are_asked_about() {
    let mut till = open(At::Till);
    till.scan(TEA);
    till.see("1 item");
    let quantity = &format!("label:Quantity for {TEA_NAME}");
    till.keys(&["f3"]);
    till.settle();
    till.fill(quantity, "1000");
    till.keys(&["enter"]);
    till.see(&format!("1,000 of {TEA_NAME} was typed."));
    till.settle();
    // Typed again, and this time a hundred: that is not many yet.
    till.keys(&["enter"]);
    till.settle();
    till.fill(quantity, "100");
    till.keys(&["enter"]);
    till.until("a hundred", |t| t.cart().total == m(2_500_000));
    till.keys(&["f3"]);
    till.settle();
    till.fill(quantity, "1000");
    till.keys(&["enter"]);
    till.see("Is that right?");
    till.settle();
    till.press("Yes, 1,000");
    till.until("a thousand", |t| t.cart().total == m(25_000_000));
}

#[test]
fn a_held_enter_finishes_one_sale_and_starts_no_other() {
    let mut till = open(At::Till);
    paying(&mut till);
    till.app.hold_key("enter", 40).unwrap();
    till.see("Sale completed");
    till.settle();
    till.see("Sale completed");
    assert_eq!(sales(&till).len(), 1);
}

#[test]
fn cash_pressed_for_a_card_is_put_right_from_the_sale() {
    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    paying(&mut till);
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["escape"]);
    till.see("Scan the first item");
    let number = sales(&till)[0].receipt_number.clone();
    till.keys(&["f8"]);
    till.see(&format!("{number} · sandbox"));
    till.settle();
    till.press(&format!("{number} · sandbox"));
    till.see("Change how it was paid");
    till.settle();
    till.press("Change how it was paid");
    till.see("It was paid by");
    till.settle();
    // Cash it was already: only the others are offered.
    assert!(!till.texts().iter().any(|t| t == "Which payment?"));
    till.press("role:button[Card]");
    till.see("Reference (optional)");
    till.app.type_text("label:Reference (optional)", "0042").unwrap();
    till.press("Save");
    till.see("This needs approval: changing how a sale was paid.");
    till.see("Nuwan, enter your PIN to approve.");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("text:/Recorded as Cash, corrected by Kamala/");
    let sale = &sales(&till)[0];
    assert_eq!(sale.tenders[0].kind, TenderKind::CardExternal);
    assert_eq!(sale.tenders[0].reference.as_deref(), Some("0042"));
}

#[test]
fn closing_shows_what_the_card_machine_has_more() {
    let mut till = open(At::Till);
    drawer_with(&till, 100_000);
    till.keys(&["f8", "escape"]);
    till.see("Scan the first item");
    till.settle();
    paying(&mut till);
    till.keys(&["f3"]);
    till.see("label:Amount (LKR) · empty = the rest, 250.00");
    till.settle();
    till.press("Complete sale");
    till.see("Sale completed");
    till.settle();
    till.keys(&["escape", "f10"]);
    till.see("Total of the card machine");
    // Nobody is told what to find there.
    assert!(!till.app.shows("250.00"));
    till.settle();
    till.typed("1000");
    till.app
        .type_text("label:Total of the card machine", "500")
        .unwrap();
    till.keys(&["enter"]);
    till.see("Close the drawer?");
    till.settle();
    till.keys(&["enter"]);
    till.see("250.00 more than the till");
}

#[test]
fn what_was_not_checked_is_said_before_the_drawer_closes() {
    let mut till = open(At::Till);
    drawer_with(&till, 100_000);
    till.keys(&["f8", "escape"]);
    till.see("Scan the first item");
    till.settle();
    paying(&mut till);
    till.keys(&["f5"]);
    till.settle();
    till.press("Complete sale");
    till.see("Sale completed");
    till.settle();
    till.keys(&["escape", "f10"]);
    till.see("QR total in the bank's app");
    till.settle();
    till.typed("1000");
    till.keys(&["enter"]);
    till.see("text:/^Not checked: QR/");
}

#[test]
fn cash_the_drawer_should_not_hold_goes_back_with_a_managers_word() {
    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    drawer_with(&till, 10_000);
    till.keys(&["f8", "escape"]);
    till.see("Scan the first item");
    till.settle();
    paying(&mut till);
    till.keys(&["f3"]);
    till.settle();
    till.press("Complete sale");
    till.see("Sale completed");
    till.settle();
    let number = sales(&till)[0].receipt_number.clone();
    till.keys(&["escape", "f7"]);
    till.see(&number);
    till.settle();
    till.app.type_text("label:Receipt number", &number).unwrap();
    till.keys(&["enter"]);
    till.see("Return everything");
    till.press("Return everything");
    till.see("Refund 250.00");
    till.press("Refund 250.00");
    till.see("text:/There should not be this much cash in the drawer/");
    till.settle();
    till.press("The cash is there: go on");
    // One PIN, for the return and for this.
    till.see("Nuwan, enter your PIN to approve.");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("Return completed");
}

#[test]
fn a_discount_below_cost_needs_a_manager_who_sees_it() {
    let mut till = open(At::SignIn);
    till.sign_in("Nuwan", OWNER_PIN);
    // Tea sells for 250.00 and cost 240.00.
    till.run(async {
        let filter = ProductFilterDto {
            query: "tea".into(),
            status: ProductStatusDto::Active,
            track_stock: None,
            category_id: None,
            low_stock: false,
        };
        let found = api::sale::product_list(&till.services, filter, 0, 5)
            .await
            .unwrap();
        let tea = api::sale::product_get(&till.services, found.rows[0].product_id)
            .await
            .unwrap();
        let mut input = edited(&tea);
        input.variants[0].cost = Some(m(24_000));
        input.variants[0].barcodes = vec![BarcodeInputDto {
            raw: TEA.into(),
            symbology: None,
            qualifier: BarcodeQualifier::Primary,
            pack_qty: None,
        }];
        api::sale::product_update(&till.services, tea.product_id, tea.version, input)
            .await
            .unwrap();
    });
    till.keys(&["f12"]);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(TEA);
    till.see("1 item");
    // 4% off is still above; 5% is not, although a cashier may give 10%.
    let off = |till: &mut TestTill, percent: &str| {
        till.keys(&["f4"]);
        till.settle();
        till.fill(&format!("label:Discount % for {TEA_NAME}"), percent);
        till.keys(&["enter"]);
    };
    off(&mut till, "4");
    till.until("4% off", |t| t.cart().total == m(24_000));
    off(&mut till, "5");
    till.see("text:/^This needs approval/");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.until("5% off", |t| t.cart().total == m(23_750));
    // Kamala is not told what it cost.
    assert!(!till.app.shows("Below cost"));
    till.keys(&["f12"]);
    till.sign_in("Nuwan", OWNER_PIN);
    till.see("Below cost");
}

#[test]
fn something_that_does_not_work_has_steps_and_a_way_on() {
    let mut till = open(At::Till);
    till.press("Scanner ready");
    till.see("Something doesn't work");
    till.settle();
    till.press("Something doesn't work");
    till.see("The drawer doesn't open");
    till.settle();
    till.press("The drawer doesn't open");
    till.see("text:/The printer has to be on, with paper in it/");
    till.see("text:/Meanwhile open it with the key/");
    till.press("Something else");
    till.see("The receipt doesn't print");
    till.settle();
    till.press("The receipt doesn't print");
    till.see("text:/Receipts wait, and print when the printer is back/");
    // This till has no printer on the network to look for.
    assert!(!till.app.shows("Look for it on the network"));
}
