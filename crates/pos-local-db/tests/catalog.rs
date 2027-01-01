//! E06-T02 / E06-T04 acceptance: product commands and lookups against a real database.

use pos_application::LocalStore;
use pos_application::auth::{Argon2PinHasher, PinHasher};
use pos_application::catalog::CatalogService;
use pos_application::context::{Actor, AppError, CommandContext};
use pos_application::queries::{CatalogQueries, MatchedBy};
use pos_application::setup::{CreateWorkspace, NewTaxRate, SetupService};
use pos_domain::catalog::{
    BarcodeInput, BarcodeQualifier, CatalogError, ProductInput, ProductType, Unit, VariantInput,
};
use pos_domain::staff::Pin;
use pos_domain::{
    Clock, ErrorCode, HasErrorCode, IdGenerator, Money, Quantity, RatePpm, Role, SessionId, TaxCategoryId,
    Timestamp, UserId, UuidV7Generator,
};
use pos_local_db::{DbOptions, LocalDb, SqliteStore};
use pos_testkit::FixedClock;
use std::collections::BTreeMap;
use std::sync::Arc;
use tempfile::TempDir;

struct Env {
    _dir: TempDir,
    store: SqliteStore,
    ctx: CommandContext,
    catalog: CatalogService,
    tax: TaxCategoryId,
}

async fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let store = SqliteStore::new(LocalDb::open(&DbOptions::in_dir(dir.path())).await.unwrap());
    let hasher: Arc<dyn PinHasher> = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(Timestamp::from_millis(1_767_225_600_000)));
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7Generator);
    let setup = SetupService {
        store: Arc::new(store.clone()),
        setup: Arc::new(store.clone()),
        hasher,
        clock: clock.clone(),
        ids: ids.clone(),
    };
    let ws = setup
        .create_workspace(CreateWorkspace {
            business_name: "Shop".into(),
            shop_kind: None,
            colour: None,
            legal_name: None,
            address: serde_json::json!({}),
            phone: None,
            email: None,
            country_code: "GB".into(),
            timezone: "Europe/London".into(),
            currency_code: "GBP".into(),
            prices_include_tax: true,
            location_name: "Main".into(),
            register_name: "Till".into(),
            owner_name: "Olu".into(),
            owner_pin: Pin::parse("1234").unwrap(),
            tax_rates: vec![NewTaxRate {
                name: "VAT 20%".into(),
                rate: RatePpm::new(200_000).unwrap(),
            }],
        })
        .await
        .unwrap();
    let tax: String = sqlx::query_scalar("SELECT tax_category_id FROM tax_categories")
        .fetch_one(store.db().readers())
        .await
        .unwrap();
    let ctx = CommandContext {
        register: ws.register,
        actor: Some(Actor {
            user_id: ws.owner_user_id,
            role: Role::Owner,
            session_id: SessionId::generate(&UuidV7Generator),
        }),
        clock,
        ids,
        approval: None,
    };
    Env {
        catalog: CatalogService {
            store: Arc::new(store.clone()),
            catalog: Arc::new(store.clone()),
        },
        _dir: dir,
        store,
        ctx,
        tax: tax.parse().unwrap(),
    }
}

fn product(e: &Env, name: &str, variants: Vec<VariantInput>) -> ProductInput {
    ProductInput {
        other_name: None,
        name: name.into(),
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: e.tax,
        quick_select: false,
        icon: None,
        colour: None,
        variants,
    }
}

fn variant(price: i64, sku: Option<&str>, codes: &[&str]) -> VariantInput {
    let mut v = VariantInput::simple(Money::from_minor(price));
    v.sku = sku.map(Into::into);
    v.barcodes = codes.iter().map(|c| BarcodeInput::alias(c)).collect();
    v
}

