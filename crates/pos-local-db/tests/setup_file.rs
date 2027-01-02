//! The shop setup file (ADR-044): what one shop chose, in the next shop; nothing that is that shop's
//! alone; all or nothing; and files that are none.

mod common;

use pos_application::catalog::CatalogService;
use pos_application::config::{ConfigService, RateInput, TaxCategoryInput};
use pos_application::context::{AppError, CommandContext};
use pos_application::settings::SettingsService;
use pos_application::setup::{CreateWorkspace, SetupService, Workspace};
use pos_application::shop_setup::{SetupFile, SetupFileError, ShopSetup, ShopSetupService};
use pos_domain::access::Role;
use pos_domain::catalog::config::BusinessProfile;
use pos_domain::catalog::{
    BarcodeInput, BarcodeQualifier, Chosen, Glyph, Product, ProductInput, ProductType, Tint, Unit,
    VariantInput,
};
use pos_domain::deals::{DealInput, DealItem, Offer};
use pos_domain::staff::Pin;
use pos_domain::{Money, Quantity, RatePpm, Timestamp, UuidV7Generator};
use pos_local_db::{DbOptions, LocalDb, SqliteStore, setup_file};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// A JPEG as far as its first bytes say.
fn photo(n: u8) -> Vec<u8> {
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0];
    jpeg.extend((0..2_000_u32).map(|i| (i % 251) as u8 ^ n));
    jpeg
}

fn m(minor: i64) -> Money {
    Money::from_minor(minor)
}

struct Of {
    store: Arc<SqliteStore>,
    ctx: CommandContext,
}

impl Of {
    fn config(&self) -> ConfigService {
        ConfigService {
            store: self.store.clone(),
            config: self.store.clone(),
        }
    }

    fn catalog(&self) -> CatalogService {
        CatalogService {
            store: self.store.clone(),
            catalog: self.store.clone(),
        }
    }

    async fn set(&self, key: &str, value: Value) {
        let s = SettingsService {
            store: self.store.clone(),
            settings: self.store.clone(),
        };
        let version = s.list(&self.ctx).await.unwrap();
        let version = version.iter().find(|v| v.def.key == key).unwrap().version;
        s.update(&self.ctx, key, value, version).await.unwrap();
    }

    async fn describe(&self, costs: bool) -> (ShopSetup, Vec<pos_domain::ProductId>) {
        ShopSetupService {
            config: self.store.clone(),
            settings: self.store.clone(),
            catalog: self.store.clone(),
        }
        .describe(&self.ctx, "1.2.3", costs)
        .await
        .unwrap()
    }

    async fn save(&self, path: &Path, costs: bool) -> ShopSetup {
        let (setup, listed) = self.describe(costs).await;
        let mut out = setup_file::Writer::create(path, &setup).unwrap();
        for (at, id) in (0..).zip(listed) {
            if let Some(jpeg) = self.catalog().photo(&self.ctx, id).await.unwrap() {
                out.photo(at, &jpeg).unwrap();
            }
        }
        out.finish().unwrap();
        setup
    }
}

