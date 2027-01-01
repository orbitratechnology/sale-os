//! Settings: who sees what, that a change is kept, and settling what the cloud disagrees with.
mod support;

use drive_stand_in::Of;
use pos_application::sync::{PushRecord, SyncStore};
use pos_domain::{Money, Timestamp};
use pos_local_db::SqliteStore;
use pos_runtime::api;
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::dto::{ProductFilterDto, ProductStatusDto, StaffDto};
use pos_sync::{EventResult, ResultStatus};
use std::sync::Arc;
use support::{At, CASHIER_PIN, Drive, OWNER_PIN, TestTill};

fn settings(page: &str) -> TestTill {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.keys(&["ctrl+,"]);
    till.see("Business");
    till.press(page);
    till.settle();
    till
}

fn staff(till: &TestTill) -> Vec<StaffDto> {
    till.run(api::app::staff_list(&till.services)).unwrap()
}

fn setting(till: &TestTill, key: &str) -> serde_json::Value {
    till.run(api::app::settings_get(&till.services))
        .unwrap()
        .into_iter()
        .find(|s| s.key == key)
        .unwrap_or_else(|| panic!("no setting {key}"))
        .value
}

#[test]
fn the_shops_details_are_checked_and_kept() {
    let mut till = settings("Business");
    till.see("label:Business name");
    till.fill("label:Business name", "");
    till.press("Save details");
    till.see("Business name is required.");
    till.fill("label:Business name", "Nuwan & Sons");
    till.keys(&["ctrl+s"]);
    till.see("Saved. New receipts use these details.");
    let b = till
        .run(api::config::business_profile_get(&till.services))
        .unwrap();
    assert_eq!(b.name, "Nuwan & Sons");
}

#[test]
fn details_not_saved_are_asked_about_before_leaving() {
    let mut till = settings("Business");
    till.see("label:Business name");
    till.fill("label:Business name", "Other");
    // Another page of the settings keeps what was typed.
    till.press("Staff");
    till.see("People who can sign in");
    till.press("Business");
    till.settle();
    assert!(till.app.shows("Save details"));
    till.keys(&["f6"]);
    till.settle();
    assert!(!till.app.shows("Loose rice"), "left without asking");
}

#[test]
fn a_cashier_is_added_and_can_sign_in() {
    let mut till = settings("Staff");
    till.press("Add a staff member");
    till.settle();
    till.fill("label:Name", "Kamala");
    till.fill("label:PIN (4–8 digits)", CASHIER_PIN);
    till.fill("label:PIN again", "9999");
    till.press("role:dialog[Add a staff member] >> role:button[Add]");
    till.see("The two PINs differ.");
    till.fill("label:PIN again", CASHIER_PIN);
    till.press("role:dialog[Add a staff member] >> role:button[Add]");
    till.see("text:/Kamala can now sign in as .*/");
    let kamala = staff(&till)
        .into_iter()
        .find(|p| p.display_name == "Kamala")
        .unwrap();
    assert!(kamala.active);
}

#[test]
fn a_card_is_given_by_holding_it_to_the_reader() {
    let mut till = settings("Staff");
    let has_card = |till: &TestTill| staff(till)[0].has_card;
    till.press("label:Actions for Nuwan");
    till.press("Give a card");
    till.see("Card for Nuwan");
    till.settle();
    till.scan("0012345678");
    till.see("Nuwan can use the card now.");
    till.see("Has a card");
    assert!(has_card(&till));
    till.settle();
    till.press("label:Actions for Nuwan");
    till.press("Change or remove the card");
    till.settle();
    till.press("Remove the card");
    till.see("Nuwan's card no longer works.");
    assert!(!has_card(&till));
}

#[test]
fn the_last_owner_cannot_be_deactivated() {
    let mut till = settings("Staff");
    till.press("label:Actions for Nuwan");
    till.press("Deactivate");
    till.settle();
    till.press("role:dialog[Deactivate Nuwan] >> role:button[Deactivate]");
    till.see("The business must keep at least one active owner.");
}

