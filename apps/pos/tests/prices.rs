//! What a sale costs, as the people at the counter see it: wholesale prices, deals, the service
//! charge and SSCL, and whole rupees in cash.
mod support;

use pos_domain::Money;
use pos_domain::catalog::BarcodeQualifier;
use pos_domain::settlement::TenderKind;
use pos_runtime::api;
use pos_runtime::dto::{BarcodeInputDto, ProductFilterDto, ProductStatusDto, SaleDetailDto};
use serde_json::{Value, json};
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill, edited};

const TEA: &str = "4791234567891";
const TEA_NAME: &str = "Ceylon tea 100 g";
const MORE: &str = "More for this sale";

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

fn set(till: &TestTill, key: &str, value: Value) {
    till.run(async {
        let all = api::app::settings_get(&till.services).await.unwrap();
        let now = all.iter().find(|s| s.key == key).unwrap().version;
        api::app::settings_update(&till.services, key.into(), value, now)
            .await
            .unwrap();
    });
}

/// Tea is 250.00, and 200.00 in a wholesale sale.
fn tea_has_two_prices(till: &TestTill) {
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
        input.variants[0].wholesale_price = Some(m(20_000));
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
}

fn last_sale(till: &TestTill) -> SaleDetailDto {
    till.run(async {
        let all = api::sale::sales_list(&till.services, Default::default(), None, None)
            .await
            .unwrap();
        api::sale::sales_get(&till.services, all.rows[0].sale_id)
            .await
            .unwrap()
    })
}

#[test]
fn one_key_sells_at_wholesale_prices_once_a_manager_allows_it() {
    let mut till = open(At::SignIn);
    till.sign_in("Nuwan", OWNER_PIN);
    tea_has_two_prices(&till);
    till.keys(&["f12"]);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(TEA);
    till.see("1 item");
    assert!(!till.app.shows("Wholesale"));
    till.keys(&["shift+f7"]);
    till.see("This needs approval: wholesale prices for this sale.");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("Wholesale");
    till.until("the wholesale price", |t| t.cart().total == m(20_000));
    // Back to retail is nobody's permission to give.
    till.keys(&["shift+f7"]);
    till.until("the retail price", |t| t.cart().total == m(25_000));
    till.press(MORE);
    till.see("Wholesale prices");
}

#[test]
fn a_deal_made_on_its_page_is_applied_at_the_till() {
    let mut till = open(At::Till);
    till.keys(&["f6"]);
    till.see("Loose rice");
    till.press("Deals");
    till.see("No deals yet");
    till.press("New deal");
    till.see("Several for one price");
    till.settle();
    till.fill("label:For (LKR)", "600");
    till.app
        .type_text("label:Any of these products", "ceylon")
        .unwrap();
    till.see("label:Products found");
    till.settle();
    till.press(TEA_NAME);
    till.see(&format!("label:Take {TEA_NAME} out"));
    till.settle();
    till.press("Save");
    // It is called what it is, for want of another name.
    till.see("3 for 600.00");
    till.see(&format!("Any 3 for 600.00 · {TEA_NAME}"));
    till.see("On");
    till.settle();

    till.keys(&["f5"]);
    till.press("label:Till");
    till.see("Scan the first item");
    till.settle();
    till.scan(TEA);
    till.scan(TEA);
    till.see("2 items");
    till.see("500.00");
    till.scan(TEA);
    till.see("3 for 600.00 · −150.00");
    till.see("600.00");
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    let sale = last_sale(&till);
    assert_eq!(sale.total, m(60_000));
    assert_eq!(sale.lines[0].deal.as_deref(), Some("3 for 600.00"));
}

#[test]
fn a_deal_that_makes_no_sense_says_why() {
    let mut till = open(At::Till);
    till.keys(&["f6"]);
    till.press("Deals");
    till.press("New deal");
    till.see("Several for one price");
    till.settle();
    till.press("Save");
    till.see("text:/^Enter a price/");
    till.press("Some free");
    till.see("Get free");
    till.settle();
    till.press("Save");
    till.see("Choose the products of the deal");
    till.fill("label:Buy", "0");
    till.press("Save");
    till.see("Enter how many, from 1 to 99");
}

#[test]
fn the_service_charge_is_a_line_that_takeaway_goes_without() {
    let mut till = open(At::Till);
    set(&till, "charges.service_ppm", json!(100_000));
    set(&till, "charges.levy_ppm", json!(25_000));
    till.scan(TEA);
    till.see("Service charge 10%");
    till.see("SSCL 2.5%");
    // 250.00, 25.00 for service, and 6.88 of both.
    till.see("281.88");
    // The item itself still costs what it says.
    assert_eq!(till.cart().lines[0].total, m(25_000));
    till.press(MORE);
    till.press("No service charge (takeaway)");
    till.until("no service charge", |t| t.cart().total == m(25_625));
    till.settle();
    till.press(MORE);
    till.press("Add the service charge");
    till.until("the service charge", |t| t.cart().total == m(28_188));
}

#[test]
fn cash_is_whole_rupees_and_a_card_is_exact() {
    let mut till = open(At::Till);
    set(&till, "charges.levy_ppm", json!(25_000));
    set(&till, "cash.rounding_increment", json!(100));
    till.scan(TEA);
    // 256.25 is 256.00 in cash.
    till.see("256.25");
    till.see("In cash");
    till.keys(&["f9"]);
    till.see("Rounded from 256.25 for cash");
    till.see("Exact 256.00");
    till.settle();
    till.keys(&["f3"]);
    till.settle();
    till.see("Amount (LKR) · empty = the rest, 256.25");
    // Some on the card: the rest is no longer all cash, so it is exact.
    till.typed("100");
    till.keys(&["enter"]);
    till.see("Exact 156.25");
    till.press("Remove Card (separate terminal) 100.00");
    till.see("Exact 256.00");
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    let sale = last_sale(&till);
    assert_eq!((sale.total, sale.rounding), (m(25_600), m(-25)));
    assert_eq!(sale.tenders[0].kind, TenderKind::Cash);

    // It goes back as it came: in cash 256.00, to a card 256.25.
    till.keys(&["f7"]);
    till.see(&sale.receipt_number);
    till.settle();
    till.app
        .type_text("label:Receipt number", &sale.receipt_number)
        .unwrap();
    till.keys(&["enter"]);
    till.see("Return everything");
    till.press("Return everything");
    till.see("Refund 256.00");
    till.see("Before rounding");
    till.press("label:Refund by");
    till.press("Card (separate terminal)");
    till.see("Refund 256.25");
    till.settle();
    till.press("label:Refund by");
    till.press("Cash");
    till.see("Refund 256.00");
    till.settle();
    till.press("Refund 256.00");
    till.see("Return completed");
    till.see("256.00");
}

#[test]
fn a_product_has_a_second_name_and_a_wholesale_price() {
    let mut till = open(At::Till);
    till.keys(&["f6"]);
    till.see("Mug");
    till.press("Mug");
    till.see("Price and codes");
    till.settle();
    till.app.type_text("label:Second name", "කෝප්පය").unwrap();
    till.app
        .type_text("label:Wholesale price for Mug", "950")
        .unwrap();
    till.press("Save");
    till.settle();
    till.keys(&["f6"]);
    till.see("Loose rice");
    // It is found by either name.
    till.app
        .type_text("label:Filter by name, SKU or barcode", "කෝප්පය")
        .unwrap();
    till.see("1 product");
    till.see("Mug");
}
