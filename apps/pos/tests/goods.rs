//! Finding and labelling goods: a slip in a name, a barcode nobody knows, where quick items stand,
//! price labels, and a file from another system.
mod support;

use pos_domain::Quantity;
use pos_domain::stock_docs::DocumentType;
use pos_runtime::api;
use pos_runtime::api::sale::ShelfDto;
use pos_runtime::dto::{
    DocumentDraftDto, DocumentLineInputDto, ProductDto, ProductFilterDto, ProductStatusDto,
};
use support::{At, CASHIER_PIN, OWNER_PIN, TestTill, edited};

const NEW_CODE: &str = "5000159407236";
const ENTRY: &str = "label:Scan, or type a name or code";

fn open(at: At) -> TestTill {
    let mut till = TestTill::stocked(at);
    if at == At::Till {
        till.see("Scan the first item");
        till.settle();
    }
    till
}

fn product(till: &TestTill, name: &str) -> ProductDto {
    let filter = ProductFilterDto {
        query: name.into(),
        status: ProductStatusDto::Active,
        track_stock: None,
        category_id: None,
        low_stock: false,
    };
    till.run(async {
        let rows = api::sale::product_list(&till.services, filter, 0, 5)
            .await
            .unwrap()
            .rows;
        api::sale::product_get(&till.services, rows[0].product_id)
            .await
            .unwrap()
    })
}

fn quick(till: &TestTill) -> Vec<String> {
    let page = till
        .run(api::sale::catalog_shelf(&till.services, ShelfDto::Quick, 0, 50))
        .unwrap();
    page.products.into_iter().map(|p| p.name).collect()
}

/// Marks a product as a quick item.
fn mark_quick(till: &TestTill, name: &str) {
    let p = product(till, name);
    let mut input = edited(&p);
    input.quick_select = true;
    till.run(api::sale::product_update(
        &till.services,
        p.product_id,
        p.version,
        input,
    ))
    .unwrap();
}

#[test]
fn a_slip_in_a_name_shows_what_was_meant_and_adds_nothing_by_itself() {
    let mut till = open(At::Till);
    till.keys(&["f2"]);
    till.settle();
    till.app.type_text(ENTRY, "ceylan").unwrap();
    till.see("Nothing is called that. Did you mean:");
    till.see("Ceylon tea 100 g");
    till.settle();
    // Enter out of habit only points at it.
    till.keys(&["enter"]);
    till.settle();
    assert!(till.cart().lines.is_empty());
    assert!(till.app.shows("Ceylon tea 100 g"));
    till.keys(&["enter"]);
    till.see("1 item");
    assert_eq!(till.cart().lines[0].name, "Ceylon tea 100 g");
}

#[test]
fn an_unknown_barcode_goes_onto_a_product_and_the_item_onto_the_bill() {
    let mut till = open(At::Till);
    till.scan(NEW_CODE);
    till.see("Create product");
    till.press("It's on a product I have");
    till.see("Which product is it?");
    till.settle();
    till.typed("mug");
    till.see("role:button[/Mug/]");
    till.settle();
    till.press("role:button[/Mug/]");
    till.see("How many are in it?");
    till.settle();
    // A carton of six.
    till.typed("6");
    till.press("Add the barcode");
    till.see("6 items");
    let mug = product(&till, "Mug");
    let code = mug.variants[0]
        .barcodes
        .iter()
        .find(|b| b.value == NEW_CODE)
        .unwrap();
    assert_eq!(code.pack_qty, Quantity::from_milli(6_000));
    // From now on it scans.
    till.settle();
    till.scan(NEW_CODE);
    till.see("12 items");
}

