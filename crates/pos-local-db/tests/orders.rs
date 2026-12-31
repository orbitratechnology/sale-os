//! Restaurants and cafes (POS-021 to POS-025, ADR-035) against the real store: what the kitchen
//! hears and when, tables, split bills, and that nobody pays for something twice.

mod common;

use pos_application::cart::{CartService, CartView};
use pos_application::catalog::CatalogService;
use pos_application::checkout::{CheckoutService, CompleteSale, CompletedSale};
use pos_application::config::ConfigService;
use pos_application::customer_display::CustomerDisplay;
use pos_application::devices::{
    DeviceConfigProblem, DeviceDriver, DeviceInput, DeviceService, PrinterHandle, SwitchablePrinter,
};
use pos_application::kitchen::{KitchenQueries, KitchenService};
use pos_application::records::{DeviceKind, PrintStatus};
use pos_application::scale::Scale;
use pos_application::settings::SettingsService;
use pos_device_ports::{DeviceError, DrawerPin, PrintFailure, PrintResult, ReceiptOutputPort};
use pos_domain::cart::AddVia;
use pos_domain::catalog::{ProductInput, ProductType, Unit, VariantInput};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::{CategoryId, DeviceId, ErrorCode, HasErrorCode, Money, Quantity, VariantId};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A printer that keeps what it is given, or says why not.
#[derive(Default)]
struct Paper {
    jobs: Mutex<Vec<String>>,
    trouble: Mutex<Option<PrintResult>>,
}

#[async_trait::async_trait]
impl ReceiptOutputPort for Paper {
    fn adapter(&self) -> &'static str {
        "test"
    }
    async fn submit(&self, _name: &str, bytes: &[u8]) -> PrintResult {
        if let Some(t) = &*self.trouble.lock().unwrap() {
            return t.clone();
        }
        // What is left of the job without its commands.
        let text: String = String::from_utf8_lossy(bytes)
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        self.jobs.lock().unwrap().push(text);
        PrintResult::Printed
    }
}

impl Paper {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.jobs.lock().unwrap())
    }
    fn says(&self, trouble: Option<PrintResult>) {
        *self.trouble.lock().unwrap() = trouble;
    }
}

#[derive(Default)]
struct Printers(Mutex<HashMap<String, Arc<Paper>>>);

impl Printers {
    fn at(&self, name: &str) -> Arc<Paper> {
        self.0.lock().unwrap().entry(name.to_owned()).or_default().clone()
    }
}

#[async_trait::async_trait]
impl DeviceDriver for Printers {
    fn validate(&self, _: DeviceKind, config: &Value) -> Result<Value, DeviceConfigProblem> {
        // It knows nothing of kitchens.
        let known = config
            .as_object()
            .is_some_and(|o| o.keys().all(|k| k == "printer"));
        if known {
            Ok(config.clone())
        } else {
            Err(DeviceConfigProblem {
                field: "printer".into(),
                message: "unknown setting".into(),
            })
        }
    }
    async fn open_printer(&self, config: &Value) -> Result<PrinterHandle, DeviceError> {
        Ok(PrinterHandle {
            printer: self.at(config["printer"].as_str().unwrap()),
            drawer: None,
            drawer_pin: DrawerPin::Pin2,
        })
    }
}

struct Cafe {
    shop: common::Shop,
    printers: Arc<Printers>,
    carts: Arc<CartService>,
    checkout: CheckoutService,
    kitchen: KitchenService,
    devices: DeviceService,
    settings: SettingsService,
    /// Kottu 850.00, in "Food"; an egg 100.00, in "Food"; tea 120.00, in "Hot drinks", which is in
    /// "Drinks"; a T-shirt 2,000.00, in none.
    kottu: VariantId,
    egg: VariantId,
    tea: VariantId,
    shirt: VariantId,
    food: CategoryId,
    drinks: CategoryId,
}

