//! Keeping the range of goods: finding, adding and changing products, and their categories.
mod support;

use nsh_core::picker::PickedFile;
use pos_domain::Money;
use pos_domain::catalog::{Glyph, Tint};
use pos_runtime::api;
use pos_runtime::dto::{ProductFilterDto, ProductRowDto, ProductStatusDto};
use support::{At, CASHIER_PIN, TestTill};

const FIND: &str = "label:Filter by name or code";

fn products() -> TestTill {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.keys(&["f6"]);
    till.see("Loose rice");
    till.settle();
    till
}

fn names(till: &TestTill, query: &str, status: ProductStatusDto) -> Vec<String> {
    let filter = ProductFilterDto {
        query: query.into(),
        status,
        track_stock: None,
        category_id: None,
        low_stock: false,
    };
    till.run(api::sale::product_list(&till.services, filter, 0, 50))
        .unwrap()
        .rows
        .into_iter()
        .map(|p| p.name)
        .collect()
}

#[test]
fn the_list_narrows_while_typing_and_says_when_nothing_matches() {
    let mut till = products();
    till.see("4 products");
    till.app.type_text(FIND, "rice").unwrap();
    till.see("2 products");
    assert!(!till.app.shows("Mug"));
    till.app.type_text(FIND, "xyz").unwrap();
    till.see("No products match.");
}

#[test]
fn a_scan_finds_its_product_and_does_not_sell_it() {
    let mut till = products();
    till.scan("4791234567891");
    till.see("1 product");
    till.see("Ceylon tea 100 g");
    assert!(till.cart().lines.is_empty());
}

#[test]
fn what_was_asked_is_still_there_after_a_product() {
    let mut till = products();
    till.app.type_text(FIND, "rice").unwrap();
    till.see("2 products");
    till.press("Rice cake");
    till.see("Price and codes");
    till.press("Back");
    till.see("2 products");
}

#[test]
fn a_new_product_is_saved_and_sells() {
    let mut till = products();
    till.press("New product");
    till.see("Price and codes");
    till.app.type_text("label:Name", "Coconut oil").unwrap();
    till.app
        .type_text("label:Price for Coconut oil", "650.00")
        .unwrap();
    till.app
        .type_text("label:Add barcode for Coconut oil", "4790000000019")
        .unwrap();
    till.keys(&["enter"]);
    till.see("label:Remove barcode 4790000000019");
    till.keys(&["ctrl+s"]);
    till.see("Coconut oil saved");
    till.see("5 products");
    till.press("Till");
    till.calm();
    till.scan("4790000000019");
    till.see("1 item");
    assert_eq!(till.cart().total, Money::from_minor(65_000));
}

#[test]
fn what_is_missing_is_said_at_its_field() {
    let mut till = products();
    till.press("New product");
    till.see("Price and codes");
    till.press("Save");
    till.see("Enter the product name.");
    till.app.type_text("label:Name", "Broom").unwrap();
    till.press("Save");
    till.see("Enter a price like 1.20.");
    till.app.type_text("label:Price for Broom", "900").unwrap();
    till.app.type_text("label:Item code for Broom", "MUG").unwrap();
    till.press("Save");
    till.see("Item code MUG already belongs to another product.");
    assert!(names(&till, "Broom", ProductStatusDto::All).is_empty());
}

#[test]
fn options_make_variants_and_a_scan_goes_to_the_chosen_one() {
    let mut till = products();
    till.press("Mug");
    till.see("Price and codes");
    till.press("Add option");
    till.app.type_text("label:Option 1", "Colour").unwrap();
    till.app.type_text("label:Option 1 values", "Red, Blue").unwrap();
    till.see("Variants (2)");
    till.app.type_text("label:Item code for Blue", "MUG-B").unwrap();
    // Leaves the field: what is typed in one is never a scan.
    till.press("Blue");
    till.settle();
    till.scan("4790000000026");
    till.see("label:Remove barcode 4790000000026");
    till.press("Save");
    till.see("Mug saved");
    let filter = ProductFilterDto {
        query: "4790000000026".into(),
        status: ProductStatusDto::Active,
        track_stock: None,
        category_id: None,
        low_stock: false,
    };
    let row = till
        .run(api::sale::product_list(&till.services, filter, 0, 5))
        .unwrap()
        .rows
        .remove(0);
    let mug = till
        .run(api::sale::product_get(&till.services, row.product_id))
        .unwrap();
    let blue = mug
        .variants
        .iter()
        .find(|v| v.options.get("Colour").is_some_and(|c| c == "Blue"))
        .unwrap();
    assert_eq!(blue.barcodes[0].raw, "4790000000026");
    assert_eq!(blue.price, Money::from_minor(120_000));
}

