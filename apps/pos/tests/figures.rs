//! The owner's figures: what to order, the VAT of some days with its tax invoices, and a rate that
//! changes on a day.
mod support;

use pos_domain::stock_docs::DocumentType;
use pos_domain::{Money, Quantity, VariantId};
use pos_runtime::api;
use pos_runtime::dto::{DocumentDraftDto, DocumentLineInputDto, SalesFilterDto};
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill};

const TEA: &str = "4791234567891";
const TEA_NAME: &str = "Ceylon tea 100 g";

/// A shop that sells for real; the drawer is open.
fn live() -> TestTill {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.run(api::app::register_go_live(&till.services, OWNER_PIN.into()))
        .unwrap();
    till.run(api::cash::cash_session_open(&till.services, Money::from_minor(0)))
        .unwrap();
    till.settle();
    till
}

fn receive(till: &TestTill, item: VariantId, n: i64, supplier: &str) {
    let draft = DocumentDraftDto {
        doc_type: DocumentType::Receipt,
        reason: None,
        supplier_name: Some(supplier.into()),
        reference: None,
        note: None,
        lines: vec![DocumentLineInputDto {
            variant_id: item,
            quantity: Quantity::from_whole(n).unwrap(),
            unit_cost: Some(Money::from_minor(15_000)),
        }],
    };
    till.run(api::sale::inventory_post_document(&till.services, draft))
        .unwrap();
}

fn tea(till: &TestTill) -> VariantId {
    let hit = till.run(api::sale::catalog_search(&till.services, TEA_NAME.into(), 1));
    hit.unwrap()[0].variant_id
}

/// Sells tea for cash, `n` of it.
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

#[test]
fn the_list_says_what_to_order_and_goes_along_as_a_file() {
    let mut till = live();
    let item = tea(&till);
    receive(&till, item, 5, "Lanka Tea");
    sell(&mut till, 4);
    till.keys(&["shift+f6"]);
    till.see("role:tab[What to order]");
    till.press("role:tab[What to order]");
    // Four in a week at least: eight for two weeks, and one is there.
    till.see(TEA_NAME);
    till.see("Lanka Tea");
    till.see("1 day");
    till.see("7");
    till.see("text:/^All of it costs about 1,050\\.00/");
    till.settle();

    let file = till.dir.path().join("order.csv");
    till.files.choose(file.clone());
    till.press("Print or save");
    till.press("Save as a spreadsheet");
    till.see("Saved order.csv.");
    let csv = std::fs::read_to_string(&file).unwrap();
    assert!(csv.contains("Lanka Tea") && csv.contains(",7,1050.00"), "{csv}");
    let file = till.dir.path().join("order.pdf");
    till.files.choose(file.clone());
    till.settle();
    till.press("Print or save");
    till.press("Save as PDF");
    till.see("Saved order.pdf.");
    assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF"));

    // Its history opens beside the list.
    till.settle();
    till.press(TEA_NAME);
    till.see(&format!("History: {TEA_NAME}"));
}

#[test]
fn a_cashier_sees_what_is_there_but_not_what_to_order() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.see("Scan the first item");
    till.settle();
    till.keys(&["shift+f6"]);
    till.see("role:header[Stock]");
    till.settle();
    assert!(!till.app.shows("What to order"));
}

#[test]
fn the_vat_and_its_tax_invoices_are_in_the_reports() {
    let mut till = live();
    sell(&mut till, 2);
    till.run(async {
        let s = &till.services;
        support::with_tax_number(s).await;
        let any = SalesFilterDto {
            from: None,
            to: None,
            receipt: None,
            cashier_user_id: None,
            tender: None,
        };
        let sales = api::sale::sales_list(s, any, None, None).await.unwrap();
        api::sale::tax_invoice_issue(
            s,
            sales.rows[0].sale_id,
            "114223344".into(),
            "Lanka Hotels".into(),
            vec!["1 Fort".into()],
        )
        .await
        .unwrap();
    });
    till.press("Reports");
    till.see("role:header[Reports]");
    till.settle();
    till.press("role:tab[VAT]");
    till.see("VAT on sales");
    till.see("Lanka Hotels");
    till.see("114223344");
    till.settle();
    let file = till.dir.path().join("vat.csv");
    till.files.choose(file.clone());
    till.press("Save as a spreadsheet");
    till.press("This report");
    till.see("text:/^Saved 1 row to/");
    let csv = std::fs::read_to_string(&file).unwrap();
    assert!(
        csv.starts_with("\u{feff}tax,rate_percent") || csv.starts_with("tax,rate_percent"),
        "{csv}"
    );
}

#[test]
fn a_new_rate_waits_for_its_day() {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.keys(&["ctrl+,"]);
    till.see("role:header[Settings]");
    till.press("Taxes");
    till.see("New rate of SSCL from a day on");
    till.settle();
    till.fill("label:New rate of SSCL from a day on", "3");
    till.press("role:button[Save]");
    till.see("Choose the day the new rate begins.");
    till.settle();
    // The first day the calendar offers after today is as good as any.
    till.press("label:The day it begins >> nth=1");
    till.settle();
    till.keys(&["right", "enter"]);
    till.settle();
    till.press("role:button[Save]");
    till.settle();
    till.see("Saved.");
    let all = till.run(api::app::settings_get(&till.services)).unwrap();
    let change = all.iter().find(|s| s.key == "charges.levy_change").unwrap();
    assert_eq!(change.value["ppm"], 30_000, "{:?}", change.value);
    till.settle();
    till.press("role:button[Remove]");
    till.until("the change is gone", |t| {
        let all = t.run(api::app::settings_get(&t.services)).unwrap();
        all.iter()
            .any(|s| s.key == "charges.levy_change" && s.value.is_null())
    });
}
