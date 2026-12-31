//! A till's part in a shop with several, and the main till's shared data in its backups.

mod common;

use pos_application::catalog::CatalogService;
use pos_application::queries::CatalogQueries;
use pos_application::sync::{PushRecord, SyncStore};
use pos_domain::catalog::{ProductInput, ProductType, Unit, VariantInput};
use pos_domain::{Money, Timestamp};
use pos_local_db::backup::BackupKind;
use pos_local_db::crypto::DbKey;
use pos_local_db::main_till::{self, MainTill, Role};
use pos_local_db::{DbOptions, LocalDb};
use pos_sync::pull::{BootstrapEntity, BootstrapPage};
use std::sync::Arc;

fn joined() -> MainTill {
    MainTill {
        role: Role::Joined,
        certificate: "ab".repeat(32),
        address: "192.168.1.20".into(),
        port: 47811,
        epoch: "one".into(),
    }
}

#[tokio::test]
async fn a_till_knows_its_main_till_until_it_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let db = LocalDb::open(&DbOptions::in_dir(dir.path())).await.unwrap();
    assert_eq!(main_till::get(&db).await.unwrap(), None);
    main_till::set(&db, &joined()).await.unwrap();
    main_till::moved(&db, "192.168.1.77", 47812).await.unwrap();
    let there = main_till::get(&db).await.unwrap().unwrap();
    assert_eq!((there.address.as_str(), there.port), ("192.168.1.77", 47812));
    assert_eq!((there.role, there.epoch.as_str()), (Role::Joined, "one"));
    main_till::leave(&db).await.unwrap();
    assert_eq!(main_till::get(&db).await.unwrap(), None);
}

/// The shared files go into the backup and come out of it byte for byte; the till's own database
/// never has them.
#[tokio::test]
async fn the_shops_files_are_in_the_main_tills_backup() {
    let (dir, shared) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let key = DbKey::generate().unwrap();
    let opts = DbOptions::in_dir(dir.path()).with_key(key.clone());
    let db = LocalDb::open(&opts).await.unwrap();
    // One of several pieces, a small one and an empty one.
    let files = [
        ("shop.sqlite", 9_000_000),
        ("small.sqlite", 17),
        ("empty.sqlite", 0),
    ]
    .map(|(name, size)| {
        let at = shared.path().join(name);
        let bytes: Vec<u8> = (0..size).map(|n: usize| (n * 31 % 251) as u8).collect();
        std::fs::write(&at, bytes).unwrap();
        at
    });
    let made = db.backup_with(BackupKind::Manual, &files).await.unwrap();
    assert!(!main_till::has_files(&db).await.unwrap());
    let plain = db.backup(BackupKind::Manual).await.unwrap();
    assert!(made.size_bytes > plain.size_bytes + 9_000_000);
    let whole = pos_local_db::backup::verify(&made.path, Some(&key), dir.path())
        .await
        .unwrap();
    assert!(whole.restorable());

    db.close().await;
    pos_local_db::backup::restore(&opts, &made.path).await.unwrap();
    let db = LocalDb::open(&opts).await.unwrap();
    assert!(main_till::has_files(&db).await.unwrap());
    let out = tempfile::tempdir().unwrap();
    main_till::take_out(&db, &out.path().join("shop")).await.unwrap();
    for f in &files[..2] {
        let back = out.path().join("shop").join(f.file_name().unwrap());
        assert!(std::fs::read(back).unwrap() == std::fs::read(f).unwrap(), "{f:?}");
    }
    main_till::drop_files(&db).await.unwrap();
    assert!(!main_till::has_files(&db).await.unwrap());
    let after = db.backup(BackupKind::Manual).await.unwrap();
    assert!(
        after.size_bytes < 2_000_000,
        "they are not carried along: {}",
        after.size_bytes
    );
}