/// A shop with something of everything that goes along, and of everything that must not.
async fn full(shop: &common::Shop) -> Of {
    let s = Of {
        store: Arc::new(shop.store.clone()),
        ctx: shop.owner.clone(),
    };
    let (config, catalog) = (s.config(), s.catalog());
    let ctx = &s.ctx;
    let p = config.business_profile(ctx).await.unwrap();
    config
        .save_business_profile(
            ctx,
            &BusinessProfile {
                name: "Zebra Stores".into(),
                legal_name: Some("Zebra Holdings".into()),
                tax_registration_no: Some("987654321".into()),
                address_lines: vec!["77 Giraffe Road".into()],
                phone: Some("0771234567".into()),
                email: Some("zebra@example.com".into()),
                register_name: "Lion till".into(),
            },
            p.business.version,
            p.register.version,
        )
        .await
        .unwrap();
    s.set("business.kind", json!("restaurant")).await;
    s.set("brand.colour", json!("#aa3311")).await;
    s.set("orders.tables", json!(["1", "2", "Garden"])).await;
    s.set("receipt.paper_width_mm", json!(58)).await;
    s.set("receipt.header_lines", json!(["Zebra Stores, 77 Giraffe Road"]))
        .await;
    s.set("receipt.footer_lines", json!(["Call 0771234567"])).await;
    s.set("display.greeting", json!(["Welcome to Zebra Stores"]))
        .await;
    s.set("payments.qr_code", json!("00020101021126SECRETBANKCODE"))
        .await;

    let low = config
        .save_rate(
            ctx,
            None,
            RateInput {
                name: "Low".into(),
                rate: RatePpm::new(50_000).unwrap(),
                from: Some("2026-02-01".parse().unwrap()),
                to: None,
            },
            None,
        )
        .await
        .unwrap();
    let reduced = config
        .save_tax_category(
            ctx,
            None,
            TaxCategoryInput {
                name: "Reduced".into(),
                rates: vec![low.tax_rate_id],
                is_default: false,
            },
            None,
        )
        .await
        .unwrap();
    let look = Chosen {
        icon: Some(Glyph::ALL[3]),
        colour: Some(Tint::Blue),
    };
    // Made before the one it goes into.
    let hot = config
        .save_category(ctx, None, "Hot", None, look, None)
        .await
        .unwrap();
    let drinks = config
        .save_category(ctx, None, "Drinks", None, Chosen::default(), None)
        .await
        .unwrap();
    config
        .save_category(
            ctx,
            Some(hot.category_id),
            "Hot",
            Some(drinks.category_id),
            look,
            Some(1),
        )
        .await
        .unwrap();
    let gone = config
        .save_category(ctx, None, "Put away", None, Chosen::default(), None)
        .await
        .unwrap();
    s.set("orders.extras_category", json!(drinks.category_id)).await;

    let product = |name: &str, tax, category, variants| ProductInput {
        name: name.into(),
        other_name: None,
        description: None,
        category_id: category,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: tax,
        quick_select: false,
        icon: None,
        colour: None,
        variants,
    };
    let size = |size: &str, price, sku: &str, code: Option<&str>| VariantInput {
        sku: Some(sku.into()),
        options: BTreeMap::from([("Size".into(), size.into())]),
        cost: Some(m(price / 2)),
        wholesale_price: Some(m(price - 10)),
        low_stock_threshold: Some(Quantity::from_milli(4_000)),
        shelf: Some("A3".into()),
        barcodes: code.map(BarcodeInput::alias).into_iter().collect(),
        ..VariantInput::simple(m(price))
    };
    let mut tea = product(
        "Tea",
        reduced.tax_category_id,
        Some(hot.category_id),
        vec![
            size("S", 300, "TEA-S", Some("4006381333931")),
            size("L", 450, "TEA-L", None),
        ],
    );
    tea.quick_select = true;
    tea.other_name = Some("තේ".into());
    tea.icon = Some(Glyph::ALL[0]);
    tea.variants[1].barcodes.push(BarcodeInput {
        raw: "BOX-OF-12".into(),
        symbology_hint: None,
        qualifier: BarcodeQualifier::Pack,
        pack_qty: Quantity::from_milli(12_000),
    });
    let tea = catalog.create(ctx, tea).await.unwrap();
    catalog.set_photo(ctx, tea.id, Some(photo(1))).await.unwrap();
    let mut cake = product(
        "Cake",
        shop.tax_category,
        Some(gone.category_id),
        vec![VariantInput::simple(m(500))],
    );
    cake.quick_select = true;
    let cake = catalog.create(ctx, cake).await.unwrap();
    let old = catalog
        .create(
            ctx,
            product(
                "Old stock",
                shop.tax_category,
                None,
                vec![VariantInput::simple(m(1))],
            ),
        )
        .await
        .unwrap();
    catalog.archive(ctx, old.id, 1).await.unwrap();
    config.archive_category(ctx, gone.category_id, 1).await.unwrap();
    catalog.arrange_quick(ctx, &[tea.id, cake.id]).await.unwrap();
    let deal = |name: &str, offer, products: &[&Product]| DealInput {
        name: name.into(),
        offer,
        items: products
            .iter()
            .map(|p| DealItem {
                product_id: p.id,
                quantity: 1,
            })
            .collect(),
        first_day: None,
        last_day: Some("2027-03-01".parse().unwrap()),
        active: true,
    };
    let set = Offer::Set { price: m(700) };
    config
        .save_deal(ctx, None, deal("Tea and cake", set, &[&tea, &cake]), None)
        .await
        .unwrap();
    // It holds no more without what was put away.
    config
        .save_deal(ctx, None, deal("Gone", set, &[&tea, &old]), None)
        .await
        .unwrap();
    s
}

