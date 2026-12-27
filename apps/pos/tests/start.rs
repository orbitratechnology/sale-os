//! First run, sign-in, lock and moving between screens.
mod support;

use support::{At, CASHIER_PIN, OWNER_PIN, TestTill};

#[test]
fn a_new_shop_is_set_up_with_the_keyboard_alone() {
    let mut till = TestTill::start(At::FirstRun);
    till.see("Set up Sale OS");
    till.fill("label:Business name", "Nuwan Stores");
    till.keys(&["enter"]);
    till.see("Country code");
    till.fill("label:Country code", "LK");
    till.fill("label:Time zone", "Asia/Colombo");
    till.fill("label:Currency", "LKR");
    till.keys(&["enter"]);
    till.see("Prices include tax");
    till.fill("label:Rate 1 (%)", "18");
    till.keys(&["enter"]);
    till.fill("label:Owner's name", "Nuwan");
    till.fill("label:PIN (4 to 8 digits)", OWNER_PIN);
    till.fill("label:PIN again", "4321");
    till.keys(&["enter"]);
    // Two different PINs go nowhere.
    till.see("The two PINs do not match.");
    till.fill("label:PIN again", OWNER_PIN);
    till.keys(&["enter"]);
    till.see("Create and sign in");
    till.settle();
    till.keys(&["enter"]);
    till.see("Audit log");
    till.see("Nuwan Stores");
}

#[test]
fn a_person_signs_in_by_name_and_pin() {
    let mut till = TestTill::start(At::SignIn);
    till.see("Kamala");
    till.press("Kamala");
    till.see("role:group[PIN for Kamala]");
    till.settle();
    till.typed("9999");
    till.see("label:4 digits entered");
    till.keys(&["enter"]);
    till.see("Wrong PIN. 4 tries left before a temporary lock.");
    till.typed(CASHIER_PIN);
    till.keys(&["enter"]);
    till.see("Cash drawer");
    // What a cashier may not open is not offered.
    assert!(!till.app.shows("Reports"), "{:?}", till.texts());
    assert!(!till.app.shows("Settings"), "{:?}", till.texts());
}

#[test]
fn locking_goes_back_to_sign_in() {
    let mut till = TestTill::start(At::Till);
    till.see("Audit log");
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.typed(OWNER_PIN);
    till.keys(&["enter"]);
    till.see("Audit log");
}
