//! A till whose database is damaged comes back from its newest backup with what it did since:
//! read out of the damaged file as far as that can be read, and done again.

mod common;

use pos_application::LocalStore;
use pos_application::cart::CartService;
use pos_application::catalog::CatalogService;
use pos_application::checkout::{CheckoutService, CompleteSale};
use pos_application::replay::ReplayService;
use pos_domain::cart::AddVia;
use pos_domain::catalog::{ProductInput, ProductType, Unit, VariantInput};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::{Money, ProductId, UuidV7Generator, VariantId};
use pos_local_db::backup::{self, BackupInfo, BackupKind};
use pos_local_db::crypto::DbKey;
use pos_local_db::{DbOptions, LocalDb, SqliteStore, StoreError};
use std::path::Path;
use std::sync::Arc;

fn goods(shop: &common::Shop, name: &str, price: i64) -> ProductInput {
    ProductInput {
        other_name: None,
        name: name.into(),
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: shop.tax_category,
        quick_select: false,
        icon: None,
        colour: None,
        variants: vec![VariantInput::simple(Money::from_minor(price))],
    }
}

fn catalog(shop: &common::Shop) -> CatalogService {
    let a = Arc::new(shop.store.clone());
    CatalogService {
        store: a.clone(),
        catalog: a,
    }
}

async fn product(shop: &common::Shop, name: &str, price: i64) -> (ProductId, VariantId) {
    let made = catalog(shop)
        .create(&shop.owner, goods(shop, name, price))
        .await
        .unwrap();
    (made.id, made.variants[0].id)
}

fn carts(shop: &common::Shop) -> Arc<CartService> {
    let a = Arc::new(shop.store.clone());
    Arc::new(CartService::new(a.clone(), a.clone(), a))
}

async fn put_in_cart(shop: &common::Shop, item: VariantId) {
    carts(shop)
        .add_variant(&shop.owner, item, None, AddVia::Search)
        .await
        .unwrap();
}

async fn pay(shop: &common::Shop) {
    let carts = carts(shop);
    let view = carts.current(&shop.owner).await.unwrap();
    let a = Arc::new(shop.store.clone());
    CheckoutService {
        carts,
        store: a.clone(),
        setup: a.clone(),
        stock: a.clone(),
        receipts: a,
    }
    .complete_sale(
        &shop.owner,
        CompleteSale {
            cart_id: view.cart.id,
            revision: view.cart.revision,
            tenders: vec![TenderInput {
                kind: TenderKind::Cash,
                amount: view.priced.total,
                external_reference: None,
            }],
        },
    )
    .await
    .unwrap();
}

async fn sell(shop: &common::Shop, item: VariantId) {
    put_in_cart(shop, item).await;
    pay(shop).await;
}

/// What the owner would compare: receipts, money, stock, products, open orders and the log.
async fn facts(db: &LocalDb) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for sql in [
        "SELECT receipt_number || ' ' || total_minor || ' ' || occurred_at || ' ' || cashier_user_id FROM sales ORDER BY 1",
        "SELECT variant_id || ' ' || bucket || ' ' || on_hand_milli FROM stock_balances ORDER BY 1",
        "SELECT p.product_id || ' ' || p.name || ' ' || p.version || ' ' || v.price_minor
           FROM products p JOIN product_variants v USING (product_id) ORDER BY 1",
        "SELECT c.cart_id || ' ' || c.status || ' ' || l.variant_id || ' ' || l.quantity_milli
           FROM carts c JOIN cart_lines l USING (cart_id) WHERE c.status IN ('open', 'parked') ORDER BY 1",
        "SELECT event_id || ' ' || local_sequence || ' ' || status || ' ' || payload_json || coalesce(hex(packed), '') FROM outbox_events ORDER BY 1",
        "SELECT name || ' ' || value FROM register_counters ORDER BY 1",
        "SELECT product_id || ' ' || hex(jpeg) FROM product_photos ORDER BY 1",
        "SELECT mode FROM device_identity",
        "SELECT action || ' ' || entity_id || ' ' || actor_user_id FROM audit_events
          WHERE action LIKE 'cart.%' ORDER BY 1",
    ] {
        all.push(sqlx::query_scalar(sql).fetch_all(db.readers()).await.unwrap());
    }
    all
}