impl Cafe {
    async fn new() -> Self {
        let shop = common::shop().await;
        let a = Arc::new(shop.store.clone());
        let config = ConfigService {
            store: a.clone(),
            config: a.clone(),
        };
        let category = async |name: &str, parent| {
            config
                .save_category(&shop.owner, None, name, parent, Default::default(), None)
                .await
                .unwrap()
                .category_id
        };
        let food = category("Food", None).await;
        let drinks = category("Drinks", None).await;
        let hot = category("Hot drinks", Some(drinks)).await;
        let catalog = CatalogService {
            store: a.clone(),
            catalog: a.clone(),
        };
        let product = async |name: &str, category, minor| {
            let input = ProductInput {
                other_name: None,
                name: name.into(),
                description: None,
                category_id: category,
                product_type: ProductType::NonStock,
                unit: Unit::Ea,
                tax_category_id: shop.tax_category,
                quick_select: false,
                icon: None,
                colour: None,
                variants: vec![VariantInput::simple(Money::from_minor(minor))],
            };
            catalog.create(&shop.owner, input).await.unwrap().variants[0].id
        };
        let kottu = product("Kottu", Some(food), 85_000).await;
        let egg = product("Egg", Some(food), 10_000).await;
        let tea = product("Tea", Some(hot), 12_000).await;
        let shirt = product("T-shirt", None, 200_000).await;
        let printers = Arc::new(Printers::default());
        let main = Arc::new(SwitchablePrinter::new(PrinterHandle {
            printer: printers.at("counter"),
            drawer: None,
            drawer_pin: DrawerPin::Pin2,
        }));
        let carts = Arc::new(CartService::new(a.clone(), a.clone(), a.clone()).with_kitchen(a.clone()));
        let cafe = Self {
            checkout: CheckoutService {
                carts: carts.clone(),
                store: a.clone(),
                setup: a.clone(),
                stock: a.clone(),
                receipts: a.clone(),
            },
            carts,
            kitchen: KitchenService {
                store: a.clone(),
                kitchen: a.clone(),
                driver: printers.clone(),
                main: main.clone(),
                timeout: Duration::from_secs(5),
                open: Mutex::default(),
                printing: tokio::sync::Mutex::default(),
            },
            devices: DeviceService {
                store: a.clone(),
                devices: a.clone(),
                driver: printers.clone(),
                printer: main,
                display: Arc::new(CustomerDisplay::default()),
                scale: Arc::new(Scale::default()),
            },
            settings: SettingsService {
                store: a.clone(),
                settings: a,
            },
            shop,
            printers,
            kottu,
            egg,
            tea,
            shirt,
            food,
            drinks,
        };
        cafe.set("business.kind", json!("restaurant")).await;
        cafe
    }

    async fn set(&self, key: &str, value: Value) {
        let now = self.settings.list(&self.shop.owner).await.unwrap();
        let version = now.iter().find(|s| s.def.key == key).unwrap().version;
        self.settings
            .update(&self.shop.owner, key, value, version)
            .await
            .unwrap();
    }

    async fn printer(&self, role: &str, name: &str, route: Value) -> DeviceId {
        let input = DeviceInput {
            device_id: None,
            kind: DeviceKind::ReceiptPrinter,
            role: role.into(),
            name: name.into(),
            config: json!({ "printer": name.to_lowercase(), "kitchen": route }),
            enabled: true,
            base_version: None,
        };
        self.devices
            .save(&self.shop.owner, input)
            .await
            .unwrap()
            .device_id
    }

    /// The kitchen takes food, the bar takes drinks.
    async fn with_printers() -> Self {
        let cafe = Self::new().await;
        let food = json!({ "categories": [cafe.food] });
        let drinks = json!({ "categories": [cafe.drinks] });
        cafe.printer("kitchen", "Stove", food).await;
        cafe.shop.clock.advance_ms(1_000);
        cafe.printer("kitchen-2", "Bar", drinks).await;
        cafe
    }

