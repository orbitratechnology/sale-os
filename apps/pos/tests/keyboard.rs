//! Getting around with the keyboard alone: Tab from group to group, the arrows inside one, Enter.

mod support;

use pos_runtime::api;
use pos_runtime::dto::NewStaffInput;
use support::{At, CASHIER_PIN, TestTill};

#[test]
fn the_people_at_the_sign_in_are_chosen_with_the_arrows() {
    let mut till = TestTill::start(At::SignIn);
    till.see("Kamala");
    till.see("Nuwan");
    till.settle();
    // The first has the keyboard, and the arrows stop at the last.
    till.keys(&["down", "down", "down"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("role:group[PIN for Kamala]");
    till.settle();
    till.press("Not Kamala?");
    till.see("Who is signing in?");
    till.settle();
    till.keys(&["down", "up"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("role:group[PIN for Nuwan]");
}

#[test]
fn the_items_are_reached_and_picked_without_a_mouse() {
    let mut till = TestTill::stocked(At::Till);
    till.more_goods(12);
    till.keys(&["f6", "escape"]);
    till.see("Scan the first item");
    till.settle();
    // The rail, the search field, the two buttons beside it, the shelves, the items.
    till.keys(&["tab", "tab", "tab", "tab", "tab"]);
    // The shelves: the quick items, then all.
    till.keys(&["right", "enter"]);
    till.settle();
    till.keys(&["tab", "right", "down", "enter"]);
    till.until("an item", |t| t.cart().lines.len() == 1);
    let first = till.cart().lines[0].name.clone();
    // The arrows are the tiles' while someone is among them, and Enter adds one more of it.
    till.keys(&["enter"]);
    till.until("one more", |t| t.cart().lines[0].quantity.milli() == 2000);
    till.keys(&["left", "enter"]);
    till.until("the one beside it", |t| t.cart().lines.len() == 2);
    assert_ne!(till.cart().lines[1].name, first);
}

#[test]
fn the_settings_are_walked_through_with_the_arrows() {
    let mut till = TestTill::stocked(At::Till);
    till.run(api::app::staff_create(
        &till.services,
        NewStaffInput {
            display_name: "Kamala".into(),
            role: pos_domain::access::Role::Cashier,
            pin: CASHIER_PIN.into(),
        },
    ))
    .unwrap();
    till.keys(&["mod+,"]);
    till.see("role:header[Business]");
    till.settle();
    till.keys(&["tab", "tab", "down", "down", "enter"]);
    till.see("role:header[Staff]");
    till.see("Kamala");
    till.keys(&["end", "enter"]);
    till.see("role:header[About]");
    till.keys(&["home", "enter"]);
    till.see("role:header[Business]");
}
