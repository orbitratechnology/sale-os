//! What was sold and what came of it: sales, returns, the drawer, stock, reports and the audit
//! log.
mod support;

use pos_domain::Quantity;
use pos_runtime::api;
use pos_runtime::dto::{SalesFilterDto, StockRowDto};
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill};

const TEA: &str = "4791234567891";
const TEA_NAME: &str = "Ceylon tea 100 g";

/// Sells tea for cash, `n` of it, and stays at the till.
fn sell(till: &mut TestTill, n: usize) {
    for _ in 0..n {
        till.scan(TEA);
        till.settle();
    }
    till.keys(&["f9"]);
    till.see("Cash received (LKR)");
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["escape"]);
    till.see("Scan the first item");
}

fn sold(n: usize) -> TestTill {
    let mut till = TestTill::stocked(At::Till);
    sell(&mut till, n);
    till
}

/// How the list names a practice sale.
fn row(number: &str) -> String {
    format!("{number} · practice")
}

/// The number of the newest sale.
fn receipt(till: &TestTill) -> String {
    let any = SalesFilterDto {
        from: None,
        to: None,
        receipt: None,
        cashier_user_id: None,
        tender: None,
    };
    let page = till
        .run(api::sale::sales_list(&till.services, any, None, None))
        .unwrap();
    page.rows[0].receipt_number.clone()
}

fn tea(till: &TestTill) -> StockRowDto {
    let report = till
        .run(api::sale::stock_overview(&till.services, false))
        .unwrap();
    report.rows.into_iter().find(|r| r.name == TEA_NAME).unwrap()
}

#[test]
fn a_sale_opens_beside_the_list_and_escape_closes_it() {
    let mut till = sold(2);
    let number = receipt(&till);
    till.keys(&["f8"]);
    till.see(&row(&number));
    till.settle();
    till.press(&row(&number));
    till.see(&format!("Sale {number}"));
    till.see("2 × 250.00 · TEA");
    till.see("received 500.00");
    till.press("role:tab[Receipt]");
    till.see("Nuwan Stores");
    till.settle();
    till.keys(&["escape"]);
    till.settle();
    assert!(!till.app.shows(&format!("Sale {number}")));
    till.see("role:search[Filter sales]");
    till.keys(&["escape"]);
    till.see("Scan the first item");
}

#[test]
fn a_scanned_receipt_opens_its_sale() {
    let mut till = sold(1);
    let first = receipt(&till);
    sell(&mut till, 2);
    till.keys(&["f8"]);
    till.see(&row(&first));
    till.calm();
    till.scan(&first);
    till.see(&format!("Sale {first}"));
    till.see("1 × 250.00 · TEA");
}

#[test]
fn filters_narrow_the_sales_and_say_when_none_match() {
    let mut till = sold(1);
    let number = receipt(&till);
    till.keys(&["f8"]);
    till.see(&row(&number));
    till.app.type_text("label:Receipt number", "nothing").unwrap();
    till.see("No sales match.");
    till.see("Try other words, or change the filters.");
}

#[test]
fn a_tax_invoice_states_the_buyer() {
    let mut till = sold(1);
    let number = receipt(&till);
    till.keys(&["f8"]);
    till.see(&row(&number));
    till.settle();
    till.press(&row(&number));
    till.see(&format!("Sale {number}"));
    till.press("Tax invoice");
    till.see("Issue tax invoice");
    till.press("Issue tax invoice");
    till.see("Issue a tax invoice");
    till.settle();
    till.app
        .type_text("label:Buyer's TIN (9 digits)", "123456789")
        .unwrap();
    till.app.type_text("label:Buyer's name", "Lanka Hotels").unwrap();
    till.app
        .type_text("label:Buyer's address (up to 4 lines)", "1 Fort")
        .unwrap();
    till.keys(&["shift+tab"]);
    till.settle();
    let sale = till
        .run(api::sale::sales_list(
            &till.services,
            SalesFilterDto {
                from: None,
                to: None,
                receipt: Some(number),
                cashier_user_id: None,
                tender: None,
            },
            None,
            None,
        ))
        .unwrap()
        .rows[0]
        .sale_id;
    till.keys(&["enter"]);
    // The shop has no TIN of its own yet: the runtime refuses, and the dialog says why.
    till.settle();
    assert!(
        till.run(api::sale::tax_invoice_get(&till.services, sale, None))
            .unwrap()
            .is_none()
    );
    till.see("Issue a tax invoice");
}