    async fn add(&self, variant: VariantId, n: i64) -> CartView {
        let q = Some(Quantity::from_milli(n * 1000));
        self.carts
            .add_variant(&self.shop.owner, variant, q, AddVia::Search)
            .await
            .unwrap()
            .0
    }

    async fn send(&self) -> CartView {
        let now = self.carts.current(&self.shop.owner).await.unwrap();
        let view = self
            .carts
            .send_order(&self.shop.owner, now.cart.revision, false)
            .await
            .unwrap();
        self.kitchen.print_waiting(&self.shop.owner, false).await.unwrap();
        view
    }

    async fn pay(&self) -> CompletedSale {
        let v = self.carts.current(&self.shop.owner).await.unwrap();
        self.checkout
            .complete_sale(
                &self.shop.owner,
                CompleteSale {
                    cart_id: v.cart.id,
                    revision: v.cart.revision,
                    tenders: vec![TenderInput {
                        kind: TenderKind::Cash,
                        amount: v.priced.total,
                        external_reference: None,
                    }],
                },
            )
            .await
            .unwrap()
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.shop.store.db().readers())
            .await
            .unwrap()
    }

    fn stove(&self) -> Vec<String> {
        self.printers.at("stove").take()
    }
    fn bar(&self) -> Vec<String> {
        self.printers.at("bar").take()
    }
}

#[tokio::test]
async fn the_kitchen_hears_what_is_new_and_the_bar_its_own() {
    let c = Cafe::with_printers().await;
    c.carts.open_table(&c.shop.owner, "4").await.unwrap();
    c.add(c.kottu, 2).await;
    c.add(c.tea, 1).await;
    // Nobody makes a T-shirt.
    let v = c.add(c.shirt, 1).await;
    assert_eq!(v.cart.unsent().len(), 3);
    let v = c.send().await;
    assert!(v.cart.unsent().is_empty());
    assert_eq!(v.cart.order.number, Some(1));
    let (stove, bar) = (c.stove(), c.bar());
    assert_eq!((stove.len(), bar.len()), (1, 1));
    for part in ["Stove", "Table 4", "Order 1", "2 Kottu", "PRACTICE"] {
        assert!(stove[0].contains(part), "{part}: {}", stove[0]);
    }
    // "Hot drinks" is among the "Drinks".
    assert!(bar[0].contains("1 Tea") && !bar[0].contains("Kottu"));

    // One more, and only that prints. Sending twice prints nothing.
    c.add(c.kottu, 1).await;
    let v = c.send().await;
    let v2 = c.send().await;
    assert_eq!(v2.cart.revision, v.cart.revision);
    assert_eq!(v2.cart.order.number, Some(1));
    let stove = c.stove();
    assert_eq!(stove.len(), 1);
    assert!(
        stove[0].contains("1 Kottu") && !stove[0].contains("CANCELLED"),
        "{}",
        stove[0]
    );
    assert!(c.bar().is_empty());

    // The tea is taken off: the bar stops, and the audit log knows.
    let tea = v2
        .cart
        .lines
        .iter()
        .find(|l| l.variant.variant_id == c.tea)
        .unwrap();
    c.carts.remove_line(&c.shop.owner, tea.id).await.unwrap();
    c.send().await;
    assert!(c.stove().is_empty());
    let bar = c.bar();
    assert!(
        bar[0].contains("CANCELLED") && bar[0].contains("1 Tea"),
        "{}",
        bar[0]
    );
    let said: String =
        sqlx::query_scalar("SELECT metadata_json FROM audit_events WHERE action = 'kitchen.cancelled'")
            .fetch_one(c.shop.store.db().readers())
            .await
            .unwrap();
    assert!(said.contains("1 Tea"), "{said}");

    // The whole order again, because a ticket fell into the fryer.
    let now = c.carts.current(&c.shop.owner).await.unwrap();
    c.carts
        .send_order(&c.shop.owner, now.cart.revision, true)
        .await
        .unwrap();
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    let stove = c.stove();
    assert!(
        stove[0].contains("SENT AGAIN") && stove[0].contains("3 Kottu"),
        "{}",
        stove[0]
    );
}