fn photo(shade: u8) -> Vec<u8> {
    vec![shade; 400]
}

/// What the till did before its backup, and after it.
async fn a_day(shop: &common::Shop) -> BackupInfo {
    let (tea, tea_item) = product(shop, "Tea", 250).await;
    let (_, mug) = product(shop, "Mug", 1_200).await;
    sell(shop, tea_item).await;
    // On the counter when the backup is made; paid soon after.
    put_in_cart(shop, mug).await;
    let made = shop.store.db().backup(BackupKind::Hourly).await.unwrap();

    shop.clock.advance_ms(60_000);
    pay(shop).await;
    sell(shop, tea_item).await;
    let now = catalog(shop).get(&shop.owner, tea).await.unwrap();
    let mut dearer = goods(shop, "Tea, loose", 275);
    dearer.variants[0].id = Some(tea_item);
    catalog(shop)
        .update(&shop.owner, tea, now.version, dearer)
        .await
        .unwrap();
    catalog(shop)
        .set_photo(&shop.owner, tea, Some(photo(7)))
        .await
        .unwrap();
    let (_, scones) = product(shop, "Scones", 300).await;
    sell(shop, scones).await;
    sell(shop, tea_item).await;
    // An order that waits.
    put_in_cart(shop, scones).await;
    let parking = carts(shop);
    let rev = parking.current(&shop.owner).await.unwrap().cart.revision;
    parking.park(&shop.owner, rev, Some("Table 4")).await.unwrap();
    put_in_cart(shop, mug).await;
    made
}

/// The till after `made` took the place of the damaged file and the rest was carried over.
async fn brought_back(opts: &DbOptions, made: &BackupInfo) -> (LocalDb, backup::Later, Vec<&'static str>) {
    let work = std::env::temp_dir();
    assert!(
        backup::verify(&made.path, opts.key.as_ref(), &work)
            .await
            .unwrap()
            .restorable()
    );
    let report = backup::restore(opts, &made.path).await.unwrap();
    let damaged = report.kept.expect("the damaged files are kept").path;
    let db = LocalDb::open(opts).await.unwrap();
    let after = report.restored.outbox_sequence;
    let later = backup::later_than(&damaged, opts.key.as_ref(), after, &work)
        .await
        .unwrap();
    let store = Arc::new(SqliteStore::new(db.clone()));
    let replay = ReplayService {
        store: store.clone() as Arc<dyn LocalStore>,
        setup: store.clone(),
        receipts: store.clone(),
        returns: store,
        ids: Arc::new(UuidV7Generator),
    };
    for e in &later.events {
        let by = later
            .by
            .get(&e.aggregate_id)
            .or_else(|| later.by.get(&e.event_id.to_string()));
        replay.carry_over(e, by.copied()).await.unwrap();
    }
    let lost = backup::carry_local(&db, &damaged, 0, &work).await.unwrap();
    (db, later, lost)
}

async fn close(shop: &common::Shop) -> DbOptions {
    let db = shop.store.db().clone();
    let opts = db.options();
    db.close().await;
    opts
}