#[test]
fn a_return_goes_back_to_stock_and_refunds_what_was_paid() {
    let mut till = sold(2);
    let before = tea(&till).sellable;
    let number = receipt(&till);
    till.keys(&["f7"]);
    till.see(&number);
    till.calm();
    till.scan(&number);
    till.see(&format!("Sale {number} · PRACTICE"));
    till.settle();
    till.typed("1");
    till.see("Refund 250.00");
    till.press("Refund 250.00");
    till.see("Return completed");
    let after = tea(&till).sellable;
    assert_eq!(after.checked_sub(before).unwrap(), Quantity::ONE);
    // The rest can still come back, and no more than that.
    till.press("Another return");
    till.settle();
    till.app.type_text("label:Receipt number", &number).unwrap();
    till.keys(&["enter"]);
    till.see("up to 1");
}

#[test]
fn everything_comes_back_damaged() {
    let mut till = sold(2);
    let number = receipt(&till);
    till.keys(&["f7"]);
    till.see(&number);
    till.settle();
    till.app.type_text("label:Receipt number", &number).unwrap();
    till.keys(&["enter"]);
    till.see("Return everything");
    till.press("Return everything");
    till.see("Refund 500.00");
    till.press(&format!("label:Where it goes: {TEA_NAME}"));
    till.see("Not kept");
    till.press("Damaged");
    till.settle();
    till.see("Refund 500.00");
    till.press("Refund 500.00");
    till.see("Return completed");
    assert_eq!(tea(&till).damaged, Quantity::from_milli(2_000));
}

#[test]
fn an_unknown_receipt_says_so() {
    let mut till = sold(1);
    till.keys(&["f7"]);
    till.see("Find sale");
    till.settle();
    till.app.type_text("label:Receipt number", "R99-1").unwrap();
    till.keys(&["enter"]);
    till.see("No sale with that receipt number on this till.");
}

#[test]
fn a_cashiers_return_asks_a_manager() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    sell(&mut till, 1);
    let number = receipt(&till);
    till.keys(&["f7"]);
    till.see(&number);
    till.settle();
    till.app.type_text("label:Receipt number", &number).unwrap();
    till.keys(&["enter"]);
    till.see("Return everything");
    till.press("Return everything");
    till.see("Refund 250.00");
    till.press("Refund 250.00");
    till.see("Nuwan, enter your PIN to approve.");
    till.pin(OWNER_PIN);
    till.see("Return completed");
    till.see(&format!(
        "Return R01-R-000001 for receipt {number} · approved by a manager"
    ));
}

#[test]
fn an_exchange_takes_the_value_to_the_till() {
    let mut till = sold(1);
    let number = receipt(&till);
    till.keys(&["f7"]);
    till.see(&number);
    till.settle();
    till.app.type_text("label:Receipt number", &number).unwrap();
    till.keys(&["enter"]);
    till.see("Return everything");
    till.press("Return everything");
    till.see("Refund 250.00");
    till.press("Exchange for other items");
    till.see(&format!(
        "{TEA_NAME} ×1 from {number} · Credit 250.00 towards the new items"
    ));
    till.see("Settle exchange");
}

#[test]
fn the_drawer_opens_with_a_float_and_closes_with_a_count() {
    let mut till = TestTill::stocked(At::Till);
    till.keys(&["f10"]);
    till.see("Opening float (LKR)");
    till.settle();
    till.typed("1000");
    till.keys(&["enter"]);
    // Nobody is told what to count to, the owner neither.
    till.see("Cash without a sale");
    assert!(!till.app.shows("Expected in the drawer"));
    till.settle();
    till.typed("990");
    till.keys(&["enter"]);
    till.see("Close the drawer?");
    till.settle();
    till.keys(&["enter"]);
    till.see("10.00 short");
    till.see("Print receipt");
}