#[tokio::test]
async fn a_ticket_waits_for_its_printer_and_holds_up_nobody() {
    let c = Cafe::with_printers().await;
    let stove = c.printers.at("stove");
    stove.says(Some(PrintResult::Failed(PrintFailure::PaperOut)));
    c.add(c.kottu, 1).await;
    c.add(c.tea, 1).await;
    c.send().await;
    assert_eq!(c.bar().len(), 1, "the bar goes on");
    c.add(c.kottu, 1).await;
    c.send().await;
    let waiting = c.kitchen.waiting(&c.shop.owner).await.unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|t| t.content.station == "Stove"));
    assert_eq!(waiting[0].last_error_code.as_deref(), Some("paper_out"));

    // There is paper again: both print, in the order they were sent, once.
    stove.says(None);
    let done = c.kitchen.print_waiting(&c.shop.owner, true).await.unwrap();
    assert_eq!((done.printed, done.trouble.len()), (2, 0));
    let done = c.kitchen.print_waiting(&c.shop.owner, true).await.unwrap();
    assert_eq!(done.printed, 0);
    assert_eq!(stove.take().len(), 2);

    // Nobody knows whether this one printed: the till does not print it again by itself.
    stove.says(Some(PrintResult::Uncertain("cable out".into())));
    c.add(c.kottu, 1).await;
    c.send().await;
    stove.says(None);
    c.kitchen.print_waiting(&c.shop.owner, true).await.unwrap();
    assert!(stove.take().is_empty());
    let waiting = c.kitchen.waiting(&c.shop.owner).await.unwrap();
    assert_eq!(waiting[0].status, PrintStatus::Unknown);
    let t = c
        .kitchen
        .settle(&c.shop.owner, waiting[0].ticket_id, false)
        .await
        .unwrap();
    assert_eq!(t.status, PrintStatus::Completed);
    assert_eq!(stove.take().len(), 1);

    // An old one does not print by itself in the middle of another meal, and can be let go.
    stove.says(Some(PrintResult::Failed(PrintFailure::Disconnected)));
    c.add(c.kottu, 1).await;
    c.send().await;
    stove.says(None);
    c.shop.clock.advance_ms(45 * 60_000);
    let done = c.kitchen.print_waiting(&c.shop.owner, true).await.unwrap();
    assert_eq!(done.printed, 0);
    let waiting = c.kitchen.waiting(&c.shop.owner).await.unwrap();
    c.kitchen
        .settle(&c.shop.owner, waiting[0].ticket_id, true)
        .await
        .unwrap();
    assert!(c.kitchen.waiting(&c.shop.owner).await.unwrap().is_empty());
    assert!(stove.take().is_empty());
}