fn overwrite(path: &Path, from: usize, len: usize) {
    let mut bytes = std::fs::read(path).unwrap();
    for b in &mut bytes[from..from + len] {
        *b = 0x5a;
    }
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn what_the_till_did_after_its_backup_is_done_again_from_the_old_file() {
    for key in [None, Some(DbKey::from_bytes([7; 32]))] {
        let shop = common::shop_keyed(key).await;
        let made = a_day(&shop).await;
        let before = facts(shop.store.db()).await;
        assert_eq!(before[0].len(), 5, "sales");
        assert_eq!(before[3].len(), 2, "an open cart and a parked one");
        let opts = close(&shop).await;

        let (db, later, lost) = brought_back(&opts, &made).await;
        assert!(later.whole);
        assert!(lost.is_empty(), "{lost:?}");
        let after = facts(&db).await;
        for (was, is) in before.iter().zip(&after) {
            assert_eq!(was, is);
        }
        let check: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_all(db.readers())
            .await
            .unwrap();
        assert_eq!(check, ["ok"]);
        db.close().await;
    }
}

/// Every page of the file in turn: whatever is damaged, the till comes back, what it did is
/// brought over in order, and it never holds a sale that was not made.
#[tokio::test]
async fn any_one_damaged_page_loses_as_little_as_it_can() {
    let shop = common::shop_keyed(Some(DbKey::from_bytes([9; 32]))).await;
    let made = a_day(&shop).await;
    let before = facts(shop.store.db()).await;
    let opts = close(&shop).await;
    let whole = std::fs::read(&opts.path).unwrap();
    const PAGE: usize = 4096;
    let pages = whole.len() / PAGE;
    let (mut nothing_lost, mut some) = (0, 0);
    // The first page, and then a spread of the others.
    for page in (0..pages).step_by((pages / 24).max(1)) {
        std::fs::write(&opts.path, &whole).unwrap();
        overwrite(&opts.path, page * PAGE, PAGE);
        if page == 0 {
            let e = LocalDb::open(&opts).await.unwrap_err();
            assert!(matches!(e, StoreError::Corrupt(_)), "damaged, not locked: {e:?}");
            let e = backup::later_than(&opts.path, opts.key.as_ref(), 0, &std::env::temp_dir()).await;
            assert!(e.is_ok_and(|l| l.events.is_empty() && !l.whole));
        }
        let (db, later, _) = brought_back(&opts, &made).await;
        let after = facts(&db).await;
        assert!(!after[0].is_empty());
        for sale in &after[0] {
            assert!(before[0].contains(sale), "page {page}: {sale}");
        }
        for event in &after[4] {
            assert!(before[4].contains(event), "page {page}");
        }
        if later.whole {
            assert_eq!(after[0], before[0], "page {page}");
            assert_eq!(after[1], before[1], "page {page}: stock");
            nothing_lost += 1;
        } else {
            some += 1;
        }
        db.close().await;
        for old in backup::list(&opts.backups_dir) {
            if old.meta.kind == BackupKind::PreRestore {
                std::fs::remove_file(&old.path).unwrap();
            }
        }
    }
    assert!(
        nothing_lost > some,
        "nothing lost with {nothing_lost} pages, something with {some}"
    );
}

/// A computer without a keychain has plain data: a damaged beginning is no missing key there either.
#[tokio::test]
async fn a_plain_till_that_does_not_open_is_damaged_and_not_locked() {
    let shop = common::shop().await;
    shop.store.db().backup(BackupKind::Daily).await.unwrap();
    let opts = close(&shop).await;
    overwrite(&opts.path, 0, 512);
    let e = LocalDb::open(&opts).await.unwrap_err();
    assert!(matches!(e, StoreError::Corrupt(_)), "{e:?}");
}

#[tokio::test]
async fn a_backup_is_known_by_its_name_when_its_description_is_gone() {
    let shop = common::shop().await;
    let (_, tea) = product(&shop, "Tea", 250).await;
    sell(&shop, tea).await;
    let made = shop.store.db().backup(BackupKind::Daily).await.unwrap();
    let mut beside = made.path.as_os_str().to_owned();
    beside.push(".json");
    // Half of it, as an earlier version could leave it.
    std::fs::write(&beside, r#"{ "kind": "dai"#).unwrap();
    let listed = shop.store.db().backups();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            listed[0].meta.kind,
            listed[0].meta.created_at,
            listed[0].meta.sales
        ),
        (BackupKind::Daily, made.meta.created_at, None)
    );

    // On a stick someone picks the stick, not the folder on it; or one file by whatever name.
    let stick = tempfile::tempdir().unwrap();
    let folder = stick.path().join("Sale OS");
    std::fs::create_dir(&folder).unwrap();
    backup::copy_to(&made, &folder, backup::Keep::ByKind).unwrap();
    assert_eq!(backup::look_in(stick.path()).len(), 1);
    let renamed = stick.path().join("backup (1).db");
    std::fs::copy(&made.path, &renamed).unwrap();
    let found = backup::look_at(&renamed);
    assert_eq!((found.id.as_str(), found.meta.sales), ("backup (1).db", None));
    let till = backup::till_in(&renamed, None, &std::env::temp_dir())
        .await
        .unwrap()
        .expect("a shop was set up in it");
    assert_eq!((till.business.as_str(), till.sales), ("Shop", 1));
    assert!(till.last_receipt.is_some_and(|r| r.ends_with("000001")));
}
