//! The owner's back office as a web page, on a cloud that answers from memory.
#![allow(clippy::disallowed_types)] // Layout is measured in floating point.

use nsh_core::platform::Locale;
use nsh_core::prelude::{HttpRequest, Size, px};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SHOP: &str = "018f0000-0000-7000-8000-000000000001";
const OTHER: &str = "018f0000-0000-7000-8000-000000000002";
const FRONT: &str = "018f0000-0000-7000-8000-000000000011";
const PASSWORD: &str = "correct horse battery";

struct Cloud {
    shops: Vec<Value>,
    products: usize,
    below_zero: Vec<Value>,
    revoked: bool,
    /// Answers 401 to everything but signing in.
    expired: bool,
    down: bool,
}

impl Default for Cloud {
    fn default() -> Self {
        Self {
            shops: vec![shop(SHOP, "Harbour Café")],
            products: 60,
            below_zero: Vec::new(),
            revoked: false,
            expired: false,
            down: false,
        }
    }
}

fn shop(id: &str, name: &str) -> Value {
    json!({"businessId": id, "name": name, "countryCode": "LK", "timezone": "Asia/Colombo",
        "currencyCode": "LKR", "currencyExponent": 2, "pricesIncludeTax": true, "version": 1,
        "status": "active"})
}

fn query<'a>(url: &'a str, name: &str) -> &'a str {
    url.split(['?', '&'])
        .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_default()
}

fn row(key: &str, label: &str, sales: i64, gross: i64, refunds: i64) -> Value {
    json!({"key": key, "label": label, "salesCount": sales, "grossMinor": gross, "taxMinor": 0,
        "discountMinor": 0, "returnsCount": i64::from(refunds > 0), "refundsMinor": refunds,
        "netMinor": gross - refunds})
}

impl Cloud {
    fn answer(&mut self, r: &HttpRequest) -> (u16, Value) {
        let path = r
            .url
            .strip_prefix("https://office.example.com")
            .expect("its own origin");
        let body: Value = match &r.body {
            nsh_engine::HttpBody::Bytes(b) => serde_json::from_slice(b).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let refused = |status: u16, code: &str| (status, json!({"code": code}));
        let route = path.split('?').next().unwrap_or_default();
        match (r.method.as_str(), route) {
            ("POST", "/v1/auth/login") => {
                return if body["password"] == PASSWORD {
                    self.expired = false;
                    (200, json!({"userAccessToken": "token", "expiresIn": 900}))
                } else {
                    refused(401, "AUTH_CREDENTIALS_INVALID")
                };
            }
            ("POST", "/v1/auth/signup") => {
                return if body["email"] == "taken@example.com" {
                    refused(409, "AUTH_EMAIL_TAKEN")
                } else {
                    (201, json!({"accountId": OTHER}))
                };
            }
            _ => {}
        }
        let token = r
            .headers
            .iter()
            .any(|(n, v)| n == "authorization" && v == "Bearer token");
        assert!(token, "{path} without the token");
        if self.expired {
            return refused(401, "AUTH_REQUIRED");
        }
        match (r.method.as_str(), route) {
            ("GET", "/v1/businesses") => (200, json!(self.shops)),
            ("GET", "/v1/devices") => (
                200,
                json!([{"deviceId": FRONT, "businessId": SHOP, "registerId": FRONT, "registerCode": "R01",
                    "registerName": "Front", "appVersion": "0.1.0", "osInfo": "windows",
                    "status": if self.revoked { "revoked" } else { "active" },
                    "registeredAt": "2026-11-01T08:00:00Z", "lastSeenAt": "2026-11-02T08:00:00Z",
                    "revokedAt": self.revoked.then_some("2026-11-03T08:00:00Z")}]),
            ),
            ("POST", p) if p.ends_with("/revoke") => {
                assert!(p.contains(FRONT));
                self.revoked = true;
                (204, Value::Null)
            }
            ("GET", "/v1/reports/sales") => {
                let to = query(path, "to");
                let rows = match query(path, "groupBy") {
                    "register" => json!([row(FRONT, "R01", 3, 450_050, 50_050)]),
                    "tender" => json!([row("cash", "cash", 3, 450_050, 50_050)]),
                    _ if query(path, "businessId") == OTHER => json!([]),
                    _ => json!([row(to, to, 3, 450_050, 50_050)]),
                };
                let report = json!({"groupBy": query(path, "groupBy"), "from": query(path, "from"), "to": to,
                    "currencyCode": "LKR", "currencyExponent": 2, "rows": rows,
                    "asOf": "2026-11-02T08:00:00Z",
                    "completeness": {"registers": [{"registerId": FRONT, "code": "R01", "name": "Front",
                        "pendingKnown": true, "current": false}]}});
                (200, report)
            }
            ("GET", "/v1/catalog/products") => {
                let q = query(path, "query").to_lowercase();
                let page: usize = query(path, "page").parse().unwrap();
                let all: Vec<_> = (1..=self.products)
                    .map(|n| format!("Item {n:03}"))
                    .filter(|name| name.to_lowercase().replace(' ', "%20").contains(&q))
                    .collect();
                let items: Vec<_> = all
                    .iter()
                    .skip((page - 1) * 50)
                    .take(50)
                    .map(|name| {
                        json!({"productId": SHOP, "version": 1, "product": {"id": SHOP, "name": name,
                            "archived": false, "variants": [
                                {"sku": "A", "price": 25_000}, {"sku": "B", "price": 30_000}]}})
                    })
                    .collect();
                (
                    200,
                    json!({"items": items, "page": page, "pageSize": 50, "total": all.len()}),
                )
            }
            ("GET", "/v1/stock/below-zero") => {
                assert_eq!(query(path, "businessId"), SHOP);
                (200, json!({"items": self.below_zero}))
            }
            ("POST", p) if p.ends_with("/deletion") => {
                let b = &mut self.shops[0];
                assert_eq!(body["confirmName"], b["name"]);
                b["status"] = json!("deleted");
                b["deletionDueAt"] = json!("2027-01-26T08:00:00Z");
                (
                    202,
                    json!({"businessId": SHOP, "deletionDueAt": "2027-01-26T08:00:00Z"}),
                )
            }
            ("DELETE", p) if p.ends_with("/deletion") => {
                self.shops[0] = shop(SHOP, "Harbour Café");
                (204, Value::Null)
            }
            other => panic!("the back office asked for {other:?}"),
        }
    }
}

struct Site {
    app: Headless,
    cloud: Arc<Mutex<Cloud>>,
    kept: Arc<MemoryStorage>,
}

impl Site {
    fn at(path: &str, cloud: Cloud, width: f32) -> Self {
        Self::speaking("en", path, cloud, width)
    }

