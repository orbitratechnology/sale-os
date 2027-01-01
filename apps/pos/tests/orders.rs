//! A restaurant's day on the till: tables, the kitchen, notes and extras, a bill that is split, and
//! takeaway; and a shop over the counter, which sees none of it.
mod support;

use pos_runtime::api;
use pos_runtime::api::device::DeviceInputDto;
use pos_runtime::dto::CartViewDto;
use std::io::Read;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use support::{At, TestTill, edited};

const TEA: &str = "4791234567891";

/// A printer on the network that keeps what it prints, one text for each ticket.
#[derive(Clone)]
struct Printer(Arc<Mutex<Vec<String>>>);

impl Printer {
    fn at(listener: TcpListener) -> Self {
        let paper = Arc::new(Mutex::new(Vec::new()));
        let kept = paper.clone();
        std::thread::spawn(move || {
            for line in listener.incoming() {
                let mut all = Vec::new();
                let _ = line.unwrap().read_to_end(&mut all);
                let text = String::from_utf8_lossy(&all).into_owned();
                // The till also only asks it how it is.
                if text.contains("Kitchen") {
                    kept.lock().unwrap().push(text);
                }
            }
        });
        Self(paper)
    }

    fn on(till: &TestTill, role: &str, name: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        connect(till, role, name, port);
        Self::at(listener)
    }

    /// The tickets since the last time.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn connect(till: &TestTill, role: &str, name: &str, port: u16) {
    let input = DeviceInputDto {
        device_id: None,
        kind: "receipt_printer".into(),
        role: Some(role.into()),
        name: name.into(),
        config: serde_json::json!({
            "connection": { "kind": "network", "host": "127.0.0.1", "port": port },
            "profileId": "generic-escpos-80mm-48",
            "kitchen": { "everythingElse": true },
        }),
        enabled: true,
        base_version: None,
    };
    till.run(api::device::device_save(&till.services, input)).unwrap();
}

fn set(till: &TestTill, key: &str, value: serde_json::Value) {
    till.run(async {
        let all = api::app::settings_get(&till.services).await.unwrap();
        let version = all.iter().find(|s| s.key == key).unwrap().version;
        api::app::settings_update(&till.services, key.into(), value, version)
            .await
            .unwrap();
    });
}

/// A restaurant with a printer in its kitchen. The till reads its settings when it is opened.
fn restaurant() -> (TestTill, Printer) {
    let till = TestTill::stocked(At::Till);
    set(&till, "business.kind", "restaurant".into());
    let kitchen = Printer::on(&till, "kitchen", "Kitchen");
    let mut till = till.reopened();
    till.see("Tables");
    till.settle();
    (till, kitchen)
}

fn parked(till: &TestTill) -> Vec<pos_runtime::api::sale::ParkedCartDto> {
    till.run(api::sale::cart_parked_list(&till.services)).unwrap()
}

fn lines(cart: &CartViewDto) -> Vec<(&str, String)> {
    cart.lines
        .iter()
        .map(|l| (l.name.as_str(), l.quantity.to_string()))
        .collect()
}

