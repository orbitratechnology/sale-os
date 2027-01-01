//! First run, sign-in, lock and moving between screens.
mod support;

use pos_domain::access::Role;
use pos_runtime::api::backup;
use pos_runtime::api::{self, app};
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::dto::NewStaffInput;
use std::sync::Arc;
use support::{At, CASHIER_PIN, Drive, OWNER_PIN, TestTill};

#[test]
fn a_new_shop_is_set_up_with_the_keyboard_alone() {
    let mut till = TestTill::start(At::FirstRun);
    till.see("Set up Sale OS");
    till.fill("label:Business name", "Nuwan Stores");
    till.keys(&["enter"]);
    // The currency and the time zone come with the country.
    till.see("Country");
    till.settle();
    till.press("label:Country");
    till.settle();
    till.typed("sri");
    till.keys(&["enter"]);
    till.see("Sri Lanka");
    till.see("text:/Sri Lankan Rupee.*/");
    till.settle();
    till.press("Next");
    till.see("Prices include tax");
    // What is usual there is one press.
    till.press("text:/VAT.*18.*/");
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
    till.see("Activity log");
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
    till.pin(CASHIER_PIN);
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
    till.see("Activity log");
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.scan(OWNER_PIN);
    till.see("Activity log");
    // A wrong one is a wrong PIN, not a card that nobody has.
    till.settle();
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.settle();
    till.scan("99999");
    till.see("text:/PIN/");
    till.settle();
    assert!(
        !till
            .app
            .shows("Something typed there does not fit. Check it and try again.")
    );
    till.scan(OWNER_PIN);
    till.see("Activity log");
}

#[test]
fn locking_goes_back_to_sign_in() {
    let mut till = TestTill::start(At::Till);
    till.see("Activity log");
    till.keys(&["f12"]);
    till.see("role:group[PIN for Nuwan]");
    till.pin(OWNER_PIN);
    till.see("Activity log");
}

#[test]
fn a_lost_till_comes_back_from_the_cloud_on_a_new_device() {
    let (mut old, cloud) = TestTill::linked();
    old.press("Settings");
    old.press("Backups");
    old.see("One locked backup a day goes to the cloud. None has been sent yet.");
    old.press("Send now");
    old.see("Backed up and sent to the cloud.");
    old.see("text:/The newest there was made /");
    let key = old
        .run(pos_runtime::api::backup::security_recovery_key(&old.services))
        .unwrap()
        .text;

    let mut new = old.new_device(&cloud);
    new.see("Set up Sale OS");
    new.press("Bring a till back from a backup");
    new.press("Cloud");
    new.fill("label:Cloud account email", cloud.email);
    new.fill("label:Password", "not this one");
    new.press("role:button[Sign in]");
    new.see("That email or password is not right for the cloud account.");
    new.fill("label:Password", cloud.password);
    new.keys(&["enter"]);
    new.see("Nuwan Stores · Till 1 (R01)");
    new.press("label:/Choose the backup of .*/");
    new.see("text:/The device this till was on is disconnected from the cloud/");
    new.fill("label:Recovery key", &another_key());
    new.press("Restore on this device");
    new.see("text:/That recovery key does not open this backup/");
    new.fill("label:Recovery key", &key);
    new.press("Restore on this device");
    new.see_restored("Restored. Sale OS is restarting…");
}

#[test]
fn a_new_shop_can_still_be_set_up_after_looking_in_the_cloud() {
    let (old, cloud) = TestTill::linked();
    let mut new = old.new_device(&cloud);
    new.press("Bring a till back from a backup");
    new.press("Cloud");
    new.fill("label:Cloud account email", cloud.email);
    new.fill("label:Password", cloud.password);
    new.keys(&["enter"]);
    new.see("text:/This account has no backups in the cloud/");
    new.press("Back");
    new.see("label:Cloud account email");
    new.press("Back");
    new.see("Where is the backup?");
    new.press("Back");
    new.see("Set up Sale OS");
}

/// Whole, and of another till.
fn another_key() -> String {
    pos_local_db::crypto::DbKey::from_bytes([0x2a; 32]).recovery_key()
}

