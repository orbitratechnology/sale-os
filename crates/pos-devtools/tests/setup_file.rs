//! The setup file of a large shop (ADR-044): 5,000 items on 4,200 products, each with a photo.

use pos_application::auth::Argon2PinHasher;
use pos_application::config::ConfigQueries;
use pos_application::context::{Actor, CommandContext};
use pos_application::queries::SetupQueries;
use pos_application::setup::{CreateWorkspace, SetupService};
use pos_application::shop_setup::ShopSetupService;
use pos_devtools::{Profile, seed};
use pos_domain::access::Role;
use pos_domain::staff::Pin;
use pos_domain::{SessionId, SystemClock, UserId, UuidV7Generator};
use pos_local_db::{DbOptions, LocalDb, SqliteStore, setup_file};
use std::sync::Arc;
use std::time::Instant;

/// As large as a real one, and as hard to pack.
fn photo(n: u32) -> Vec<u8> {
    let mut x = n.wrapping_mul(2_654_435_761) | 1;
    let noise = std::iter::repeat_with(move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    });
    [0xff, 0xd8, 0xff, 0xe0]
        .into_iter()
        .chain(noise.take(20_000))
        .collect()
}

#[tokio::test]
async fn a_large_shop_goes_along_with_all_its_photos() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), Profile::Shop5k, 1).await.unwrap();
    let open = async |dir| {
        Arc::new(SqliteStore::new(
            LocalDb::open(&DbOptions::in_dir(dir)).await.unwrap(),
        ))
    };
    let store = open(dir.path()).await;
    let ctx = CommandContext {
        register: store.register_context().await.unwrap().unwrap(),
        actor: Some(Actor {
            user_id: UserId::generate(&UuidV7Generator),
            role: Role::Owner,
            session_id: SessionId::generate(&UuidV7Generator),
        }),
        clock: Arc::new(SystemClock),
        ids: Arc::new(UuidV7Generator),
        approval: None,
    };
    let service = ShopSetupService {
        config: store.clone(),
        settings: store.clone(),
        catalog: store.clone(),
    };
    let began = Instant::now();
    let (setup, listed) = service.describe(&ctx, "1", false).await.unwrap();
    let path = dir.path().join("setup.zip");
    let mut out = setup_file::Writer::create(&path, &setup).unwrap();
    for at in (0..).take(listed.len()) {
        out.photo(at, &photo(at)).unwrap();
    }
    let photos = out.finish().unwrap();
    let written = began.elapsed();
    assert!(photos > 4_000, "{photos}");
    let size = std::fs::metadata(&path).unwrap().len();

    let began = Instant::now();
    let file = setup_file::read(&path).unwrap();
    file.check(&UuidV7Generator, ctx.now()).unwrap();
    let read = began.elapsed();
    assert_eq!(file.photos[&7], photo(7));

    let to = tempfile::tempdir().unwrap();
    let next = open(to.path()).await;
    let began = Instant::now();
    SetupService {
        store: next.clone(),
        setup: next.clone(),
        hasher: Arc::new(Argon2PinHasher::with_params(256, 1, 1)),
        clock: Arc::new(SystemClock),
        ids: Arc::new(UuidV7Generator),
    }
    .create_from_file(
        CreateWorkspace {
            business_name: "Second".into(),
            shop_kind: None,
            colour: None,
            legal_name: None,
            address: serde_json::json!({}),
            phone: None,
            email: None,
            country_code: "LK".into(),
            timezone: "Asia/Colombo".into(),
            currency_code: "LKR".into(),
            prices_include_tax: true,
            location_name: "Main".into(),
            register_name: "Till 1".into(),
            owner_name: "Ama".into(),
            owner_pin: Pin::parse("4321").unwrap(),
            tax_rates: Vec::new(),
        },
        &file,
    )
    .await
    .unwrap();
    let made = began.elapsed();
    println!(
        "{photos} products with photos, {} MB: written in {written:?}, read in {read:?}, the shop made in {made:?}",
        size / 1_000_000
    );
    let (products, kept): (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM products), (SELECT count(*) FROM product_photos)")
            .fetch_one(next.db().readers())
            .await
            .unwrap();
    assert_eq!((products, kept), (i64::from(photos), i64::from(photos)));
    let categories = next.all_categories().await.unwrap().len();
    assert_eq!(categories, setup.categories.len());
}