#[test]
fn leaving_with_changes_asks_first() {
    let mut till = products();
    till.press("Mug");
    till.see("Price and codes");
    till.app.type_text("label:Name", " large").unwrap();
    till.press("Back");
    till.see("Leave without saving?");
    till.press("Keep editing");
    till.see("Not saved yet");
    till.press("Back");
    till.press("Leave");
    till.see("4 products");
    assert_eq!(names(&till, "Mug", ProductStatusDto::Active), ["Mug"]);
}

#[test]
fn an_archived_product_leaves_the_list_and_is_found_among_the_archived() {
    let mut till = products();
    till.press("Mug");
    till.see("Archive product");
    till.press("Archive product");
    till.see("Archive Mug?");
    till.press("role:button[Archive]");
    till.see("3 products");
    assert_eq!(names(&till, "", ProductStatusDto::Archived), ["Mug"]);
}

#[test]
fn an_unknown_barcode_becomes_a_product_in_the_cart() {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.settle();
    till.scan("4790000000033");
    till.see("Create product");
    till.press("Create product");
    till.see("label:Remove barcode 4790000000033");
    till.app.type_text("label:Name", "Candles").unwrap();
    till.app.type_text("label:Price for Candles", "80").unwrap();
    till.press("Save");
    till.see("1 item");
    assert_eq!(till.cart().lines[0].name, "Candles");
}

#[test]
fn a_cashier_reads_products_but_cannot_change_them() {
    let mut till = TestTill::stocked(At::SignIn);
    till.sign_in("Kamala", CASHIER_PIN);
    till.keys(&["f6"]);
    till.see("Mug");
    assert!(!till.app.shows("New product"));
    till.press("Mug");
    till.see("Price and codes");
    assert!(!till.app.shows("Save"));
    assert!(!till.app.shows("Archive product"));
}

#[test]
fn categories_are_made_nested_renamed_and_archived() {
    let mut till = products();
    till.press("Categories");
    till.see("No categories yet.");
    till.press("New category");
    till.app.type_text("label:Name", "Drinks").unwrap();
    till.keys(&["enter"]);
    till.see("role:button[Drinks]");
    till.press("Drinks");
    till.see("Edit category");
    till.fill("label:Name", "Beverages");
    till.press("Save");
    till.see("role:button[Beverages]");
    till.press("Beverages");
    till.press("Archive");
    till.see("No categories yet.");
}

#[test]
fn a_phone_shows_products_in_two_lines_and_opens_one() {
    let mut till = TestTill::on_a_phone();
    till.press("More");
    till.press("Products");
    till.see("Ceylon tea 100 g");
    till.see("text:/TEA · 0 on hand/");
    till.press("Ceylon tea 100 g");
    till.see("Price and codes");
}

#[test]
fn a_file_is_checked_then_imported_and_its_faults_are_listed() {
    let mut till = products();
    let file = till.dir.path().join("range.csv");
    std::fs::write(
        &file,
        "Item,Price,SKU\nSoap,120.00,SOAP\nBrush,abc,BRUSH\nMug,1200.00,MUG\n",
    )
    .unwrap();
    till.press("Bring in a list");
    till.see("Choose file…");
    // Cancelling the dialog changes nothing.
    till.press("Choose file…");
    till.settle();
    till.files.choose(file);
    till.press("Choose file…");
    till.see("range.csv · 3 rows");
    till.see("Soap, Brush, Mug");
    till.press("Check the file");
    till.see("What will happen");
    till.see("Rows that will not be imported");
    assert!(names(&till, "Soap", ProductStatusDto::All).is_empty());
    let report = till.dir.path().join("faults.csv");
    till.files.choose(report.clone());
    till.press("Save error report");
    till.see("Saved faults.csv.");
    assert!(std::fs::read_to_string(report).unwrap().contains("Brush"));
    till.press("Import 1 products");
    till.see("2 rows were not imported.");
    assert_eq!(names(&till, "Soap", ProductStatusDto::Active), ["Soap"]);
}