#[test]
fn a_table_orders_eats_and_pays() {
    let (mut till, kitchen) = restaurant();
    // Shift+F5, the table's number, Enter.
    till.keys(&["shift+f5"]);
    till.see("Free");
    till.settle();
    till.typed("4");
    till.keys(&["enter"]);
    till.see("Table 4");
    till.settle();
    till.scan(TEA);
    till.see("1 item");
    till.see("Send to the kitchen (1)");
    till.settle();
    till.keys(&["shift+f9"]);
    till.see("Table 4 is sent to the kitchen.");
    till.until("the ticket", |_| !kitchen.0.lock().unwrap().is_empty());
    let tickets = kitchen.take();
    assert_eq!(tickets.len(), 1);
    for part in ["Table 4", "Order 1", "1 Ceylon tea"] {
        assert!(tickets[0].contains(part), "{part}: {}", tickets[0]);
    }
    // The till is free for the next customer, whose items are not on table 4.
    assert!(till.cart().lines.is_empty());
    assert_eq!(parked(&till)[0].order.table.as_deref(), Some("4"));

    // They want another one.
    till.press("Tables · 1");
    till.see("role:button[/Table 4, 250.00/]");
    till.settle();
    till.press("role:button[/Table 4, 250.00/]");
    till.see("1 item");
    till.settle();
    till.scan(TEA);
    till.see("2 items");
    till.press("Send to the kitchen (1)");
    till.see("Table 4 is sent to the kitchen.");
    till.until("the second ticket", |_| !kitchen.0.lock().unwrap().is_empty());
    assert!(kitchen.take()[0].contains("1 Ceylon tea"));

    // And then the bill: with it on the table, Ctrl+P prints it and not the last receipt.
    till.press("Open again >> nth=1");
    till.see("2 items");
    till.settle();
    till.keys(&["mod+p"]);
    till.see("Table 4: the bill is printed.");
    till.settle();
    assert!(till.cart().lines.is_empty());
    till.press("Table 4: the bill is printed. >> Open again");
    till.see("Bill printed");
    till.settle();
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    assert!(parked(&till).is_empty());
    assert!(kitchen.take().is_empty(), "it was all cooked");
    let sale = till
        .run(api::sale::sales_list(
            &till.services,
            Default::default(),
            None,
            Some(10),
        ))
        .unwrap();
    assert_eq!(sale.rows.len(), 1);
}

#[test]
fn a_note_and_an_extra_go_with_the_item() {
    let (till, kitchen) = restaurant();
    // Rice cake are what goes on other items here.
    till.run(async {
        let extras =
            api::config::category_save(&till.services, None, "Extras".into(), None, None, None, None)
                .await
                .unwrap();
        let hit = api::sale::catalog_search(&till.services, "rice cake".into(), 1)
            .await
            .unwrap();
        let p = api::sale::product_get(&till.services, hit[0].product_id)
            .await
            .unwrap();
        let mut input = edited(&p);
        input.category_id = Some(extras.category_id);
        api::sale::product_update(&till.services, p.product_id, p.version, input)
            .await
            .unwrap();
        let id = serde_json::json!(extras.category_id);
        let all = api::app::settings_get(&till.services).await.unwrap();
        let version = all
            .iter()
            .find(|s| s.key == "orders.extras_category")
            .unwrap()
            .version;
        api::app::settings_update(&till.services, "orders.extras_category".into(), id, version)
            .await
            .unwrap();
    });
    let mut till = till.reopened();
    till.see("Tables");
    till.settle();
    till.scan(TEA);
    till.scan(TEA);
    till.see("2 items");
    till.settle();
    till.keys(&["mod+e"]);
    till.see("Extras");
    till.settle();
    till.press("role:dialog >> role:button[/Rice cake/]");
    till.until("the extra", |t| t.cart().lines.len() == 2);
    till.press("Less sugar");
    till.until("the note", |t| t.cart().lines[0].note.is_some());
    till.press("No ice");
    till.until("both notes", |t| {
        t.cart().lines[0].note.as_deref() == Some("Less sugar, No ice")
    });
    till.press("Done");
    till.settle();
    let cart = till.cart();
    assert_eq!(cart.lines[1].extra_of, Some(cart.lines[0].line_id));
    // One on each of the two, and it is no item of its own.
    assert_eq!(
        lines(&cart),
        [
            ("Ceylon tea 100 g", "2".to_owned()),
            ("Rice cake", "2".to_owned())
        ]
    );
    till.see("2 items");
    till.see("Less sugar, No ice");
    // One more tea has one more extra.
    till.press("role:group[/^Ceylon tea/] >> One more");
    till.until("one more of both", |t| {
        t.cart().lines.iter().all(|l| l.quantity.to_string() == "3")
    });
    till.settle();
    till.keys(&["shift+f9"]);
    till.see("Sent to the kitchen.");
    till.until("the ticket", |_| !kitchen.0.lock().unwrap().is_empty());
    let ticket = kitchen.take().remove(0);
    for part in ["Ceylon tea", "+ Rice cake", "> Less sugar, No ice"] {
        assert!(ticket.contains(part), "{part}: {ticket}");
    }
}