/// The main till came back with yesterday's prices: this till takes them too, though its own are
/// newer, and sends again what the main till no longer has.
#[tokio::test]
async fn after_the_main_till_came_back_its_word_counts() {
    let shop = common::shop().await;
    let store = &shop.store;
    let a = Arc::new(store.clone());
    let tea = ProductInput {
        other_name: None,
        name: "Tea".into(),
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: shop.tax_category,
        quick_select: false,
        icon: None,
        colour: None,
        variants: vec![VariantInput::simple(Money::from_minor(250))],
    };
    let catalog = CatalogService {
        store: a.clone(),
        catalog: a.clone(),
    };
    catalog.create(&shop.owner, tea).await.unwrap();
    let db = store.db();
    sqlx::query("UPDATE sync_state SET link_state = 'linked' WHERE id = 1")
        .execute(db.writer())
        .await
        .unwrap();
    let last: i64 = sqlx::query_scalar("SELECT max(local_sequence) FROM outbox_events")
        .fetch_one(db.readers())
        .await
        .unwrap();
    let last = u64::try_from(last).unwrap();
    store
        .record_push(&PushRecord {
            ack_sequence: last,
            results: Vec::new(),
            at: Timestamp::from_millis(1),
            clock_skew_ms: None,
            blocking_code: None,
        })
        .await
        .unwrap();
    main_till::set(db, &joined()).await.unwrap();
    assert!(
        main_till::made_here(db).await.unwrap(),
        "the shop was set up here"
    );

    main_till::came_back(db, "two", last - 2).await.unwrap();
    assert_eq!(main_till::get(db).await.unwrap().unwrap().epoch, "two");
    let state = store.push_state().await.unwrap();
    assert_eq!(state.last_ack_sequence, last - 2, "the last two go there again");
    let again = store.outbox_batch(last - 2, 10, 1_000_000).await.unwrap();
    assert_eq!(again.len(), 2);
    store
        .record_push(&PushRecord {
            ack_sequence: last,
            results: Vec::new(),
            at: Timestamp::from_millis(2),
            clock_skew_ms: None,
            blocking_code: None,
        })
        .await
        .unwrap();

    let id: String = sqlx::query_scalar("SELECT product_id FROM products LIMIT 1")
        .fetch_one(db.readers())
        .await
        .unwrap();
    sqlx::query("UPDATE products SET version = 8 WHERE product_id = ?")
        .bind(&id)
        .execute(db.writer())
        .await
        .unwrap();
    let id: pos_domain::ProductId = id.parse().unwrap();
    let mut theirs = store.product(id).await.unwrap().unwrap();
    let page = |of: &pos_domain::catalog::Product| BootstrapPage {
        snapshot_cursor: "c1:5".into(),
        entities: vec![BootstrapEntity {
            aggregate_type: "product".into(),
            aggregate_id: of.id.to_string(),
            event_type: "product.upserted".into(),
            schema_version: 1,
            version: of.version,
            snapshot: serde_json::to_value(of).unwrap(),
        }],
        next_page: None,
        stock: None,
    };
    for (version, name) in [(7, "Older there"), (7, "Other there, as old as here")] {
        theirs.version = version;
        theirs.name = name.into();
        sqlx::query("UPDATE sync_state SET bootstrap_page = '!' WHERE id = 1")
            .execute(db.writer())
            .await
            .unwrap();
        let did = store
            .apply_bootstrap(&page(&theirs), Timestamp::from_millis(3))
            .await
            .unwrap();
        assert_eq!(did.applied, 1, "{name}");
        assert_eq!(store.product(id).await.unwrap().unwrap(), theirs);
    }
    // Once is enough: the next one is like any other.
    assert_eq!(store.pull_state().await.unwrap().bootstrap_page, None);
    theirs.version = 6;
    let did = store
        .apply_bootstrap(&page(&theirs), Timestamp::from_millis(4))
        .await
        .unwrap();
    assert_eq!((did.applied, did.skipped_older), (0, 1));
}