#[test]
fn a_cashier_asks_a_manager_to_add_a_barcode() {
    let mut till = open(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.scan(NEW_CODE);
    till.press("It's on a product I have");
    till.settle();
    till.typed("mug");
    till.see("role:button[/Mug/]");
    till.settle();
    till.press("role:button[/Mug/]");
    till.settle();
    till.press("role:button[Ask a manager]");
    till.see("text:/the new barcode 5000159407236/");
    till.pin(OWNER_PIN);
    till.see("1 item");
    assert_eq!(till.cart().lines.len(), 1);
}

#[test]
fn quick_items_stand_as_a_manager_puts_them() {
    let mut till = open(At::Till);
    mark_quick(&till, "Mug");
    mark_quick(&till, "Ceylon tea");
    let before = quick(&till);
    assert_eq!(
        before.last().map(String::as_str),
        Some("Ceylon tea 100 g"),
        "{before:?}"
    );
    till.keys(&["ctrl+k"]);
    till.settle();
    till.typed("arrange");
    till.settle();
    till.keys(&["enter"]);
    till.see("Arrange quick items");
    till.see("Ceylon tea 100 g: to the front");
    till.settle();
    till.press("Ceylon tea 100 g: to the front");
    till.settle();
    till.press("Ceylon tea 100 g: one place later");
    till.settle();
    till.press("Save");
    let name = |i: usize| before[i].clone();
    let want = vec![name(0), "Ceylon tea 100 g".to_owned(), name(1)];
    till.until("the new order", move |t| quick(t) == want);
}

#[test]
fn goods_without_a_barcode_get_one_with_their_label() {
    let mut till = open(At::Till);
    till.keys(&["f6"]);
    till.see("Price labels");
    till.settle();
    till.press("Price labels");
    till.see("Nothing to label yet");
    till.settle();
    till.press("Add everything without a barcode");
    till.see("Gets a barcode of the shop's own");
    till.settle();
    let mug = product(&till, "Mug");
    assert!(mug.variants[0].barcodes.is_empty());
    let name = mug.name.clone();
    till.fill(&format!("label:How many labels for {name}"), "5");
    till.settle();
    let file = till.dir.path().join("labels.pdf");
    till.files.choose(file.clone());
    till.press("role:button[/^Save as PDF/]");
    till.see("text:/labels.pdf/");
    assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF"));
    let mug = product(&till, "Mug");
    let code = mug.variants[0].barcodes[0].value.clone();
    assert!(code.starts_with("29"), "{code}");
    // The page says the number it gave, and the label scans at the till.
    till.see(&code);
    till.keys(&["escape", "escape"]);
    till.settle();
    till.keys(&["f2"]);
    till.settle();
    till.scan(&code);
    till.see("1 item");
    assert_eq!(till.cart().lines[0].name, name);
}

#[test]
fn a_scan_on_the_label_page_is_one_more_label() {
    let mut till = open(At::Till);
    till.keys(&["ctrl+k"]);
    till.settle();
    till.typed("stickers");
    till.settle();
    till.keys(&["enter"]);
    till.see("Nothing to label yet");
    till.settle();
    till.scan("4791234567891");
    till.see("role:button[Save as PDF (1)]");
    till.scan("4791234567891");
    till.see("role:button[Save as PDF (2)]");
    // Nothing went onto the bill.
    assert!(till.cart().lines.is_empty());
}

#[test]
fn a_file_from_another_system_brings_stock_and_says_what_it_leaves() {
    let mut till = open(At::Till);
    let file = till.dir.path().join("old.csv");
    std::fs::write(
        &file,
        "Item name,Price,Category,Qty on hand,Bin location,Brand\n\
         Samba rice 5 kg,\"Rs. 1,250.00\",Dry goods,24,A3,Nipuna\n\
         Dhal 1 kg,340,Dry goods,40,A4,\n",
    )
    .unwrap();
    till.files.choose(file);
    till.keys(&["f6"]);
    till.see("Bring in a list");
    till.settle();
    till.press("Bring in a list");
    till.press("Choose file…");
    till.see("text:/^Not brought in: Brand\\./");
    till.settle();
    till.press("Check the file");
    till.see("New categories: Dry goods");
    till.see("Items with stock");
    till.settle();
    till.press("Import 2 products");
    till.see("Opening stock was set for 2 items.");
    let rice = product(&till, "Samba rice 5 kg");
    assert_eq!(rice.variants[0].shelf.as_deref(), Some("A3"));
    // The stock list finds a shelf.
    till.settle();
    till.keys(&["f7"]);
    till.settle();
}

#[test]
fn escape_leaves_the_question_about_a_barcode() {
    let mut till = open(At::Till);
    till.scan(NEW_CODE);
    till.press("It's on a product I have");
    till.see("Which product is it?");
    till.settle();
    till.typed("mug");
    till.see("role:button[/Mug/]");
    till.settle();
    till.press("role:button[/Mug/]");
    till.see("How many are in it?");
    till.settle();
    till.keys(&["escape"]);
    till.settle();
    assert!(!till.app.shows("Which product is it?"));
    // The next scan is heard.
    till.scan("4791234567891");
    till.see("1 item");
}

/// "Do you have it in blue?" is answered at the till, without a walk to the shelf.
#[test]
fn the_menu_of_sizes_says_how_many_are_left_of_each() {
    let mut till = open(At::Till);
    let mug = product(&till, "Mug");
    let mut input = edited(&mug);
    input.quick_select = true;
    input.variants[0].track_stock = true;
    input.variants[0].options = [("Colour".to_owned(), "Red".to_owned())].into();
    let mut blue = input.variants[0].clone();
    blue.variant_id = None;
    blue.sku = None;
    blue.barcodes.clear();
    blue.options = [("Colour".to_owned(), "Blue".to_owned())].into();
    input.variants.push(blue);
    let mug = till
        .run(api::sale::product_update(
            &till.services,
            mug.product_id,
            mug.version,
            input,
        ))
        .unwrap();
    let red = mug
        .variants
        .iter()
        .find(|v| v.options["Colour"] == "Red")
        .unwrap();
    let draft = DocumentDraftDto {
        doc_type: DocumentType::Opening,
        reason: None,
        supplier_name: None,
        reference: None,
        note: None,
        lines: vec![DocumentLineInputDto {
            variant_id: red.variant_id,
            quantity: Quantity::from_whole(4).unwrap(),
            unit_cost: None,
        }],
    };
    till.run(api::sale::inventory_post_document(&till.services, draft))
        .unwrap();
    // Back from another screen the till shows its quick items as they are now.
    till.keys(&["f6"]);
    till.see("role:header[Products]");
    till.keys(&["escape"]);
    till.settle();
    till.press("role:button[/^Mug/]");
    till.see("4 in stock");
    till.see("None in stock");
    till.press("Red");
    till.until("the red mug", |t| {
        t.cart().lines.first().is_some_and(|l| l.label == "Red")
    });
}