#[test]
fn a_bill_is_paid_in_two_parts() {
    let (mut till, _kitchen) = restaurant();
    till.scan(TEA);
    till.scan(TEA);
    till.scan("MUG");
    till.see("3 items");
    till.settle();
    // They ordered first and sat down then: the order goes onto the table.
    till.press("Table");
    till.see("Choose the table for this order.");
    till.settle();
    till.press("role:button[/Table 7, Free/]");
    till.see("Table 7");
    till.settle();
    // What a restaurant does often is one press away.
    till.press("Split the bill");
    till.see("0 of 2");
    till.settle();
    till.press("role:dialog >> role:group[/Ceylon tea/] >> One more");
    till.see("1 of 2");
    till.press("Pay this part");
    till.until("the part is on a bill of its own", |t| t.cart().lines.len() == 1);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.settle();
    till.keys(&["enter"]);
    let rest = parked(&till);
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].order.table.as_deref(), Some("7"));
    assert_eq!(rest[0].total.minor(), 25_000 + 120_000);
}

#[test]
fn a_kitchen_that_is_not_reached_is_said_and_told_later() {
    let till = TestTill::stocked(At::Till);
    set(&till, "business.kind", "cafe".into());
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    connect(&till, "kitchen", "Kitchen", port);
    let mut till = till.reopened();
    till.see("Tables");
    till.settle();
    till.scan(TEA);
    till.see("Send to the kitchen (1)");
    till.settle();
    till.press("Takeaway");
    till.settle();
    // The money first: the order is sent as it is paid.
    till.keys(&["f9"]);
    till.settle();
    till.keys(&["enter"]);
    till.see("Sale completed");
    till.see("Order number");
    till.see("text:/Kitchen: .*not connected/");
    till.settle();
    till.keys(&["enter"]);
    till.see("1 ticket has not reached the kitchen");
    // Somebody plugs it in.
    let kitchen = Printer::at(TcpListener::bind(("127.0.0.1", port)).unwrap());
    till.press("1 ticket has not reached the kitchen");
    till.see("Tickets the kitchen does not have");
    till.settle();
    till.press("role:dialog >> Print");
    till.until("nothing waits", |t| {
        t.run(api::orders::kitchen_waiting(&t.services))
            .unwrap()
            .waiting
            .is_empty()
    });
    till.until("the ticket", |_| !kitchen.0.lock().unwrap().is_empty());
    let tickets = kitchen.take();
    assert_eq!(tickets.len(), 1);
    assert!(tickets[0].contains("TAKEAWAY") && tickets[0].contains("Order 1"));
}

#[test]
fn a_kitchen_printer_is_set_up_and_tried() {
    let (mut till, _kitchen) = restaurant();
    till.app.press_key("mod+,").unwrap();
    till.press("Devices");
    till.see("Kitchen and bar");
    till.see("Everything else");
    till.settle();
    let bar = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = bar.local_addr().unwrap().port();
    let bar = Printer::at(bar);
    till.press("Add a kitchen printer");
    till.see("What it prints");
    till.settle();
    till.fill("Name", "Kitchen bar");
    till.press("It is not in the list");
    till.fill("The printer's address", "127.0.0.1");
    till.press("More options");
    till.fill("Port (nearly always 9100)", &port.to_string());
    till.press("Save printer");
    till.see("Saved. Orders print at Kitchen bar.");
    till.settle();
    till.press("role:group[Kitchen bar] >> Test print");
    till.see("Printed.");
    assert!(bar.take()[0].contains("DO NOT COOK"));
    let all = till.run(api::device::devices_list(&till.services)).unwrap();
    let mut roles: Vec<&str> = all.iter().map(|d| d.role.as_str()).collect();
    roles.sort_unstable();
    assert_eq!(roles, ["kitchen", "kitchen-2"]);
}

#[test]
fn a_shop_over_the_counter_sees_none_of_it() {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.scan(TEA);
    till.see("1 item");
    for what in ["Tables", "Takeaway", "Note, extras", "text:/Send to the kitchen/"] {
        assert!(!till.app.shows(what), "{what}");
    }
    till.keys(&["mod+e", "shift+f9"]);
    till.settle();
    assert!(!till.app.shows("role:dialog"));
    // Shift+F5 is the parked sales.
    till.keys(&["shift+f5"]);
    till.see("No carts are parked on this till.");
}