#[test]
fn a_lost_till_comes_back_from_a_stick() {
    let keys = Arc::new(MemoryDbKey::default());
    let old = TestTill::keyed(tempfile::tempdir().unwrap(), keys);
    old.set_up();
    let stick = tempfile::tempdir().unwrap();
    old.files.choose(stick.path().join("Sale OS"));
    let key = old.run(async {
        backup::backup_add_folder(&old.services).await.unwrap();
        backup::backup_now(&old.services).await.unwrap();
        backup::security_recovery_key(&old.services).await.unwrap().text
    });
    old.gone();

    let mut new = TestTill::keyed(tempfile::tempdir().unwrap(), Arc::new(MemoryDbKey::default()));
    new.see("Set up Sale OS");
    new.press("Bring a till back from a backup");
    let empty = tempfile::tempdir().unwrap();
    new.files.choose(empty.path().into());
    new.press("USB stick or folder");
    new.see("No Sale OS backups are in that folder.");
    new.files.choose(stick.path().into());
    new.press("USB stick or folder");
    new.press("label:/Choose the backup of .*/");
    new.see("text:/It is locked. Type the recovery key/");
    // It says where the slip is while it is typed, and goes no further with it.
    new.fill("label:Recovery key", &key[..20]);
    new.see("1 of 8 groups are right.");
    let last = key.chars().last().unwrap();
    let slip = if last == '0' { '1' } else { '0' };
    new.fill("label:Recovery key", &format!("{}{slip}", &key[..key.len() - 1]));
    new.see("Group 8 is not right. Look at it once more.");
    let refused = new.app.press("Next").unwrap_err();
    assert!(refused.to_string().contains("is disabled"));
    new.fill("label:Recovery key", &another_key());
    new.see("All of it is there.");
    new.press("Next");
    new.see("text:/That recovery key does not open this backup/");
    new.fill("label:Recovery key", &key);
    new.press("Next");
    new.see("Is this the till?");
    new.see("Nuwan Stores");
    new.see("Till 1 (R01)");
    new.press("Bring it back here");
    new.see_restored("Restored. Sale OS is restarting…");
}

#[test]
fn a_damaged_till_is_repaired_with_the_owners_pin() {
    let keys = Arc::new(MemoryDbKey::default());
    let till = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    till.set_up();
    till.run(backup::backup_now(&till.services)).unwrap();
    let dir = till.gone();
    let file = dir.path().join("pos.db");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[16..2048].fill(0x5a);
    std::fs::write(&file, bytes).unwrap();

    let mut till = TestTill::keyed(dir, keys.clone());
    till.see("This till's data is damaged");
    till.see("A good backup was found");
    till.see("Nuwan Stores");
    till.fill("label:Owner's PIN", "9999");
    till.press("Repair and restart");
    till.see("text:/PIN/");
    till.fill("label:Owner's PIN", OWNER_PIN);
    till.press("Repair and restart");
    till.see_restored("Restored. Sale OS is restarting…");
    let mut till = TestTill::keyed(till.gone(), keys);
    till.see("role:group[PIN for Nuwan]");
}

#[test]
fn damage_that_is_found_while_the_till_runs_is_said_over_every_screen() {
    let keys = Arc::new(MemoryDbKey::default());
    let till = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    till.set_up();
    till.run(backup::backup_now(&till.services)).unwrap();
    let mut till = till.reopened();
    till.services.mark_damaged();
    till.calm();
    till.calm();
    till.calm();
    till.see("This till's data is damaged. Repair it now, before you sell on.");
    till.press("Settings");
    till.press("Repair…");
    till.see("A good backup was found");
    till.see("Nothing was sold since then.");
}

/// The till is gone; its owner has their phone and the paper.
#[test]
fn a_lost_till_comes_back_from_the_owners_drive() {
    use drive_stand_in::Of;
    let old = TestTill::keyed(tempfile::tempdir().unwrap(), Arc::new(MemoryDbKey::default()));
    old.set_up();
    let drive = Drive::new(&old, Of::Microsoft);
    let key = old.run(async {
        let s = &old.services;
        backup::backup_now(s).await.unwrap();
        backup::backup_drive_sign_in(s, pos_runtime::drives::Company::Microsoft, None)
            .await
            .unwrap();
        drive.there.approve();
        backup::backup_drive_signed_in(s).await.unwrap();
        while drive.there.files().len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        backup::security_recovery_key(s).await.unwrap()
    });
    old.gone();

    let empty = tempfile::tempdir().unwrap();
    let mut new = TestTill::keyed_beside(&drive, empty, Arc::default(), At::SignIn, |_| {});
    new.see("Set up Sale OS");
    new.press("Bring a till back from a backup");
    new.press("role:button[OneDrive]");
    new.see("microsoft.com/devicelogin");
    drive.there.let_the_code_run_out();
    new.see("text:/The code was not used in time.*/");
    new.press("role:button[OneDrive]");
    new.see("GQVQ-JKEC");
    drive.there.approve();
    new.press("label:/Choose the backup of .*/");
    new.see(&format!(
        "It opens with key {}. The number is on the paper.",
        key.number
    ));
    new.fill("label:Recovery key", &key.text);
    new.press("Next");
    new.see("Is this the till?");
    new.press("Bring it back here");
    new.see_restored("Restored. Sale OS is restarting…");
}