#[test]
fn a_cashier_counts_blind() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.keys(&["f10"]);
    till.see("Opening float (LKR)");
    assert!(!till.app.shows("Last Z summary"));
    till.settle();
    till.typed("1000");
    till.keys(&["enter"]);
    till.see("Counted cash (LKR)");
    assert!(!till.app.shows("Expected in the drawer"));
    till.settle();
    till.typed("990");
    till.keys(&["enter"]);
    till.see("Close the drawer?");
    till.settle();
    till.keys(&["enter"]);
    till.see("A manager will check the count against the expected amount.");
    assert!(!till.app.shows("10.00 short"));
}

#[test]
fn goods_are_received_by_scanning_them() {
    let mut till = TestTill::stocked(At::Till);
    till.keys(&["shift+f6"]);
    till.see(TEA_NAME);
    till.press("Receive and adjust");
    till.see("Scan an item to add it.");
    till.scan(TEA);
    till.see(&format!("label:Quantity: {TEA_NAME}"));
    till.scan(TEA);
    till.settle();
    till.app
        .type_text(&format!("label:Unit cost: {TEA_NAME}"), "180.00")
        .unwrap();
    till.press("Post goods received");
    till.see("Posted R01-IN-000001. Stock is updated.");
    assert_eq!(tea(&till).sellable, Quantity::from_milli(2_000));

    // Its history leads to the document.
    till.press("On hand");
    till.see(TEA_NAME);
    till.settle();
    till.press(TEA_NAME);
    till.see("+2");
    till.settle();
    till.press("+2");
    till.see("TEA · Sellable · Unit cost 180.00");
    till.see("A posted document cannot be changed. To correct it, post an adjustment.");
    till.keys(&["escape"]);
    till.see("label:History: Ceylon tea 100 g");
}

#[test]
fn an_item_is_found_by_name_and_a_correction_may_remove_it() {
    let mut till = TestTill::stocked(At::Till);
    till.keys(&["shift+f6"]);
    till.see(TEA_NAME);
    till.press("Receive and adjust");
    till.see("Scan an item to add it.");
    till.press("Adjust stock");
    till.settle();
    till.app.type_text("label:Scan or type a code", "ceylon").unwrap();
    till.keys(&["enter"]);
    till.see("Ceylon tea 100 g · TEA");
    till.press("Ceylon tea 100 g · TEA");
    till.see(&format!("label:Quantity: {TEA_NAME}"));
    // A sign does not get into damage, and nothing of it cannot be posted.
    till.fill(&format!("label:Quantity: {TEA_NAME}"), "-0");
    till.press("Post adjustment");
    till.see(&format!("Check the quantity for {TEA_NAME}."));
    till.press("label:Reason");
    till.see("Count correction");
    till.press("Count correction");
    till.settle();
    till.fill(&format!("label:Quantity: {TEA_NAME}"), "-3");
    till.press("Post adjustment");
    till.see("Posted R01-IN-000001. Stock is updated.");
    assert_eq!(tea(&till).sellable, Quantity::from_milli(-3_000));
}

#[test]
fn a_wrong_count_is_corrected_from_the_items_history() {
    let mut till = TestTill::stocked(At::Till);
    let before = tea(&till).sellable;
    sell(&mut till, 2);
    let after = tea(&till).sellable;
    assert!(after.is_negative() || after < before);
    till.keys(&["shift+f6"]);
    till.see("On hand");
    till.press("label:Status");
    till.press("Below zero only");
    till.settle();
    till.see(TEA_NAME);
    assert!(!till.app.shows("Mug"));
    till.press(TEA_NAME);
    till.press("Correct the count");
    till.see("How many are there now?");
    till.settle();
    till.typed("x");
    till.keys(&["enter"]);
    till.see("Enter a number, e.g. 5.");
    till.fill("label:How many are there now?", "12");
    till.keys(&["enter"]);
    till.see("Corrected by +14.");
    assert_eq!(tea(&till).sellable, Quantity::from_milli(12_000));
    // It is no longer below zero, and what was done is in its history.
    till.see("Count correction");
    till.see("Nothing to show.");
}

#[test]
fn stock_figures_are_checked_against_their_history() {
    let mut till = sold(1);
    till.keys(&["shift+f6"]);
    till.see(TEA_NAME);
    till.press("Check figures");
    till.see("All stock figures match their history.");
    assert!(!till.app.shows("Rebuild stock figures"));
}