fn next_shop(name: &str) -> CreateWorkspace {
    CreateWorkspace {
        business_name: name.into(),
        shop_kind: None,
        colour: None,
        legal_name: None,
        address: json!({}),
        phone: None,
        email: None,
        // What the file says counts.
        country_code: "US".into(),
        timezone: "Asia/Colombo".into(),
        currency_code: "USD".into(),
        prices_include_tax: false,
        location_name: "Main".into(),
        register_name: "Till 1".into(),
        owner_name: "Ama".into(),
        owner_pin: Pin::parse("4321").unwrap(),
        tax_rates: Vec::new(),
    }
}

async fn start(dir: &Path, like: &common::Shop, file: SetupFile) -> Result<(Of, Workspace), AppError> {
    let store = Arc::new(SqliteStore::new(
        LocalDb::open(&DbOptions::in_dir(dir)).await.unwrap(),
    ));
    let made = SetupService {
        store: store.clone(),
        setup: store.clone(),
        hasher: like.hasher.clone(),
        clock: like.clock.clone(),
        ids: Arc::new(UuidV7Generator),
    }
    .create_from_file(next_shop("Second"), &file)
    .await;
    let mut ctx = like.as_role(Role::Owner);
    match made {
        Ok(ws) => {
            ctx.register = ws.register.clone();
            ctx.actor.as_mut().unwrap().user_id = ws.owner_user_id;
            Ok((Of { store, ctx }, ws))
        }
        Err(e) => {
            let left: i64 = sqlx::query_scalar(
                "SELECT (SELECT count(*) FROM businesses) + (SELECT count(*) FROM products) + (SELECT count(*) FROM outbox_events)",
            )
            .fetch_one(store.db().readers())
            .await
            .unwrap();
            assert_eq!(left, 0, "something of a shop that was not made");
            Err(e)
        }
    }
}

#[tokio::test]
async fn the_next_shop_is_set_up_as_this_one() {
    let shop = common::shop().await;
    let first = full(&shop).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("setup.zip");
    let setup = first.save(&path, true).await;
    assert_eq!(setup.products.len(), 2);
    assert_eq!(setup.deals.len(), 1);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "only the file is left"
    );

    let file = setup_file::read(&path).unwrap();
    assert_eq!(file.setup, setup);
    file.check(&UuidV7Generator, Timestamp::from_millis(0)).unwrap();
    let counts = file.counts();
    assert_eq!((counts.products, counts.photos, counts.categories), (2, 1, 2));
    assert!(counts.costs);

    let to = tempfile::tempdir().unwrap();
    let (second, _) = start(to.path(), &shop, file.clone()).await.unwrap();
    // Written down again it is the same, photos and all.
    let again = to.path().join("again.zip");
    let mut setup_again = second.save(&again, true).await;
    // Where the next shop is counts for its clock.
    assert_eq!(setup_again.timezone, "Asia/Colombo");
    setup_again.timezone.clone_from(&setup.timezone);
    assert_eq!(setup_again, setup);
    assert_eq!(setup_file::read(&again).unwrap().photos, file.photos);

    let b = second
        .config()
        .business_profile(&second.ctx)
        .await
        .unwrap()
        .business;
    assert_eq!((b.name.as_str(), b.currency.code.as_str()), ("Second", "GBP"));
    assert_eq!(b.tax_registration_no, None);
    let (quick, _) = pos_application::queries::CatalogQueries::quick_order(second.store.as_ref())
        .await
        .unwrap();
    let names = |ids: Vec<_>| async {
        let mut out = Vec::new();
        for id in ids {
            out.push(second.catalog().get(&second.ctx, id).await.unwrap().name);
        }
        out
    };
    assert_eq!(names(quick).await, ["Tea", "Cake"]);
    // The till works with it: a code is found, and everything waits to be sent.
    let hit = second
        .catalog()
        .lookup_code(&second.ctx, "4006381333931")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hit.price, m(300));
    let (products, events): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM products), (SELECT count(*) FROM outbox_events WHERE event_type = 'product.upserted')",
    )
    .fetch_one(second.store.db().readers())
    .await
    .unwrap();
    assert_eq!((products, events), (2, 2));
}

