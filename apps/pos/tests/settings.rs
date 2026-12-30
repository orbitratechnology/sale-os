//! Settings: who sees what, that a change is kept, and settling what the cloud disagrees with.
mod support;

use pos_application::sync::{PushRecord, SyncStore};
use pos_domain::{Money, Timestamp};
use pos_local_db::SqliteStore;
use pos_runtime::api;
use pos_runtime::dto::{ProductFilterDto, ProductStatusDto, StaffDto};
use pos_sync::{EventResult, ResultStatus};
use support::{At, CASHIER_PIN, TestTill};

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
    till.fill("label:Rate (%)", "250");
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
    till.fill("label:IP address or name", "192.0.2.10");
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
    till.press("label:Set up Scale");
    till.settle();
    till.fill("label:Port", "/dev/ttyNONE");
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
    till.press("Resolve conflicts");
    till.press("role:dialog >> role:button[Resolve conflicts]");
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
    till.see("No conflicts");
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