#[test]
fn a_tax_rate_is_added_and_a_wrong_one_refused() {
    let mut till = settings("Taxes");
    till.see("VAT");
    till.press("Add a rate");
    till.settle();
    till.fill("label:Name", "Levy");
    // Letters do not get in, so there is no rate yet.
    till.fill("label:Rate (%)", "much");
    till.press("role:dialog[Add a rate] >> role:button[Save]");
    till.see("Enter the rate as a percentage, e.g. 20 or 7.5.");
    till.fill("label:Rate (%)", "2.5");
    till.press("role:dialog[Add a rate] >> role:button[Save]");
    till.settle();
    till.see("Levy");
    let taxes = till.run(api::config::tax_config_get(&till.services)).unwrap();
    assert!(
        taxes
            .rates
            .iter()
            .any(|r| r.name == "Levy" && r.rate_ppm == 25_000)
    );
}

#[test]
fn a_switch_is_kept_at_once() {
    let mut till = settings("Cash drawer >> nth=1");
    let was = setting(&till, "cash.require_session_for_sale");
    till.settle();
    till.press("role:switch >> nth=0");
    till.until("the other setting", |till| {
        setting(till, "cash.require_session_for_sale") != was
    });
}

#[test]
fn a_network_printer_is_set_up_and_can_be_removed() {
    let mut till = settings("Devices");
    till.see("Receipt printer");
    till.press("label:Set up Receipt printer");
    till.settle();
    till.press("It is not in the list");
    till.fill("label:The printer's address", "192.0.2.10");
    till.press("Save printer");
    till.see("Saved. The next receipt prints here.");
    let kept = till.run(api::device::devices_list(&till.services)).unwrap();
    assert_eq!(kept.len(), 1);
    let config = &kept[0].config;
    assert_eq!(config["connection"]["host"], "192.0.2.10");
    assert_eq!(config["connection"]["port"], 9100);
    till.see("label:Actions for Receipt printer");
    till.press("label:Actions for Receipt printer");
    till.press("Remove");
    till.see("label:Set up Receipt printer");
    assert!(
        till.run(api::device::devices_list(&till.services))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_serial_scale_keeps_its_format() {
    let mut till = settings("Devices");
    till.see("Scale");
    // One that is not plugged in now is still in the list, as the one in use.
    till.run(async {
        let scale = pos_runtime::api::device::DeviceInputDto {
            device_id: None,
            kind: "scale".into(),
            role: None,
            name: "Scale".into(),
            config: serde_json::json!({"serial": {"port": "/dev/ttyNONE", "baud": 9600}}),
            enabled: true,
            base_version: None,
        };
        api::device::device_save(&till.services, scale).await.unwrap();
    });
    till.press("Backups");
    till.press("Devices");
    till.press("label:Actions for Scale");
    till.press("Change…");
    till.see("In use now");
    till.settle();
    till.press("Save scale");
    till.see("text:/Saved\\. .*/");
    let kept = till.run(api::device::devices_list(&till.services)).unwrap();
    let config = &kept[0].config;
    assert_eq!(config["serial"]["dataBits"], "eight");
    assert_eq!(config["protocol"], "toledo8217");
}

#[test]
fn a_backup_is_made_and_checked_and_a_restore_asks_first() {
    let mut till = settings("Backups");
    till.see("Saved backups");
    till.press("role:button[Back up now]");
    till.see("text:/Backed up: .*/");
    till.settle();
    till.press("label:/Actions for the backup of .*/");
    till.press("Check");
    till.see("Whole");
    till.settle();
    till.press("label:/Actions for the backup of .*/");
    till.press("Restore…");
    till.see("text:/I understand that sales, returns .*/");
    // Nothing happens before it is ticked.
    let refused = till.app.press("Restore and restart").unwrap_err();
    assert!(refused.to_string().contains("is disabled"));
}

#[test]
fn without_a_cloud_the_page_says_so() {
    let mut till = settings("Cloud");
    till.see("Not linked to a cloud");
}

#[test]
fn managers_see_only_what_the_day_needs() {
    let till = TestTill::stocked(At::Till);
    till.run(async {
        let manager = pos_runtime::dto::NewStaffInput {
            display_name: "Ruwan".into(),
            role: pos_domain::access::Role::Manager,
            pin: "2580".into(),
        };
        let made = api::app::staff_create(&till.services, manager).await.unwrap();
        api::app::auth_login(&till.services, made.user_id, "2580".into())
            .await
            .unwrap();
        api::app::auth_change_pin(&till.services, "2580".into(), "3691".into())
            .await
            .unwrap();
    });
    let mut till = till.reopened();
    till.keys(&["ctrl+,"]);
    // The first of their pages is how the checkout looks.
    till.see("Checkout layout");
    let texts = till.texts();
    for hidden in ["Backups", "Taxes", "Security"] {
        assert!(!texts.iter().any(|t| t == hidden), "{hidden} is offered");
    }
}

/// Changes the mug's price here, and has the cloud answer that it was changed there too.
fn disagree(till: &TestTill) {
    till.run(async {
        let s = &till.services;
        let filter = ProductFilterDto {
            query: "Mug".into(),
            status: ProductStatusDto::Active,
            track_stock: None,
            category_id: None,
            low_stock: false,
        };
        let row = api::sale::product_list(s, filter, 0, 1)
            .await
            .unwrap()
            .rows
            .remove(0);
        let mug = api::sale::product_get(s, row.product_id).await.unwrap();
        let mut input = support::edited(&mug);
        input.variants[0].price = Money::from_minor(130_000);
        api::sale::product_update(s, mug.product_id, mug.version, input)
            .await
            .unwrap();
        let store = SqliteStore::new(s.db.clone().unwrap());
        let sent = store.outbox_batch(0, 1000, 10_000_000).await.unwrap();
        let last = sent.last().unwrap();
        assert_eq!(last.event_type, "product.upserted");
        let mut theirs = last.payload.clone();
        theirs["name"] = "Large mug".into();
        theirs["variants"][0]["price"] = 125_000.into();
        store
            .record_push(&PushRecord {
                ack_sequence: last.local_sequence,
                results: vec![EventResult {
                    event_id: last.event_id,
                    local_sequence: last.local_sequence,
                    status: ResultStatus::Conflict,
                    server_seq: None,
                    server_version: Some(5),
                    server_snapshot: Some(theirs),
                    code: Some("VERSION".into()),
                    detail: None,
                    expected_sequence: None,
                    original_status: None,
                }],
                at: Timestamp::from_millis(1_790_000_000_000),
                clock_skew_ms: None,
                blocking_code: None,
            })
            .await
            .unwrap();
    });
}

#[test]
fn a_conflict_is_settled_field_by_field() {
    let till = TestTill::stocked(At::Till);
    disagree(&till);
    let mut till = till.reopened();
    // The pill on the till says so, and leads there.
    till.press("Choose what to keep");
    till.press("role:dialog >> role:button[Choose what to keep]");
    till.see("text:/1,250\\.00/");
    assert!(till.app.shows("Large mug"));
    // The name from the cloud, and a price of neither.
    till.press("role:radiogroup[Name] >> role:radio >> nth=1");
    till.press("role:radiogroup[Price] >> role:radio >> nth=2");
    till.settle();
    till.press("Keep these");
    till.see("text:/Price: enter an amount.*/");
    till.app.type_text("label:New value: Price", "1275").unwrap();
    till.press("Keep these");
    till.see("Nothing was changed in two places");
    let mug = till
        .run(api::sale::product_list(
            &till.services,
            ProductFilterDto {
                query: "mug".into(),
                status: ProductStatusDto::Active,
                track_stock: None,
                category_id: None,
                low_stock: false,
            },
            0,
            1,
        ))
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(mug.name, "Large mug");
    let mug = till
        .run(api::sale::product_get(&till.services, mug.product_id))
        .unwrap();
    assert_eq!(mug.variants[0].price, Money::from_minor(127_500));
}

/// A till with encrypted data, at its settings.
fn with_a_key(page: &str) -> TestTill {
    with_these_keys(page, Arc::default())
}

fn with_these_keys(page: &str, keys: Arc<MemoryDbKey>) -> TestTill {
    let first = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    first.set_up();
    let mut till = TestTill::keyed_owner(first.gone(), keys, |_| {});
    till.see("Scan the first item");
    till.keys(&["ctrl+,"]);
    till.settle();
    till.press(page);
    till.settle();
    till
}

/// "I have it" is not taken on trust: what the paper says is typed back.
#[test]
fn the_owner_types_the_key_back_from_paper() {
    let mut till = with_a_key("Backups");
    till.see("text:/The recovery key is not on paper yet.*/");
    till.press("Show recovery key");
    till.see("text:/^Key [0-9A-F]{4}$/");
    let shown = till.texts();
    let groups: Vec<String> = shown
        .iter()
        .filter(|t| {
            let parts: Vec<usize> = t.split(' ').map(str::len).collect();
            parts == [4, 4, 1] && t.chars().all(|c| c == ' ' || c.is_ascii_hexdigit())
        })
        .cloned()
        .collect();
    assert_eq!(groups.len(), 8, "{shown:?}");
    // There is no printer: it says so, and what to do instead.
    till.press("Print the sheet");
    till.see("text:/No receipt printer is set up.*/");

    till.press("I have it on paper");
    till.see("text:/Take the paper .*/");
    let shown = till.texts();
    assert!(!shown.contains(&groups[0]), "the key is not there to copy");
    let asked: Vec<usize> = shown
        .iter()
        .filter_map(|t| t.strip_prefix("Group ")?.parse().ok())
        .collect();
    assert_eq!(asked.len(), 2, "{shown:?}");
    till.fill(&format!("label:Group {}", asked[0]), &groups[asked[0] - 1]);
    till.fill(&format!("label:Group {}", asked[1]), &groups[(asked[1] + 3) % 8]);
    till.press("Check it");
    till.see("text:/That is not what the key says.*/");
    till.fill(
        &format!("label:Group {}", asked[1]),
        &groups[asked[1] - 1].to_lowercase().replace(' ', ""),
    );
    till.press("Check it");
    till.see("text:/The paper is right.*/");
    till.settle();
    assert!(!till.texts().iter().any(|t| t.contains("not on paper yet")));
}

#[test]
fn a_new_key_needs_the_owners_pin() {
    let mut till = with_a_key("Backups");
    let before = till
        .run(api::backup::security_recovery_key(&till.services))
        .unwrap();
    till.press("New key…");
    till.see("text:/Copies on sticks and elsewhere still open with the old key.*/");
    till.fill("label:Owner's PIN", "9999");
    till.press("Change the key and restart");
    till.see("text:/Wrong PIN.*/");
    till.fill("label:Owner's PIN", OWNER_PIN);
    till.press("Change the key and restart");
    till.see("text:/The key was changed.*/");
    let path = till.dir.path().join("pos.db");
    let old = pos_local_db::crypto::DbKey::from_recovery_key(&before.text).unwrap();
    assert!(
        !till
            .runtime
            .block_on(pos_local_db::crypto::key_opens(&path, &old))
    );
}

#[test]
fn everything_leaves_the_till_locked_unless_the_owner_says_otherwise() {
    let mut till = with_a_key("Backups");
    let to = tempfile::tempdir().unwrap();
    till.press("Export all data…");
    till.see("Lock it with a password");
    till.fill("label:Password", "short");
    till.see("At least 12 characters.");
    let refused = till.app.press("Save the file…").unwrap_err();
    assert!(refused.to_string().contains("is disabled"));
    till.fill("label:Password", "kiri-bath-2026-kandy");
    till.files.choose(to.path().join("all.zip"));
    till.press("Save the file…");
    till.see("text:/Exported .* rows from .*/");
    // Once more, for the paper.
    till.see("kiri-bath-2026-kandy");
    till.press("role:button[Close] >> nth=1");
    let bytes = std::fs::read(to.path().join("all.zip")).unwrap();
    let there = |what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    assert!(there(b"manifest.json") && !there(b"Nuwan Stores"));

    till.press("Export all data…");
    till.press("Lock it with a password");
    till.see("text:/Anyone who gets the file can read.*/");
    till.files.choose(to.path().join("open.zip"));
    till.press("Save the file…");
    till.see("text:/Exported .* rows from .*/");
    assert!(to.path().join("open.zip").exists());
}

/// It says what is so on this till, and changes when that does.
#[test]
fn where_the_data_is_is_said_as_it_is() {
    let mut till = with_a_key("Your data");
    till.see("The shop's data stays with you");
    till.see("text:/Everything, locked.*/");
    till.see("text:/This till sends nothing over the internet.*/");
    let stick = tempfile::tempdir().unwrap();
    till.files.choose(stick.path().into());
    till.run(api::backup::backup_add_folder(&till.services)).unwrap();
    till.press("Checkout");
    till.press("Your data");
    till.see(&stick.path().display().to_string());
    till.see("text:/Backups of everything, locked. They open.*/");

    // Without a key it does not claim that anything is locked.
    let mut open = settings("Your data");
    open.see("text:/Everything, not locked.*/");
    assert!(
        !open.texts().iter().any(|t| t.contains(", locked")),
        "{:?}",
        open.texts()
    );

    let (mut linked, _cloud) = TestTill::linked();
    linked.keys(&["ctrl+,"]);
    linked.settle();
    linked.press("Your data");
    linked.see("The shop's data is here and in your cloud account");
    linked.see("text:/.*Whoever runs the cloud can read the sales there.*/");
    assert!(
        !linked
            .texts()
            .iter()
            .any(|t| t.contains("sends nothing over the internet"))
    );
}

/// A copy on a stick from before the key was changed asks for the old paper, and comes back with it.
#[test]
fn an_older_copy_comes_back_with_the_old_key() {
    let keys = Arc::new(MemoryDbKey::default());
    let till = with_these_keys("Backups", keys.clone());
    let stick = tempfile::tempdir().unwrap();
    till.files.choose(stick.path().into());
    let old = till.run(async {
        api::backup::backup_add_folder(&till.services).await.unwrap();
        api::backup::backup_now(&till.services).await.unwrap();
        let key = api::backup::security_recovery_key(&till.services).await.unwrap();
        api::backup::security_recovery_key_change(&till.services, OWNER_PIN.into())
            .await
            .unwrap();
        key
    });
    let mut till = TestTill::keyed_owner(till.gone(), keys, |_| {});
    till.run(till.services.settle_keys());
    // Only the stick has the older one now.
    let here = till.dir.path().join("backups");
    for f in std::fs::read_dir(&here).unwrap() {
        std::fs::remove_file(f.unwrap().path()).unwrap();
    }
    till.keys(&["ctrl+,"]);
    till.settle();
    till.press("Backups");
    till.see("text:/.*needs the old key.*/");
    let rows = till.texts();
    let at = rows
        .iter()
        .filter(|t| t.contains("only in"))
        .position(|t| t.contains("needs the old key"))
        .unwrap();
    till.press(&format!("label:/Actions for the backup of .*/ >> nth={at}"));
    till.press("Restore…");
    till.press("text:/I understand that sales, returns .*/");
    till.see("text:/This backup is from before the till got a new key.*/");
    let refused = till.app.press("Restore and restart").unwrap_err();
    assert!(refused.to_string().contains("is disabled"));
    let another = pos_local_db::crypto::DbKey::from_bytes([0x2a; 32]).recovery_key();
    till.fill("label:Recovery key", &another);
    till.press("Restore and restart");
    till.see("text:/That recovery key does not open this backup.*/");
    till.fill("label:Recovery key", &old.text);
    till.press("Restore and restart");
    till.see_restored("Restored. Sale OS is restarting…");
}

/// The owner signs in on their phone; the till shows the code, waits, and sends the first copy.
#[test]
fn backups_go_to_the_owners_drive() {
    let mut till = with_a_key("Business");
    till.run(api::backup::backup_now(&till.services)).unwrap();
    let drive = Drive::new(&till, Of::Google);
    till.press("Backups");
    till.settle();
    till.press("Google Drive…");
    till.see("Sign in to Google Drive");
    till.see("google.com/device");
    till.see("GQVQ-JKEC");
    till.see("text:/Sale OS sees only the files it puts there itself.*/");
    drive.there.decline();
    till.see("text:/It was not allowed on the phone.*/");
    till.press("Google Drive…");
    till.see("GQVQ-JKEC");
    drive.there.approve();
    till.see("text:/Backups go to Google Drive now.*/");
    till.see("Google Drive · nu…@example.com");
    till.see("text:/^Last copy .* one a day$/");
    assert_eq!(drive.there.files().len(), 2, "a backup and its description");
    till.see("text:/The last copy outside this till is from .*/");

    // The permission is taken back: the page says so, and the owner gives it again there.
    drive.there.revoke();
    till.press("Back up now");
    till.see("text:/It does not let Sale OS in any more.*/");
    till.press("role:button[Sign in again]");
    till.see("GQVQ-JKEC");
    drive.there.approve();
    till.until("the copy is there", |_| drive.there.files().len() == 4);
    till.until("nothing is asked any more", |t| {
        !t.texts().iter().any(|t| t.contains("does not let Sale OS in"))
    });

    drive.there.offline(true);
    till.press("Google Drive…");
    till.see("text:/There is no connection to it.*/");
}
