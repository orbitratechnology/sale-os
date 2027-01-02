//! One shop's setup in a file, and the next shop that starts from it (ADR-044).
mod support;

use pos_runtime::api;
use support::{At, OWNER_PIN, TestTill};

/// The file of a stocked shop, saved through its settings with the keyboard alone.
fn saved(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("setup.zip");
    let mut till = TestTill::stocked(At::Till);
    till.press("Settings");
    till.settle();
    till.press("Business");
    till.see("Another shop like this one");
    till.press("Save this shop's setup");
    // Said before anything is written: what goes, and what stays.
    till.see("text:/Sales, stock, staff and PINs.*bank's QR code.*/");
    till.settle();
    till.files.choose(path.clone());
    till.press("Save the file…");
    till.see("Saved as setup.zip.");
    till.see("text:/.*“Start from a setup file” on the first screen.*/");
    till.keys(&["escape"]);
    till.settle();
    assert!(!till.app.shows("Saved as setup.zip."));
    path
}

#[test]
fn the_next_shop_starts_with_the_products_of_this_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path());

    let mut till = TestTill::start(At::FirstRun);
    till.see("Set up Sale OS");
    till.files.choose(path);
    till.press("Start from a setup file");
    till.see("From the setup file");
    // Country and taxes are known: three steps and not five.
    till.see("label:Step 1 of 3");
    assert!(!till.app.shows("What kind of shop is it?"));
    till.settle();
    // The name has the keyboard.
    till.typed("kandy");
    till.keys(&["enter"]);
    till.see("Owner's name");
    till.settle();
    till.typed("ruwani");
    till.fill("label:PIN (4 to 8 digits)", OWNER_PIN);
    till.fill("label:PIN again", OWNER_PIN);
    till.keys(&["enter"]);
    till.see("text:/.*VAT 18%.*/");
    till.settle();
    till.keys(&["enter"]);
    till.see("ruwani");
    till.settle();
    let (shop, found) = till.run(async {
        (
            api::config::business_profile_get(&till.services).await.unwrap(),
            api::sale::catalog_lookup_code(&till.services, "4791234567891".into())
                .await
                .unwrap(),
        )
    });
    assert_eq!(
        (shop.name.as_str(), shop.currency_code.as_str()),
        ("kandy", "LKR")
    );
    assert!(shop.address_lines.is_empty() && shop.phone.is_none());
    assert_eq!(found.unwrap().price.minor(), 25_000);
}

/// Another file, a broken one, and a change of mind: the setup goes on as it would have.
#[test]
fn a_file_that_cannot_be_used_says_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path());
    let whole = std::fs::read(&path).unwrap();
    let mut till = TestTill::start(At::FirstRun);
    till.see("Set up Sale OS");
    let choose = |till: &mut TestTill, bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        till.files.choose(path.clone());
        till.press("Start from a setup file");
    };
    choose(&mut till, b"a list of something else");
    till.see("text:/This is not a setup file.*“Save this shop's setup”.*/");
    choose(&mut till, &whole[60..]);
    till.see("text:/This file is damaged or not complete.*/");
    choose(&mut till, &whole);
    till.see("From the setup file");
    assert!(!till.app.shows("text:/This file is damaged.*/"));
    till.settle();
    till.press("Start without the file");
    till.see("label:Step 1 of 5");
    till.see("What kind of shop is it?");
    // Nothing chosen: nothing happens.
    till.press("Start from a setup file");
    till.settle();
    till.see("label:Step 1 of 5");
}