#[tokio::test]
async fn create_then_find_by_barcode_sku_and_name() {
    let e = env().await;
    let p = e
        .catalog
        .create(
            &e.ctx,
            product(
                &e,
                "Café Latte 330ml",
                vec![variant(249, Some("LAT-330"), &["012345678905"])],
            ),
        )
        .await
        .unwrap();

    // Barcode, however it arrives (BAR-004, E06-T03).
    for raw in ["012345678905", "0012345678905", " 012345678905\r"] {
        let hit = e.store.lookup_code(raw).await.unwrap().expect(raw);
        assert_eq!(
            (hit.product_id, hit.matched_by, hit.price.minor()),
            (p.id, MatchedBy::Barcode, 249)
        );
    }
    // SKU, case-insensitive (AT-02).
    assert_eq!(
        e.store.lookup_code("lat-330").await.unwrap().unwrap().matched_by,
        MatchedBy::Sku
    );
    assert!(e.store.lookup_code("NOPE").await.unwrap().is_none());
    // Name search: words, prefixes, diacritics, SKU prefix, barcode (FTS row written in the same txn).
    for q in ["latte", "caf", "cafe latte", "lat-3", "0012345678905", "330"] {
        let hits = e.store.search(q, 10).await.unwrap();
        assert_eq!(hits.len(), 1, "{q:?}");
        assert_eq!(hits[0].name, "Café Latte 330ml");
    }
    assert!(e.store.search("tea", 10).await.unwrap().is_empty());
    assert!(
        e.store.search("\"; DROP TABLE products; --", 10).await.is_ok(),
        "hostile input is harmless"
    );

    // Synced as one aggregate event and audited.
    let payload: String =
        sqlx::query_scalar("SELECT payload_json FROM outbox_events WHERE event_type = 'product.upserted'")
            .fetch_one(e.store.db().readers())
            .await
            .unwrap();
    let v: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(v["variants"][0]["barcodes"][0]["value"], "0012345678905");
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = 'catalog.product_created'")
            .fetch_one(e.store.db().readers())
            .await
            .unwrap();
    assert_eq!(audits, 1);
}

#[tokio::test]
async fn barcodes_and_skus_belong_to_one_active_product() {
    let e = env().await;
    let a = e
        .catalog
        .create(
            &e.ctx,
            product(&e, "Cola", vec![variant(120, Some("COLA"), &["4006381333931"])]),
        )
        .await
        .unwrap();
    let err = e
        .catalog
        .create(
            &e.ctx,
            product(&e, "Fake cola", vec![variant(99, None, &["4006381333931"])]),
        )
        .await
        .unwrap_err();
    assert_eq!(
        err,
        AppError::Catalog(CatalogError::BarcodeTaken {
            value: "4006381333931".into(),
            owner: a.id
        })
    );
    assert_eq!(err.error_code(), ErrorCode::CatalogDuplicateBarcode);
    let err = e
        .catalog
        .create(&e.ctx, product(&e, "Other", vec![variant(99, Some("cola"), &[])]))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::CatalogDuplicateSku);
    // Once the owner is archived, the barcode can be reused, and the archived product disappears from lookups.
    e.catalog.archive(&e.ctx, a.id, 1).await.unwrap();
    assert!(e.store.lookup_code("4006381333931").await.unwrap().is_none());
    assert!(e.store.search("cola", 10).await.unwrap().is_empty());
    let b = e
        .catalog
        .create(
            &e.ctx,
            product(
                &e,
                "New cola",
                vec![variant(130, Some("COLA"), &["4006381333931"])],
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        e.store
            .lookup_code("4006381333931")
            .await
            .unwrap()
            .unwrap()
            .product_id,
        b.id
    );
    // History is kept.
    assert!(e.store.product(a.id).await.unwrap().unwrap().archived);
}