#[tokio::test]
async fn a_cafe_takes_the_money_first() {
    let c = Cafe::with_printers().await;
    c.add(c.tea, 2).await;
    let v = c.carts.set_takeaway(&c.shop.owner, true).await.unwrap();
    assert!(v.cart.no_service_charge);
    let sale = c.pay().await.sale;
    let order = sale.order.clone().unwrap();
    assert_eq!((order.number, order.takeaway), (Some(1), true));
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    let bar = c.bar();
    assert!(bar[0].contains("TAKEAWAY") && bar[0].contains("Order 1") && bar[0].contains("2 Tea"));
    let receipt: String = sqlx::query_scalar("SELECT document_json FROM receipts")
        .fetch_one(c.shop.store.db().readers())
        .await
        .unwrap();
    let receipt = serde_json::from_str::<pos_receipts::ReceiptDocument>(&receipt).unwrap();
    let text = pos_receipts::text::to_plain_text(&pos_receipts::text::render(&receipt, 48));
    assert!(text.contains("Order 1") && text.contains("Takeaway"), "{text}");
    let kept = c
        .count("SELECT count(*) FROM sales WHERE order_no = 1 AND takeaway = 1 AND table_name IS NULL")
        .await;
    assert_eq!(kept, 1);

    // The next customer gets the next number, and tomorrow starts at 1 again.
    c.add(c.tea, 1).await;
    assert_eq!(c.pay().await.sale.order.unwrap().number, Some(2));
    c.shop.clock.advance_ms(24 * 60 * 60_000);
    c.add(c.tea, 1).await;
    assert_eq!(c.pay().await.sale.order.unwrap().number, Some(1));

    // Sent before it is paid: paying says nothing again.
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    c.bar();
    c.add(c.tea, 1).await;
    c.send().await;
    assert_eq!(c.bar().len(), 1);
    c.pay().await;
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    assert!(c.bar().is_empty());

    // By hand only: nothing goes when the bill is paid, unless the kitchen has part of it already.
    c.set("orders.send_when_paid", json!(false)).await;
    c.add(c.tea, 1).await;
    c.pay().await;
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    assert!(c.bar().is_empty());
    c.add(c.tea, 1).await;
    c.send().await;
    c.add(c.tea, 1).await;
    c.pay().await;
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    assert_eq!(c.bar().len(), 2);
}

#[tokio::test]
async fn a_shop_over_the_counter_has_none_of_it() {
    let c = Cafe::with_printers().await;
    c.set("business.kind", json!("grocery")).await;
    c.add(c.tea, 1).await;
    let sale = c.pay().await.sale;
    assert_eq!(sale.order, None);
    let payload: String =
        sqlx::query_scalar("SELECT payload_json FROM outbox_events WHERE event_type = 'sale.completed'")
            .fetch_one(c.shop.store.db().readers())
            .await
            .unwrap();
    for word in ["\"order\"", "\"note\"", "extraOf"] {
        assert!(!payload.contains(word), "{payload}");
    }
    assert_eq!(c.count("SELECT count(*) FROM kitchen_tickets").await, 0);
    assert_eq!(c.count("SELECT count(*) FROM order_numbers").await, 0);
    let p = c.settings.preferences(&c.shop.owner).await.unwrap();
    assert!(!p.orders);
    c.set("orders.mode", json!("on")).await;
    let p = c.settings.preferences(&c.shop.owner).await.unwrap();
    assert!(p.orders && p.tables.len() == 10);
}

#[tokio::test]
async fn notes_and_extras_are_kept_with_the_item() {
    let c = Cafe::with_printers().await;
    let v = c.add(c.kottu, 2).await;
    let kottu = v.cart.lines[0].id;
    c.carts
        .set_note(&c.shop.owner, kottu, "  no   onion ")
        .await
        .unwrap();
    c.carts.add_extra(&c.shop.owner, kottu, c.egg).await.unwrap();
    // Read back from the store.
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    assert_eq!(v.cart.lines[0].note.as_deref(), Some("no onion"));
    assert_eq!(v.cart.lines[1].extra_of, Some(kottu));
    assert_eq!(v.cart.lines[1].quantity.milli(), 2000);
    assert_eq!(v.priced.total, Money::from_minor(2 * 95_000));
    // Another kottu, without anything, is another line.
    let v = c.add(c.kottu, 1).await;
    assert_eq!(v.cart.lines.len(), 3);
    c.send().await;
    let stove = c.stove();
    for part in ["2 Kottu", "+ Egg", "> no onion", "1 Kottu"] {
        assert!(stove[0].contains(part), "{part}: {}", stove[0]);
    }
    let sale = c.pay().await.sale;
    assert_eq!(sale.lines[0].note.as_deref(), Some("no onion"));
    assert_eq!(sale.lines[1].extra_of, Some(sale.lines[0].id));
    let kept = c
        .count(
            "SELECT count(*) FROM sale_lines e JOIN sale_lines i ON i.sale_line_id = e.extra_of
              WHERE i.note = 'no onion' AND e.name_snapshot = 'Egg'",
        )
        .await;
    assert_eq!(kept, 1);
}