#[test]
fn a_cashier_only_sees_what_is_on_hand() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.keys(&["shift+f6"]);
    till.see(TEA_NAME);
    assert!(!till.app.shows("Receive and adjust"));
    assert!(!till.app.shows("Check figures"));
}

#[test]
fn reports_show_the_day_and_export_it() {
    let mut till = TestTill::stocked(At::Till);
    till.press("Reports");
    till.see("Practice sales are not counted in reports.");
    till.run(api::app::register_go_live(&till.services, OWNER_PIN.into()))
        .unwrap();
    till.keys(&["f10"]);
    till.see("Opening float (LKR)");
    till.settle();
    till.keys(&["enter"]);
    till.see("Cash without a sale");
    till.keys(&["escape"]);
    till.see("Scan the first item");
    till.calm();
    sell(&mut till, 2);
    till.press("Reports");
    // How the day goes, at a glance: two sold for cash, and the tea runs out.
    till.see("Net sales by day");
    till.see("Payment mix");
    till.see("2 sold");
    till.see("None in stock");
    till.press("Daily sales");
    till.see("Totals for the period");
    till.see("500.00 (1)");
    till.press("Payments");
    till.see("Recorded by staff");
    till.press("Top products");
    till.see(TEA_NAME);

    let file = till.dir.path().join("top.csv");
    till.files.choose(file.clone());
    till.press("role:button[Save as a spreadsheet]");
    till.see("This report");
    till.settle();
    till.press("This report");
    till.see(&format!("Saved 1 row to {}", file.display()));
    let csv = std::fs::read_to_string(file).unwrap();
    assert!(csv.contains(TEA_NAME), "{csv}");
}

#[test]
fn the_audit_log_leads_to_what_happened() {
    let mut till = sold(1);
    let number = receipt(&till);
    till.press("Activity log");
    till.see("Signed in");
    till.see(&number);
    till.see("Lines 1 · Payment Cash · Total 250.00");
    till.see("Stock after -1");
    till.press("label:What");
    till.see("Exports");
    till.press("role:option[Sales]");
    till.settle();
    till.see(&number);
    assert!(!till.app.shows("Signed in"));
    till.press(&number);
    till.see("received 250.00");
}

#[test]
fn a_phone_shows_the_sale_in_place_of_the_list() {
    let mut till = TestTill::on_a_phone();
    till.scan(TEA);
    till.see("250.00");
    till.settle();
    till.press("Pay");
    till.see("Cash received (LKR)");
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["escape"]);
    let number = receipt(&till);
    till.settle();
    till.keys(&["f8"]);
    till.see(&row(&number));
    till.settle();
    till.press(&row(&number));
    till.see(&format!("Sale {number}"));
    assert!(!till.app.shows("role:search[Filter sales]"));
    till.press("label:Close");
    till.see("role:search[Filter sales]");
}

#[test]
fn cash_goes_to_the_safe_and_a_manager_allows_the_rest() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.keys(&["f10"]);
    till.see("Opening float (LKR)");
    till.settle();
    till.typed("1000");
    till.keys(&["enter"]);
    till.see("Cash without a sale");
    till.settle();
    till.press("Cash to the safe");
    till.see("So that the drawer never holds much.");
    till.settle();
    till.typed("600");
    till.keys(&["enter"]);
    till.see("Cash to the safe: 600.00 recorded.");
    till.see("−600.00");
    // Paying someone needs a reason, and then a manager.
    till.settle();
    till.press("Paid out");
    till.settle();
    till.typed("150");
    till.keys(&["enter"]);
    till.see("Say what the money is for.");
    till.app
        .type_text("label:What the money is for", "Window cleaner")
        .unwrap();
    till.keys(&["enter"]);
    till.see("This needs approval: cash in or out without a sale.");
    till.pin(OWNER_PIN);
    till.see("−150.00");
    till.see("text:/Window cleaner/");
    let now = till.run(api::cash::cash_session_current(&till.services)).unwrap();
    assert_eq!(now.movements.len(), 2);
    // 1,000 − 600 − 150 is what there should be.
    till.settle();
    till.fill("label:Counted cash (LKR)", "250");
    till.keys(&["enter"]);
    till.see("Close the drawer?");
    till.settle();
    till.keys(&["enter"]);
    till.see("A manager will check the count against the expected amount.");
}