fn shot(name: &str) -> PickedFile {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(900, 600, |x, y| image::Rgb([(x / 4) as u8, (y / 3) as u8, 90]))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    PickedFile::new(name, "image/jpeg", bytes.into_inner().into())
}

fn row(till: &TestTill, name: &str) -> ProductRowDto {
    let filter = ProductFilterDto {
        query: name.into(),
        status: ProductStatusDto::Active,
        track_stock: None,
        category_id: None,
        low_stock: false,
    };
    till.run(api::sale::product_list(&till.services, filter, 0, 5))
        .unwrap()
        .rows
        .remove(0)
}

#[test]
fn an_icon_and_a_colour_are_chosen_from_the_list_and_can_be_automatic_again() {
    let mut till = products();
    let was = row(&till, "Mug").look;
    till.press("Change the picture of Mug");
    till.see("label:Find an icon: milk, soap, shoes…");
    till.app
        .type_text("label:Find an icon: milk, soap, shoes…", "umbrella")
        .unwrap();
    till.press("role:dialog >> role:radio[/mbrella/]");
    till.press("role:dialog >> role:radio[Violet]");
    till.press("role:dialog >> Save");
    till.until("the violet umbrella", |till| {
        let now = row(till, "Mug").look;
        (now.icon, now.colour) == (Glyph::Umbrella, Tint::Violet)
    });
    // It is kept before the dialog knows, which then closes.
    till.settle();
    till.press("Change the picture of Mug");
    till.see("role:dialog >> Automatic");
    till.press("role:dialog >> Automatic");
    till.press("role:dialog >> Save");
    till.until("the automatic picture", |till| row(till, "Mug").look == was);
}

#[test]
fn a_photo_is_put_on_a_product_and_taken_off_again() {
    let mut till = products();
    let id = row(&till, "Mug").product_id;
    till.press("Change the picture of Mug");
    till.app.answer_picks_myself();
    till.press("role:dialog >> Choose photo");
    till.app.answer_pick(vec![shot("mug.jpg")]).unwrap();
    till.see("role:dialog >> Remove photo");
    let kept = till
        .run(api::product_photo_get(&till.services, id))
        .unwrap()
        .expect("a photo is kept");
    let kept = image::load_from_memory(&kept).unwrap();
    assert_eq!(kept.width(), kept.height());
    till.press("role:dialog >> Remove photo");
    till.see("role:dialog >> Choose photo");
    till.settle();
    assert!(
        till.run(api::product_photo_get(&till.services, id))
            .unwrap()
            .is_none()
    );
}

#[test]
fn many_photos_find_their_products_by_the_names_of_the_files() {
    let mut till = products();
    till.press("Add photos");
    till.app.answer_picks_myself();
    till.press("role:dialog >> Choose photos");
    till.app
        .answer_pick(vec![
            shot("4791234567891.jpg"),
            shot("MUG.jpg"),
            shot("IMG_0042.jpg"),
        ])
        .unwrap();
    till.see("2 of 3 photos have a product");
    // The one that says nothing is placed by hand.
    till.app.type_text("label:Which product is it?", "Loose").unwrap();
    till.see("role:dialog >> role:button[/Loose rice/]");
    till.press("role:dialog >> role:button[/Loose rice/]");
    till.see("3 of 3 photos have a product");
    till.press("Add 3 photos");
    till.see("3 photos added");
    for name in ["Ceylon tea", "Mug", "Loose rice"] {
        let id = row(&till, name).product_id;
        assert!(
            till.run(api::product_photo_get(&till.services, id))
                .unwrap()
                .is_some(),
            "{name}"
        );
    }
}