#[tokio::test]
async fn tables_are_kept_moved_and_called_off() {
    let c = Cafe::with_printers().await;
    c.carts.open_table(&c.shop.owner, "1").await.unwrap();
    c.add(c.kottu, 1).await;
    c.send().await;
    // Another table: the first is parked as it is. An empty order leaves nothing behind.
    c.carts.open_table(&c.shop.owner, "2").await.unwrap();
    c.carts.open_table(&c.shop.owner, " 3 ").await.unwrap();
    c.add(c.tea, 1).await;
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    assert_eq!(v.cart.order.table.as_deref(), Some("3"));
    let parked = c.carts.parked(&c.shop.owner).await.unwrap();
    assert_eq!(parked.len(), 1);
    assert_eq!(parked[0].order.table.as_deref(), Some("1"));
    assert!(parked[0].unsent.is_empty());

    // They sit down elsewhere. The kitchen has their ticket; nothing is cooked again.
    c.stove();
    c.carts.resume(&c.shop.owner, parked[0].cart_id).await.unwrap();
    let v = c.carts.set_table(&c.shop.owner, "7").await.unwrap();
    assert!(v.cart.unsent().is_empty());
    c.add(c.kottu, 1).await;
    c.send().await;
    assert!(c.stove()[0].contains("Table 7"));

    // They leave: the kitchen stops.
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    c.carts
        .void(&c.shop.owner, v.cart.revision, "left")
        .await
        .unwrap();
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    let stove = c.stove();
    assert!(
        stove[0].contains("CANCELLED") && stove[0].contains("2 Kottu"),
        "{}",
        stove[0]
    );

    // So does the bar for a table that is discarded while it is parked.
    let parked = c.carts.parked(&c.shop.owner).await.unwrap();
    c.carts.resume(&c.shop.owner, parked[0].cart_id).await.unwrap();
    c.send().await;
    c.bar();
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    c.carts.park(&c.shop.owner, v.cart.revision, None).await.unwrap();
    c.carts
        .discard_parked(&c.shop.owner, v.cart.id, "left")
        .await
        .unwrap();
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    assert!(c.bar()[0].contains("CANCELLED"));
}

#[tokio::test]
async fn a_full_house_is_more_than_twenty_tables() {
    let c = Cafe::new().await;
    for n in 0..30 {
        c.carts.open_table(&c.shop.owner, &n.to_string()).await.unwrap();
        c.add(c.tea, 1).await;
    }
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    c.carts.park(&c.shop.owner, v.cart.revision, None).await.unwrap();
    assert_eq!(c.carts.parked(&c.shop.owner).await.unwrap().len(), 30);
    // And there is still room for somebody at the counter who forgot their purse.
    c.add(c.shirt, 1).await;
    let v = c.carts.current(&c.shop.owner).await.unwrap();
    c.carts.park(&c.shop.owner, v.cart.revision, None).await.unwrap();
}