    fn speaking(tag: &str, path: &str, cloud: Cloud, width: f32) -> Self {
        let cloud = Arc::new(Mutex::new(cloud));
        let asked = cloud.clone();
        let handler = Arc::new(move |r: HttpRequest, reply: StubReply| {
            let mut cloud = asked.lock().unwrap();
            let mut response = StubResponse::default();
            if cloud.down {
                response.error = Some("offline".into());
            } else {
                let (status, body) = cloud.answer(&r);
                response.status = status;
                response.body = if body.is_null() {
                    Vec::new()
                } else {
                    body.to_string().into_bytes()
                };
            }
            reply.send(response);
        });
        let routes =
            ["GET *", "POST *", "DELETE *"].map(|k| (k.to_owned(), StubRoute::Handler(handler.clone())));
        let root = nsh_core::element::Root::of::<pos_app::office::Office>();
        let mut config = EngineConfig::new(pos_app::dress(root));
        let kept = MemoryStorage::new([]);
        config.storage = Some(kept.clone());
        config.network = Some(Arc::new(StubNetwork::new(routes)));
        let locale = Locale::parse(tag).unwrap();
        config.environment.locale = locale;
        config.environment.locale_settings.languages = nsh_core::platform::Languages::parse([tag]).unwrap();
        config.viewport = Size {
            width: px(width),
            height: px(800.0),
        };
        let mut app = Headless::start_at_page(config, &format!("https://office.example.com{path}")).unwrap();
        app.first_render().unwrap();
        Self { app, cloud, kept }
    }

    fn signed_in(path: &str, cloud: Cloud, width: f32) -> Self {
        let mut site = Self::at(path, cloud, width);
        site.enter("owner@example.com", PASSWORD, "Sign in");
        site.see("text:Sales");
        site.settle();
        site
    }

    fn enter(&mut self, email: &str, password: &str, button: &str) {
        self.see("label:Email");
        self.app.clear("label:Email").unwrap();
        self.app.type_text("label:Email", email).unwrap();
        self.app.type_text("label:Password", password).unwrap();
        self.press(&format!("role:button[{button}]"));
    }

