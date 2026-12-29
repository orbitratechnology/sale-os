//! The owner's back office in a real browser, against the real API: sign in, every page, and back,
//! in a desktop and a phone window. Any error in the console, a refused file or a violation of the
//! content policy fails it.
//!
//! ```sh
//! (cd apps/pos && nsh package --target web)
//! cargo test -p cloud-api --test back_office -- --ignored
//! ```
//!
//! `POS_WEB_DIR` names another package, `CHROMIUM` a browser that is not on the `PATH`, and
//! `BACK_OFFICE_SHOTS` a folder for pictures.

mod common;

use common::browser::Browser;
use common::{
    PASSWORD, Tenant, fact_appliers, product_event, product_payload, push, sale_event, state_with, tenant,
};
use pos_sync::EventEnvelope;
use serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;
use uuid::Uuid;

/// Some products, and a week of sales up to today, so that every page has something to show.
fn a_week(t: &Tenant) -> Vec<EventEnvelope> {
    let menu = [
        ("Coffee", 320),
        ("Croissant", 260),
        ("Orange juice", 410),
        ("Sandwich", 690),
    ]
    .map(|(name, price)| (name, price, Uuid::now_v7()));
    let mut events = Vec::new();
    let mut next = 1_u64;
    for (name, price, variant) in menu {
        let mut payload = product_payload(Uuid::now_v7(), variant, 0, name, None, None, false);
        payload["variants"][0]["price"] = json!(price);
        events.push(product_event(t, next, 0, payload));
        next += 1;
    }
    let today = chrono::Utc::now().date_naive();
    for ago in 0..7_u64 {
        let day = today.checked_sub_days(chrono::Days::new(ago)).unwrap();
        for (i, (_, price, variant)) in menu.iter().enumerate() {
            let many = 3 + (ago as i64 * 5 + i as i64 * 3) % 7;
            let (mut sale, ..) = sale_event(t, next, *variant, many * 1000, many * price, "live");
            sale.payload["businessDate"] = json!(day.to_string());
            let kind = ["cash", "card_external", "qr_external", "cash"][i];
            sale.payload["tenders"][0]["kind"] = json!(kind);
            events.push(sale);
            next += 1;
        }
    }
    events
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the web package (nsh package --target web) and Chromium"]
async fn the_owner_signs_in_and_moves_between_the_pages() {
    let s = state_with(fact_appliers());
    let shop = tenant(&s, "Smoke Café").await;
    let (code, answer) = push(&s, &shop, &a_week(&shop)).await;
    assert_eq!(code, 200, "{answer}");
    assert!(!answer.to_string().contains("rejected"), "{answer}");
    let site = std::env::var_os("POS_WEB_DIR").map_or_else(
        || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../pos/.nsh/out/Sale OS")),
        PathBuf::from,
    );
    assert!(
        site.join("index.html").is_file(),
        "no web package in {}",
        site.display()
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = s
        .with_site(site)
        .router()
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await });

    let shots = std::env::var_os("BACK_OFFICE_SHOTS").map(PathBuf::from);
    let mut b = Browser::launch().await;
    for (name, width, height) in [("desktop", 1280, 860), ("phone", 390, 844)] {
        let page = b.open(name, width, height).await;
        // A deep link asks for the sign-in and then opens what was asked for.
        b.go(&page, &format!("{base}/products")).await;
        b.fill(&page, 0, &shop.email).await;
        b.fill(&page, 1, PASSWORD).await;
        b.enter(&page).await;
        b.wait_for(&page, "document.title.includes('Products')").await;
        for (button, path) in [
            ("Products", "/products"),
            ("Registers", "/registers"),
            ("Account", "/account"),
            ("Sales", "/"),
        ] {
            b.click(&page, button).await;
            b.wait_for(&page, &format!("document.title.includes('{button}')"))
                .await;
            assert_eq!(b.value(&page, "location.pathname").await, path, "{name}");
            // Time for what the page asks the API, and for any trouble with it.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if let Some(folder) = &shots {
                b.shot(&page, folder, &button.to_lowercase()).await;
            }
        }
        b.value(&page, "history.back()").await;
        b.wait_for(&page, "document.title.includes('Account')").await;
        assert!(b.problems.is_empty(), "{name}:\n{}", b.problems.join("\n"));
    }
}
