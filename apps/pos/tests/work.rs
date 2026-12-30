//! How much the screens do for one step. The counts are the same on every machine, so a change
//! that makes a scan redraw the whole till fails here, before anyone feels it
//! (<https://nsh.dev/docs/testing-and-trace>). `how_long_a_step_takes` prints times; run it in
//! release on the machine in question (docs/perf/README.md).
mod support;

use nsh_core::WorkCounts;
use nsh_core::prelude::{Point, px};
use std::time::{Duration, Instant};
use support::{At, TestTill};

const TEA: &str = "4791234567891";

fn open() -> TestTill {
    let mut till = TestTill::stocked(At::Till);
    till.see("Scan the first item");
    till.settle();
    till
}

/// Without motion. The test engine waits until nothing moves before it goes on; a cashier does
/// not, so that wait is no part of how long a step takes.
fn standing_still() -> TestTill {
    let mut till = open();
    till.app
        .set_environment("less motion", |env| env.reduce_motion = true)
        .unwrap();
    till
}

/// What the till did from now until `step` had shown its result.
fn work(till: &mut TestTill, step: impl FnOnce(&mut TestTill)) -> WorkCounts {
    till.app.wait(Duration::from_millis(500)).unwrap();
    let before = till.app.work_counts().unwrap();
    step(till);
    till.settle();
    till.app.work_counts().unwrap().since(before)
}

/// Fills the cart with `lines` different goods and scans tea twice; the work of the second scan.
fn second_scan(lines: usize) -> WorkCounts {
    let mut till = open();
    till.more_goods(lines);
    for i in 1..=lines {
        till.scan(&format!("ITEM{i:04}"));
    }
    till.scan(TEA);
    till.see(&format!("{} items", lines + 1));
    work(&mut till, |till| {
        till.scan(TEA);
        till.see(&format!("{} items", lines + 2));
    })
}

#[test]
fn a_scan_does_not_cost_more_in_a_long_cart() {
    let short = second_scan(2);
    let long = second_scan(30);
    println!("3 lines: {short:?}\n31 lines: {long:?}");
    assert!(long.mount_items <= short.mount_items + 10, "{short:?} {long:?}");
    assert!(
        long.text_measures <= short.text_measures + 10,
        "{short:?} {long:?}"
    );
    assert!(long.mount_items <= 60, "{long:?}");
}

/// Opens Products in a shop with `goods` more products.
fn opening_products(goods: usize) -> WorkCounts {
    let mut till = open();
    till.more_goods(goods);
    work(&mut till, |till| {
        till.keys(&["f6"]);
        till.see("Ceylon tea 100 g");
    })
}

#[test]
fn a_long_catalogue_makes_only_the_rows_in_view() {
    let short = opening_products(60);
    let long = opening_products(300);
    println!("60 products: {short:?}\n300 products: {long:?}");
    assert!(long.mount_items <= short.mount_items + 50, "{short:?} {long:?}");
}

#[test]
#[ignore = "prints times: cargo test --release -p pos-app --test work -- --ignored --nocapture"]
fn how_long_a_step_takes() {
    let mut till = standing_still();
    // No slowest: when the till answers before the test engine looks again, the engine waits
    // 100 to 200 ms for things to calm down, and that time is its own.
    let timed = |till: &mut TestTill, name: &str, step: &mut dyn FnMut(&mut TestTill, usize)| {
        let mut took: Vec<Duration> = (0..60)
            .map(|i| {
                let from = Instant::now();
                step(till, i);
                from.elapsed()
            })
            .collect();
        took.sort();
        println!("{name}: median {:.1?}, fastest {:.1?}", took[30], took[0]);
    };
    till.scan(TEA);
    till.see("1 item");
    let mut keys: Vec<String> = TEA.chars().map(String::from).collect();
    keys.push("enter".into());
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    timed(&mut till, "scan, its line and total on screen", &mut |till, i| {
        till.app.press_keys(&keys).unwrap();
        till.see(&format!("{} items", i + 2));
    });
    // Every deal is on what is scanned: more than any shop has on one thing.
    many_deals(&till, 50);
    timed(&mut till, "scan, with 50 deals on it", &mut |till, i| {
        till.app.press_keys(&keys).unwrap();
        till.see(&format!("{} items", i + 62));
    });
    assert!(till.cart().lines[0].deal.is_some());
    timed(&mut till, "F9, payment open, Esc, closed", &mut |till, _| {
        till.keys(&["f9"]);
        till.see("Payment");
        till.keys(&["escape"]);
        till.app.wait_for_gone("Payment", Duration::from_secs(5)).unwrap();
    });
    till.settle();
    timed(&mut till, "F6, products, Esc, the till", &mut |till, _| {
        till.keys(&["f6"]);
        till.see("Ceylon tea 100 g");
        till.keys(&["escape"]);
        till.see("Pay");
    });
}

/// `n` deals on tea: 2 for a little less, 3 for a little less, and so on.
fn many_deals(till: &TestTill, n: u32) {
    use pos_domain::Money;
    use pos_domain::deals::{DealItem, Offer};
    let tea = till.cart().lines[0].product_id;
    till.run(async {
        for i in 0..n {
            let quantity = i + 2;
            let deal = pos_runtime::dto::DealInputDto {
                name: format!("Deal {i}"),
                offer: Offer::ForPrice {
                    quantity,
                    price: Money::from_minor(i64::from(quantity) * 24_000),
                },
                items: vec![DealItem {
                    product_id: tea,
                    quantity: 1,
                }],
                first_day: None,
                last_day: None,
                active: true,
            };
            pos_runtime::api::config::deal_save(&till.services, None, deal, None)
                .await
                .unwrap();
        }
    });
}

#[test]
#[ignore = "prints times and sizes: cargo test --release -p pos-app --test work -- --ignored --nocapture"]
fn a_thousand_products_with_photos() {
    let mut till = standing_still();
    let backup = |till: &TestTill| {
        till.run(async { pos_runtime::api::backup::backup_now(&till.services).await })
            .unwrap()
            .size_kb
    };
    let without = backup(&till);
    till.more_goods_with_photos(1_000);
    println!(
        "backup: {without} KB without photos, {} KB with 1,000",
        backup(&till)
    );

    till.press("All");
    till.see("Shelf item 0001");
    till.settle();
    let mut took: Vec<Duration> = (0..60)
        .map(|_| {
            let from = Instant::now();
            till.app
                .wheel(
                    "label:Products >> nth=1",
                    Point {
                        x: px(0.0),
                        y: px(400.0),
                    },
                )
                .unwrap();
            from.elapsed()
        })
        .collect();
    took.sort();
    println!(
        "a turn of the wheel through the tiles: median {:.1?}, fastest {:.1?}",
        took[30], took[0]
    );
}
