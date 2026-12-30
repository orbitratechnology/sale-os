//! First run, sign-in, lock and moving between screens.
mod support;

use pos_domain::access::Role;
use pos_runtime::api::{self, app};
use pos_runtime::dto::NewStaffInput;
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
    // The rail says who sells.
    till.see("Nuwan");
    let shop = till
        .run(pos_runtime::api::config::business_profile_get(&till.services))
        .unwrap();
    assert_eq!(shop.name, "Nuwan Stores");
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

/// Gives someone a card, as the owner does in the settings.
fn give_a_card(till: &TestTill, name: &str, card: &str) {
    let all = till.run(app::staff_list(&till.services)).unwrap();
    let who = all.iter().find(|p| p.display_name == name).unwrap();
    till.run(app::staff_set_card(
        &till.services,
        who.user_id,
        who.version,
        Some(card.into()),
    ))
    .unwrap();
}

#[test]
fn a_card_signs_in_from_the_list_and_from_anyones_pin_pad() {
    let mut till = TestTill::start(At::Till);
    till.run(app::staff_create(
        &till.services,
        NewStaffInput {
            display_name: "Kamala".into(),
            role: Role::Cashier,
            pin: CASHIER_PIN.into(),
        },
    ))
    .unwrap();
    give_a_card(&till, "Kamala", "0012345678");
    give_a_card(&till, "Nuwan", "0087654321");
    till.keys(&["f12"]);
    till.see("Who is signing in?");
    till.see("Or hold your card to the reader.");
    till.scan("0099999999");
    till.see("Nobody here has this card. Use your PIN instead.");
    till.scan("0012345678");
    till.see("Cash drawer");
    assert!(!till.app.shows("Settings"), "{:?}", till.texts());

    // Over someone else's pad: nobody's PIN is tried with it.
    till.settle();
    till.keys(&["f12"]);
    till.see("Who is signing in?");
    till.settle();
    till.press("Kamala");
    till.see("role:group[PIN for Kamala]");
    till.settle();
    // At a person's speed.
    till.typed("1");
    till.settle();
    till.typed("2");
    till.scan("0087654321");
    till.see("Settings");
    let failed: i64 = till.run(async {
        api::report::audit_list(&till.services, Default::default(), None, None)
            .await
            .unwrap()
            .rows
            .iter()
            .filter(|r| r.action == "auth.login_failed")
            .count()
            .try_into()
            .unwrap()
    });
    assert_eq!(failed, 1, "the card nobody has");
}

/// Quick fingers on a number pad are as fast as a slow reader. No card is as short as this.
#[test]
fn a_pin_typed_in_a_rush_is_still_a_pin() {
    let mut till = TestTill::start(At::Till);
    till.see("Audit log");
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.scan(OWNER_PIN);
    till.see("Audit log");
    // A wrong one is a wrong PIN, not a card that nobody has.
    till.settle();
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.scan("99999");
    till.see("text:/PIN/");
    till.settle();
    assert!(!till.app.shows("That value is not valid. Check it and try again."));
    till.scan(OWNER_PIN);
    till.see("Audit log");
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

#[test]
fn a_lost_till_comes_back_from_the_cloud_on_a_new_device() {
    let (mut old, cloud) = TestTill::linked();
    old.press("Settings");
    old.press("Backups");
    old.see("One backup a day goes to the cloud, encrypted. None has been sent yet.");
    old.press("Send now");
    old.see("Backed up and sent to the cloud.");
    old.see("text:/The newest there was made /");
    let key = old
        .run(pos_runtime::api::backup::security_recovery_key(&old.services))
        .unwrap();

    let mut new = old.new_device(&cloud);
    new.see("Set up Sale OS");
    new.press("Restore a till from the cloud");
    new.fill("label:Cloud account email", cloud.email);
    new.fill("label:Password", "not this one");
    new.press("role:button[Sign in]");
    new.see("That email or password is not right for the cloud account.");
    new.fill("label:Password", cloud.password);
    new.keys(&["enter"]);
    new.see("Nuwan Stores · Till 1 (R01)");
    new.press("label:/Choose the backup of .*/");
    new.see("text:/The device this till was on is disconnected from the cloud/");
    new.fill("label:Recovery key", "1234");
    new.press("Restore on this device");
    new.see("text:/That recovery key does not open this backup/");
    new.fill("label:Recovery key", &key);
    new.press("Restore on this device");
    new.see("Restored. Sale OS is restarting…");
}

#[test]
fn a_new_shop_can_still_be_set_up_after_looking_in_the_cloud() {
    let (old, cloud) = TestTill::linked();
    let mut new = old.new_device(&cloud);
    new.press("Restore a till from the cloud");
    new.fill("label:Cloud account email", cloud.email);
    new.fill("label:Password", cloud.password);
    new.keys(&["enter"]);
    new.see("text:/This account has no backups in the cloud/");
    new.press("Back");
    new.see("label:Cloud account email");
    new.press("Back");
    new.see("Set up Sale OS");
}