#[tokio::test]
async fn edits_round_trip_and_conflict_when_stale() {
    let e = env().await;
    let mut tee = Vec::new();
    for (i, size) in ["S", "M", "L"].into_iter().enumerate() {
        let mut v = variant(1999, Some(&format!("TEE-{size}")), &[]);
        v.options = BTreeMap::from([("size".into(), size.into())]);
        v.barcodes = vec![BarcodeInput::alias(&format!("TEE{i}"))];
        tee.push(v);
    }
    let p = e
        .catalog
        .create(&e.ctx, product(&e, "T-shirt", tee))
        .await
        .unwrap();
    let loaded = e.store.product(p.id).await.unwrap().unwrap();
    assert_eq!(loaded, p, "the stored aggregate reads back identically");

    // Drop size L, reprice S, add a pack barcode to M.
    let mut s = variant(1799, Some("TEE-S"), &["TEE0"]);
    s.id = Some(p.variants[0].id);
    s.options = BTreeMap::from([("size".into(), "S".into())]);
    let mut m = variant(1999, Some("TEE-M"), &["TEE1"]);
    m.id = Some(p.variants[1].id);
    m.options = BTreeMap::from([("size".into(), "M".into())]);
    m.barcodes.push(BarcodeInput {
        raw: "TEEBOX".into(),
        symbology_hint: None,
        qualifier: BarcodeQualifier::Pack,
        pack_qty: Quantity::from_whole(6).unwrap(),
    });
    let edited = e
        .catalog
        .update(&e.ctx, p.id, 1, product(&e, "T-shirt", vec![s.clone(), m]))
        .await
        .unwrap();
    assert_eq!(edited.version, 2);
    assert!(
        e.store.lookup_code("TEE2").await.unwrap().is_none(),
        "archived variant's barcode no longer resolves"
    );
    let pack = e.store.lookup_code("teebox").await.unwrap().unwrap();
    assert_eq!(
        pack.scan_qty.milli(),
        6_000,
        "a pack barcode adds its pack quantity"
    );
    assert_eq!(
        e.store.lookup_code("TEE0").await.unwrap().unwrap().price.minor(),
        1799
    );
    assert_eq!(e.store.search("tee", 10).await.unwrap().len(), 2);

    // A second edit based on version 1 is a conflict (ADR-011).
    let err = e
        .catalog
        .update(&e.ctx, p.id, 1, product(&e, "T-shirt v2", vec![s]))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::ConflictVersion);
}

#[tokio::test]
async fn cashiers_cannot_edit_the_catalogue() {
    let e = env().await;
    let mut ctx = e.ctx.clone();
    ctx.actor = Some(Actor {
        user_id: UserId::generate(&UuidV7Generator),
        role: Role::Cashier,
        session_id: SessionId::generate(&UuidV7Generator),
    });
    let err = e
        .catalog
        .create(&ctx, product(&e, "Cola", vec![variant(120, None, &[])]))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::PermissionDenied);
    let _: &dyn LocalStore = &e.store;
}

/// Everything on the quick shelf, in its order.
async fn quick(e: &Env) -> Vec<String> {
    use pos_application::queries::Shelf;
    let page = e.catalog.shelf(&e.ctx, Shelf::Quick, 0, 100).await.unwrap();
    page.products.into_iter().map(|p| p.name).collect()
}