/// The name, address, numbers, bank code, people and drawer of a shop stay its own, and what its goods
/// cost unless the owner says so.
#[tokio::test]
async fn nothing_of_the_shop_itself_is_in_it() {
    let shop = common::shop().await;
    let first = full(&shop).await;
    let (setup, _) = first.describe(false).await;
    let text = serde_json::to_string(&setup).unwrap();
    for private in [
        "Zebra",
        "Giraffe",
        "Lion",
        "987654321",
        "0771234567",
        "example.com",
        "SECRETBANKCODE",
        "Olu",
        "argon2",
        "\"cost\":",
    ] {
        assert!(!text.contains(private), "{private} is in the file");
    }
    // No id of the first shop either: nothing ties the two together.
    for id in [
        first.ctx.register.business_id.to_string(),
        first.ctx.register.register_id.to_string(),
        shop.tax_category.to_string(),
    ] {
        assert!(!text.contains(&id));
    }
    let (with, _) = first.describe(true).await;
    assert!(serde_json::to_string(&with).unwrap().contains("\"cost\":150"));
}

#[tokio::test]
async fn only_the_owner_writes_it_down() {
    let shop = common::shop().await;
    let mut s = full(&shop).await;
    for role in [Role::Cashier, Role::Manager] {
        s.ctx = shop.as_role(role);
        let service = ShopSetupService {
            config: s.store.clone(),
            settings: s.store.clone(),
            catalog: s.store.clone(),
        };
        assert!(service.describe(&s.ctx, "1", false).await.is_err());
    }
}

#[tokio::test]
async fn a_file_that_does_not_hold_together_leaves_nothing_behind() {
    let shop = common::shop().await;
    let first = full(&shop).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("setup.zip");
    first.save(&path, false).await;
    let whole = std::fs::read(&path).unwrap();
    let read = |bytes: &[u8]| {
        let at = dir.path().join("bad.zip");
        std::fs::write(&at, bytes).unwrap();
        setup_file::read(&at)
    };
    assert!(read(&whole).is_ok());

    // Cut off anywhere, or with any byte changed, it is never taken for a whole one with other things
    // in it.
    for n in (0..whole.len()).step_by(97) {
        assert!(read(&whole[..n]).is_err(), "cut off after {n}");
    }
    let good = setup_file::read(&path).unwrap();
    for n in (0..whole.len()).step_by(61) {
        let mut bytes = whole.clone();
        bytes[n] ^= 0x5a;
        if let Ok(f) = read(&bytes) {
            assert_eq!(f.setup, good.setup, "byte {n}");
            assert!(
                f.photos.values().all(|p| good.photos.values().any(|g| g == p)),
                "byte {n}"
            );
        }
    }
    for other in [
        &b""[..],
        b"not a file of ours",
        b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    ] {
        assert_eq!(read(other), Err(SetupFileError::NotOurs));
    }

    // One whose parts are whole and do not fit together makes no shop.
    let mut wrong = good;
    wrong.setup.products[0].tax_category = 99;
    let to = tempfile::tempdir().unwrap();
    assert!(start(to.path(), &shop, wrong).await.is_err());
}

/// A file made to fill the memory says so many bytes that it is not unpacked at all, or has more in it
/// than it says.
#[test]
fn a_file_cannot_fill_the_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bomb.zip");
    let zip = |says: u32| {
        use std::io::Write;
        let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        packed.write_all(&vec![b' '; 40_000_000]).unwrap();
        let packed = packed.finish().unwrap();
        let sizes = [0, u32::try_from(packed.len()).unwrap(), says]
            .map(u32::to_le_bytes)
            .concat();
        let name = b"setup.json";
        let mut out = b"PK\x03\x04\x14\0\0\0\x08\0\0\0\0\0".to_vec();
        out.extend(&sizes);
        out.extend([name.len() as u8, 0, 0, 0]);
        out.extend(name);
        out.extend(&packed);
        let at = u32::try_from(out.len()).unwrap();
        let mut entry = b"PK\x01\x02\x14\0\x14\0\0\0\x08\0\0\0\0\0".to_vec();
        entry.extend(&sizes);
        entry.extend([name.len() as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        entry.extend([0; 4]);
        entry.extend(name);
        out.extend(&entry);
        out.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        out.extend(u32::try_from(entry.len()).unwrap().to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    };
    std::fs::write(&path, zip(u32::MAX)).unwrap();
    assert_eq!(setup_file::read(&path), Err(SetupFileError::TooLarge));
    std::fs::write(&path, zip(100)).unwrap();
    assert!(matches!(setup_file::read(&path), Err(SetupFileError::Damaged(_))));
}