    fn settle(&mut self) {
        self.app.wait(Duration::from_millis(400)).unwrap();
    }

    fn see(&mut self, what: &str) {
        if let Err(e) = self.app.wait_for(what) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    fn press(&mut self, what: &str) {
        if let Err(e) = self.app.press(what) {
            panic!("{e}\non screen: {:#?}", self.app.screen().texts());
        }
    }

    fn says(&self, text: &str) -> bool {
        self.app.screen().texts().iter().any(|t| t.contains(text))
    }

    fn address(&mut self) -> String {
        self.app.browser().url().unwrap().to_owned()
    }
}

#[test]
fn a_wrong_password_says_so_and_nothing_is_kept_in_the_browser() {
    let mut site = Site::at("/", Cloud::default(), 1280.0);
    site.enter("owner@example.com", "wrong password", "Sign in");
    site.see("text:/That email or password is not right/");
    site.enter("owner@example.com", PASSWORD, "Sign in");
    site.see("text:Harbour Café");
    let kept = format!("{:?}", site.kept);
    assert!(!kept.contains("token") && !kept.contains("owner@") && !kept.contains(PASSWORD));
}

#[test]
fn a_new_owner_makes_an_account_and_is_told_how_to_link_a_till() {
    let cloud = Cloud {
        shops: Vec::new(),
        ..Cloud::default()
    };
    let mut site = Site::at("/", cloud, 1280.0);
    site.press("role:button[New here? Create an account]");
    site.enter("new@example.com", "short", "Create an account");
    site.see("text:At least 10 characters.");
    site.enter("taken@example.com", PASSWORD, "Create an account");
    site.see("text:/already an account with that email/");
    site.enter("new@example.com", PASSWORD, "Create an account");
    site.see("text:No business yet");
}

#[test]
fn sales_are_shown_with_how_complete_they_are() {
    let mut site = Site::signed_in("/", Cloud::default(), 1280.0);
    // 4,500.50 sold in three sales, 500.50 given back.
    site.see("text:4,000.00");
    for text in [
        "1,500.17",
        "−500.50",
        "1 register has unsynced data",
        "Net sales by day",
    ] {
        assert!(site.says(text), "{text} in {:#?}", site.app.screen().texts());
    }
    site.press("text:By register");
    site.see("text:R01");
    site.press("text:By payment");
    site.see("text:Cash");
}

#[test]
fn a_report_that_fails_shows_no_old_figures() {
    let mut site = Site::signed_in("/", Cloud::default(), 1280.0);
    site.see("text:4,000.00");
    site.cloud.lock().unwrap().down = true;
    site.press("text:By register");
    site.see("text:/The cloud could not be reached/");
    assert!(!site.says("R01 ("));
    site.cloud.lock().unwrap().down = false;
    site.press("role:button[Try again]");
    site.settle();
    assert!(!site.says("could not be reached"));
}

#[test]
fn products_are_searched_and_read_page_by_page() {
    let mut site = Site::signed_in("/products", Cloud::default(), 1280.0);
    site.see("text:Item 001");
    assert!(site.says("250.00 – 300.00"));
    assert!(site.says("Products: 60"));
    site.app.type_text("label:Search products", "item 04").unwrap();
    site.settle();
    site.see("text:Item 042");
    assert!(site.says("Products: 10"));
    site.app.type_text("label:Search products", "zzz").unwrap();
    site.settle();
    site.see("text:No product matches");
}

#[test]
fn stock_below_zero_is_said_over_the_products() {
    let site = Site::signed_in("/products", Cloud::default(), 1280.0);
    assert!(!site.says("Stock below zero"));
    let cloud = Cloud {
        below_zero: vec![
            json!({"locationId": SHOP, "variantId": FRONT, "onHandMilli": -2_000,
            "since": "2026-11-02T08:00:00Z", "registerCode": "R02",
            "product": {"id": SHOP, "name": "T-shirt", "archived": false, "variants": [
                {"id": FRONT, "sku": "T", "options": {"colour": "Red"}, "price": 25_000}]}}),
            // Sold before the product itself has arrived.
            json!({"locationId": SHOP, "variantId": OTHER, "onHandMilli": -500}),
        ],
        ..Cloud::default()
    };
    let mut site = Site::signed_in("/products", cloud, 1280.0);
    site.see("text:Stock below zero");
    site.see("text:T-shirt Red");
    site.see("text:-2");
    site.see("text:/R02/");
    site.see("text:-0.5");
    site.see("text:Item 001");
}

#[test]
fn a_register_is_disconnected_after_asking() {
    let mut site = Site::signed_in("/registers", Cloud::default(), 1280.0);
    site.see("text:Front (R01)");
    site.press("role:button[Disconnect Front (R01)]");
    site.see("text:Disconnect Front (R01)?");
    site.press("role:button[Cancel]");
    site.settle();
    assert!(!site.cloud.lock().unwrap().revoked);
    site.press("role:button[Disconnect Front (R01)]");
    site.press("role:button[Disconnect]");
    site.see("text:Front (R01) is disconnected.");
    site.see("text:No register is linked");
}

#[test]
fn a_business_is_deleted_by_its_name_and_can_be_kept() {
    let mut site = Site::signed_in("/account", Cloud::default(), 1280.0);
    site.press("role:button[Delete]");
    site.see("text:Type Harbour Café to delete it");
    site.app.type_text("label:Business name", "Harbour").unwrap();
    site.app.press_key("enter").unwrap();
    site.settle();
    assert_eq!(site.cloud.lock().unwrap().shops[0]["status"], "active");
    site.app.clear("label:Business name").unwrap();
    site.app.type_text("label:Business name", "Harbour Café").unwrap();
    site.app.press_key("enter").unwrap();
    site.see("text:Harbour Café is being deleted");
    assert!(site.says("2027-01-26"));
    site.press("text:Sales");
    site.see("text:/You can still keep it/");
    site.press("text:Account");
    site.press("role:button[Keep it]");
    site.see("role:button[Delete]");
}

#[test]
fn after_fifteen_minutes_the_password_brings_back_the_same_page() {
    let mut site = Site::signed_in("/", Cloud::default(), 1280.0);
    site.cloud.lock().unwrap().expired = true;
    site.press("text:Registers");
    site.see("text:Sign in again");
    site.app.type_text("label:Password", PASSWORD).unwrap();
    site.app.press_key("enter").unwrap();
    site.see("text:Front (R01)");
    site.settle();
    assert!(!site.says("Sign in again"));
}

#[test]
fn pages_have_addresses_and_the_browsers_back_works() {
    let mut site = Site::signed_in("/", Cloud::default(), 1280.0);
    site.press("text:Products");
    site.see("text:Item 001");
    assert_eq!(site.address(), "https://office.example.com/products");
    site.app.browser().back().unwrap();
    site.see("text:By register");
    assert_eq!(site.address(), "https://office.example.com/");
}

#[test]
fn one_of_several_businesses_is_chosen() {
    let mut cloud = Cloud::default();
    cloud.shops.push(shop(OTHER, "Hill Bakery"));
    let mut site = Site::signed_in("/", cloud, 1280.0);
    site.see("text:4,000.00");
    site.press("role:combobox[Business]");
    site.press("text:Hill Bakery");
    site.see("text:/No sales from any register/");
}

/// Nothing runs out of the window at a phone's, a tablet's and a computer's width, in any language.
#[test]
fn every_page_fits() {
    let words = pos_app::text::catalogue();
    for (tag, width) in [
        ("en", 390.0),
        ("si", 390.0),
        ("ta", 390.0),
        ("ta", 820.0),
        ("en", 1280.0),
    ] {
        let say = |key: &str| words[tag][key].clone();
        for path in ["/", "/products", "/registers", "/account"] {
            let mut site = Site::speaking(tag, path, Cloud::default(), width);
            site.see(&format!("label:{}", say("settings.email")));
            let fits = |site: &Site, at: &str| {
                for n in site.app.screen().layout_nodes() {
                    let right = n.bounds.origin.x.0 + n.bounds.size.width.0;
                    if let (Some(t), false) = (&n.text, n.hidden) {
                        assert!(
                            n.bounds.origin.x.0 >= -0.5 && right <= width + 0.5,
                            "{tag} {at} at {width}: {:?} ends at {right}",
                            t.text.text
                        );
                    }
                }
            };
            fits(&site, "sign in");
            let (email, password) = (say("settings.email"), say("settings.password"));
            site.app
                .type_text(&format!("label:{email}"), "owner@example.com")
                .unwrap();
            site.app
                .type_text(&format!("label:{password}"), PASSWORD)
                .unwrap();
            site.app.press_key("enter").unwrap();
            site.see(&format!("text:{}", say("office.account")));
            site.settle();
            fits(&site, path);
        }
    }
}