#[tokio::test]
async fn a_bill_split_in_two_adds_up_and_is_cooked_once() {
    let c = Cafe::with_printers().await;
    c.carts.open_table(&c.shop.owner, "5").await.unwrap();
    c.add(c.kottu, 3).await;
    let whole = c.add(c.tea, 2).await;
    let whole = {
        c.send().await;
        c.stove();
        c.bar();
        let now = c.carts.current(&c.shop.owner).await.unwrap();
        assert_eq!(now.priced.total, whole.priced.total);
        now
    };
    let (kottu, tea) = (whole.cart.lines[0].id, whole.cart.lines[1].id);
    let one = Quantity::from_milli(1000);
    let own = c
        .carts
        .split(&c.shop.owner, whole.cart.revision, &[(kottu, one), (tea, one)])
        .await
        .unwrap();
    assert_eq!(own.priced.total, Money::from_minor(97_000));
    assert_eq!(own.cart.order.table.as_deref(), Some("5"));
    let paid = c.pay().await.sale.total;
    let parked = c.carts.parked(&c.shop.owner).await.unwrap();
    assert_eq!(parked.len(), 1);
    assert_eq!(parked[0].order.table.as_deref(), Some("5"));
    c.carts.resume(&c.shop.owner, parked[0].cart_id).await.unwrap();
    let rest = c.pay().await.sale;
    assert_eq!(paid.minor() + rest.total.minor(), whole.priced.total.minor());
    assert_eq!(rest.order.unwrap().table.as_deref(), Some("5"));
    c.kitchen.print_waiting(&c.shop.owner, false).await.unwrap();
    assert!(
        c.stove().is_empty() && c.bar().is_empty(),
        "everything was cooked before"
    );
    assert_eq!(
        c.count("SELECT count(*) FROM audit_events WHERE action = 'cart.split'")
            .await,
        1
    );
    // The bill the cashier saw was another one: nothing is split.
    let e = c
        .carts
        .split(&c.shop.owner, whole.cart.revision, &[(kottu, one)])
        .await
        .unwrap_err();
    assert_eq!(e.error_code(), ErrorCode::CartRevisionMismatch);
}

#[tokio::test]
async fn the_guests_see_the_bill_first() {
    let c = Cafe::new().await;
    c.carts.open_table(&c.shop.owner, "2").await.unwrap();
    let v = c.add(c.kottu, 1).await;
    let (bill, v) = c
        .checkout
        .bill(&c.shop.owner, v.cart.id, v.cart.revision)
        .await
        .unwrap();
    let text = pos_receipts::text::to_plain_text(&pos_receipts::text::render(&bill, 32));
    assert!(text.contains("BILL") && text.contains("Not a receipt") && text.contains("Table 2"));
    assert!(
        text.contains("850.00") && !text.contains("Card") && !text.contains("R01-"),
        "{text}"
    );
    assert_eq!(v.cart.order.bill, Some(v.priced.total));
    // Nothing was sold and no number was used up.
    assert_eq!(c.count("SELECT count(*) FROM sales").await, 0);
    assert_eq!(c.count("SELECT count(*) FROM receipts").await, 0);
    let v = c.add(c.tea, 1).await;
    assert_ne!(
        v.cart.order.bill,
        Some(v.priced.total),
        "that bill is an old one now"
    );
    let sale = c.pay().await;
    assert!(sale.receipt_number.ends_with("000001"), "{}", sale.receipt_number);
}

#[tokio::test]
async fn a_printer_keeps_its_part_beside_its_connection() {
    let c = Cafe::new().await;
    let save = async |role: &str, config: Value| {
        c.devices
            .save(
                &c.shop.owner,
                DeviceInput {
                    device_id: None,
                    kind: DeviceKind::ReceiptPrinter,
                    role: role.into(),
                    name: "Printer".into(),
                    config,
                    enabled: true,
                    base_version: None,
                },
            )
            .await
    };
    // A second printer that prints nothing is a mistake; so is a part nobody understands.
    assert!(save("kitchen", json!({ "printer": "a" })).await.is_err());
    let odd = json!({ "printer": "a", "kitchen": { "everythingElse": true, "cook": 1 } });
    assert!(save("kitchen", odd).await.is_err());
    // A small cafe has one printer for everything: receipts and tickets.
    let one = json!({ "printer": "counter", "kitchen": { "everythingElse": true, "names": "both" } });
    save("main", one).await.unwrap();
    let register = c.shop.owner.register.register_id;
    let stations = c.shop.store.stations(register).await.unwrap();
    assert!(stations[0].main && stations[0].route.everything_else);
    c.add(c.shirt, 1).await;
    c.send().await;
    assert!(c.printers.at("counter").take()[0].contains("1 T-shirt"));
}