/// CAT-015: a new quick item goes last, whatever its name; an order somebody made stays, also when
/// an item is changed, leaves and comes back.
#[tokio::test]
async fn quick_items_stay_where_they_are() {
    let e = env().await;
    let mut made = Vec::new();
    // Three from before anybody arranged them: by name, as they always stood.
    for name in ["Mango", "Apple", "Kiwi"] {
        made.push(
            e.catalog
                .create(&e.ctx, product(&e, name, vec![variant(100, None, &[])]))
                .await
                .unwrap(),
        );
    }
    sqlx::query("UPDATE products SET quick_select = 1")
        .execute(e.store.db().writer())
        .await
        .unwrap();
    assert_eq!(quick(&e).await, ["Apple", "Kiwi", "Mango"]);

    let quickly = |name: &str| ProductInput {
        quick_select: true,
        ..product(&e, name, vec![variant(100, None, &[])])
    };
    let banana = e.catalog.create(&e.ctx, quickly("Banana")).await.unwrap();
    assert_eq!(quick(&e).await, ["Apple", "Kiwi", "Mango", "Banana"]);

    // Arranged, with one that is not quick and without one that is.
    let plum = e
        .catalog
        .create(&e.ctx, product(&e, "Plum", vec![variant(100, None, &[])]))
        .await
        .unwrap();
    e.catalog
        .arrange_quick(&e.ctx, &[banana.id, plum.id, made[0].id, made[1].id])
        .await
        .unwrap();
    assert_eq!(quick(&e).await, ["Banana", "Mango", "Apple", "Kiwi"]);

    // A new price moves nothing; leaving and coming back goes last.
    let input = |quick: bool| {
        let mut p = ProductInput {
            quick_select: quick,
            ..product(&e, "Mango", vec![variant(150, None, &[])])
        };
        p.variants[0].id = Some(made[0].variants[0].id);
        p
    };
    let mango = e
        .catalog
        .update(&e.ctx, made[0].id, 1, input(true))
        .await
        .unwrap();
    assert_eq!(quick(&e).await, ["Banana", "Mango", "Apple", "Kiwi"]);
    let mango = e
        .catalog
        .update(&e.ctx, mango.id, mango.version, input(false))
        .await
        .unwrap();
    assert_eq!(quick(&e).await, ["Banana", "Apple", "Kiwi"]);
    e.catalog.create(&e.ctx, quickly("Avocado")).await.unwrap();
    e.catalog
        .update(&e.ctx, mango.id, mango.version, input(true))
        .await
        .unwrap();
    assert_eq!(quick(&e).await, ["Banana", "Apple", "Kiwi", "Avocado", "Mango"]);

    // Each change of the order is sent to the other tills; the pages keep it.
    let sent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE event_type = 'setting.updated' AND payload_json LIKE '%catalog.quick_order%'",
    )
    .fetch_one(e.store.db().readers())
    .await
    .unwrap();
    // The first is the empty order a new shop starts with.
    assert_eq!(sent, 1 + 4);
    use pos_application::queries::Shelf;
    let second = e.catalog.shelf(&e.ctx, Shelf::Quick, 2, 2).await.unwrap();
    let names: Vec<_> = second.products.iter().map(|p| p.name.as_str()).collect();
    assert_eq!((names, second.total), (vec!["Kiwi", "Avocado"], 5));
    // The other shelves stand by name.
    let all = e.catalog.shelf(&e.ctx, Shelf::All, 0, 3).await.unwrap();
    let names: Vec<_> = all.products.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Apple", "Avocado", "Banana"]);

    let mut cashier = e.ctx.clone();
    cashier.actor.as_mut().unwrap().role = Role::Cashier;
    assert!(matches!(
        e.catalog.arrange_quick(&cashier, &[]).await,
        Err(AppError::PermissionDenied(_))
    ));
}

/// CAT-012: a slip of the finger still finds the goods, and says that they are only alike.
#[tokio::test]
async fn a_misspelled_name_finds_what_was_meant() {
    use pos_application::queries::ProductFilter;
    let e = env().await;
    for (name, other) in [
        ("Munchee Lemon Puff biscuits", None),
        ("Coconut biscuits", None),
        ("Coconut oil 1L", Some("පොල් තෙල්")),
        ("Panadol 500mg", None),
        ("Samba rice", None),
    ] {
        let input = ProductInput {
            other_name: other.map(Into::into),
            ..product(&e, name, vec![variant(100, None, &[])])
        };
        e.catalog.create(&e.ctx, input).await.unwrap();
    }
    let found = async |typed: &str| -> (Vec<String>, Vec<MatchedBy>) {
        let hits = e.catalog.search(&e.ctx, typed, 10).await.unwrap();
        let mut names: Vec<String> = hits.iter().map(|h| h.name.clone()).collect();
        names.sort();
        let mut by: Vec<MatchedBy> = hits.iter().map(|h| h.matched_by).collect();
        by.dedup();
        (names, by)
    };
    let alike = vec![MatchedBy::Similar];
    assert_eq!(
        found("biscit").await,
        (
            vec!["Coconut biscuits".into(), "Munchee Lemon Puff biscuits".into()],
            alike.clone()
        )
    );
    // The word that is right stays as it is, and both have to be there.
    assert_eq!(
        found("cocnut biscuits").await,
        (vec!["Coconut biscuits".into()], alike.clone())
    );
    assert_eq!(
        found("panadl").await,
        (vec!["Panadol 500mg".into()], alike.clone())
    );
    assert_eq!(
        found("rise samba").await,
        (vec!["Samba rice".into()], alike.clone())
    );
    assert_eq!(
        found("තෙල්").await,
        (vec!["Coconut oil 1L".into()], vec![MatchedBy::Search])
    );
    // Spelled right: found as ever.
    assert_eq!(
        found("samba").await,
        (vec!["Samba rice".into()], vec![MatchedBy::Search])
    );
    // Numbers and other things are not guessed at.
    for typed in [
        "4791234567891",
        "501mg",
        "toothpaste",
        "biscit toothpaste",
        "\"",
        "xy",
    ] {
        assert_eq!(found(typed).await.0, Vec::<String>::new(), "{typed}");
    }
    // The product list forgives too.
    let filter = ProductFilter {
        query: "biscit".into(),
        ..Default::default()
    };
    let page = e.catalog.list(&e.ctx, &filter, 0, 1).await.unwrap();
    assert_eq!((page.total, page.rows.len()), (2, 1));
}

/// CAT-013: where a thing stands goes with it into search and the stock list.
#[tokio::test]
async fn goods_know_their_shelf() {
    use pos_application::reports::ReportQueries;
    let e = env().await;
    let mut v = variant(100, Some("RICE"), &["4791234567891"]);
    v.shelf = Some("  Aisle 3 ".into());
    let p = e
        .catalog
        .create(&e.ctx, product(&e, "Rice", vec![v.clone()]))
        .await
        .unwrap();
    assert_eq!(p.variants[0].shelf.as_deref(), Some("Aisle 3"));
    assert_eq!(e.store.product(p.id).await.unwrap().unwrap(), p);
    for typed in ["4791234567891", "RICE"] {
        let hit = e.store.lookup_code(typed).await.unwrap().unwrap();
        assert_eq!(hit.shelf.as_deref(), Some("Aisle 3"), "{typed}");
    }
    let hits = e.catalog.search(&e.ctx, "rice", 5).await.unwrap();
    assert_eq!(hits[0].shelf.as_deref(), Some("Aisle 3"));
    assert_eq!(
        e.store.stock_rows().await.unwrap()[0].shelf.as_deref(),
        Some("Aisle 3")
    );

    // Taken away again, and never too long.
    v.id = Some(p.variants[0].id);
    v.shelf = Some(" ".into());
    let p = e
        .catalog
        .update(&e.ctx, p.id, 1, product(&e, "Rice", vec![v.clone()]))
        .await
        .unwrap();
    assert_eq!(p.variants[0].shelf, None);
    v.shelf = Some("x".repeat(41));
    let refused = e
        .catalog
        .update(&e.ctx, p.id, 2, product(&e, "Rice", vec![v]))
        .await;
    assert!(
        matches!(refused, Err(AppError::Catalog(CatalogError::ShelfTooLong))),
        "{refused:?}"
    );
}

/// BAR-006: a barcode nobody knew goes onto a product the shop has, and scans from then on.
#[tokio::test]
async fn an_unknown_barcode_joins_a_product_the_shop_has() {
    let e = env().await;
    let p = e
        .catalog
        .create(
            &e.ctx,
            product(&e, "Milk 1L", vec![variant(480, None, &["4006381333931"])]),
        )
        .await
        .unwrap();
    let v = p.variants[0].id;
    let p = e
        .catalog
        .add_scanned_barcode(&e.ctx, p.id, v, " 4791234567891 ", None)
        .await
        .unwrap();
    let pack = Some(Quantity::from_milli(12_000));
    let p = e
        .catalog
        .add_scanned_barcode(&e.ctx, p.id, v, "5000159407236", pack)
        .await
        .unwrap();
    assert_eq!((p.version, p.variants[0].barcodes.len()), (3, 3));
    for (code, qty) in [
        ("4006381333931", 1_000),
        ("4791234567891", 1_000),
        ("5000159407236", 12_000),
    ] {
        let hit = e.store.lookup_code(code).await.unwrap().unwrap();
        assert_eq!((hit.variant_id, hit.scan_qty.milli()), (v, qty), "{code}");
    }
    let (says,): (String,) = sqlx::query_as(
        "SELECT metadata_json FROM audit_events WHERE action = 'catalog.barcode_added' ORDER BY rowid LIMIT 1",
    )
    .fetch_one(e.store.db().readers())
    .await
    .unwrap();
    assert!(
        says.contains("4791234567891") && says.contains("Milk 1L"),
        "{says}"
    );

    // Not twice, not somebody else's, and a pack of nothing is none.
    let other = e
        .catalog
        .create(
            &e.ctx,
            product(&e, "Tea", vec![variant(100, None, &["96385074"])]),
        )
        .await
        .unwrap();
    let add = async |code: &str, pack: Option<Quantity>| {
        e.catalog
            .add_scanned_barcode(&e.ctx, p.id, v, code, pack)
            .await
            .unwrap_err()
    };
    assert!(matches!(
        add("4791234567891", None).await,
        AppError::Catalog(CatalogError::DuplicateBarcode(_))
    ));
    assert!(matches!(
        add("96385074", None).await,
        AppError::Catalog(CatalogError::BarcodeTaken { owner, .. }) if owner == other.id
    ));
    assert!(matches!(
        add("5449000000996", Some(Quantity::ZERO)).await,
        AppError::Catalog(CatalogError::NotPositive(_))
    ));
    assert!(matches!(
        e.catalog
            .add_scanned_barcode(&e.ctx, p.id, other.variants[0].id, "5449000000996", None)
            .await,
        Err(AppError::Catalog(CatalogError::UnknownVariant(_)))
    ));
    let mut cashier = e.ctx.clone();
    cashier.actor.as_mut().unwrap().role = Role::Cashier;
    let asked = e
        .catalog
        .add_scanned_barcode(&cashier, p.id, v, "5449000000996", None)
        .await;
    assert!(matches!(asked, Err(AppError::ApprovalRequired(s)) if s.entity_id == "5449000000996"));
}

/// The sizes stand beside the bill as the shop wrote them, the first one first.
#[tokio::test]
async fn sizes_stand_in_the_order_they_were_written() {
    use pos_application::queries::Shelf;
    let e = env().await;
    let sizes = ["S", "M", "L", "XL"].map(|size| {
        let mut v = variant(100, None, &[]);
        v.options = BTreeMap::from([("Size".to_owned(), size.to_owned())]);
        v
    });
    e.catalog
        .create(&e.ctx, product(&e, "T-shirt", sizes.to_vec()))
        .await
        .unwrap();
    let page = e.catalog.shelf(&e.ctx, Shelf::All, 0, 10).await.unwrap();
    let labels: Vec<&str> = page.products[0]
        .variants
        .iter()
        .map(|v| v.label.as_str())
        .collect();
    assert_eq!(labels, ["S", "M", "L", "XL"]);
}
