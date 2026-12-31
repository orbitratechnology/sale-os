//! E06-T06a backend: the product list query (filters, paging, summary columns).

mod common;

use pos_application::catalog::CatalogService;
use pos_application::queries::{ProductFilter, ProductStatusFilter};
use pos_domain::catalog::{BarcodeInput, Product, ProductInput, ProductType, Unit, VariantInput};
use pos_domain::{ErrorCode, HasErrorCode, Money, Role};
use std::collections::BTreeMap;
use std::sync::Arc;

fn service(shop: &common::Shop) -> CatalogService {
    CatalogService {
        store: Arc::new(shop.store.clone()),
        catalog: Arc::new(shop.store.clone()),
    }
}

fn input(shop: &common::Shop, name: &str, ptype: ProductType, variants: Vec<VariantInput>) -> ProductInput {
    ProductInput {
        other_name: None,
        name: name.into(),
        description: None,
        category_id: None,
        product_type: ptype,
        unit: Unit::Ea,
        tax_category_id: shop.tax_category,
        quick_select: false,
        icon: None,
        colour: None,
        variants,
    }
}

fn variant(sku: &str, price: i64, barcode: Option<&str>) -> VariantInput {
    let mut v = VariantInput::simple(Money::from_minor(price));
    v.sku = Some(sku.into());
    v.barcodes = barcode.map(BarcodeInput::alias).into_iter().collect();
    v
}

/// A T-shirt in 3 sizes × 2 colours (E06-T02), plus simple products and one archived.
async fn catalogue(shop: &common::Shop) -> (CatalogService, Product) {
    let c = service(shop);
    let mut shirt_variants = Vec::new();
    for (i, size) in ["S", "M", "L"].iter().enumerate() {
        for colour in ["Red", "Blue"] {
            let mut v = variant(&format!("TEE-{size}-{colour}"), 1500 + i as i64 * 100, None);
            v.options = BTreeMap::from([("size".into(), (*size).into()), ("colour".into(), colour.into())]);
            shirt_variants.push(v);
        }
    }
    let shirt = c
        .create(
            &shop.owner,
            input(shop, "T-shirt", ProductType::Stock, shirt_variants),
        )
        .await
        .unwrap();
    c.create(
        &shop.owner,
        input(
            shop,
            "Coca-Cola 330ml",
            ProductType::Stock,
            vec![variant("COKE", 120, Some("5449000000996"))],
        ),
    )
    .await
    .unwrap();
    c.create(
        &shop.owner,
        input(
            shop,
            "Café latte",
            ProductType::NonStock,
            vec![variant("LATTE", 290, None)],
        ),
    )
    .await
    .unwrap();
    let old = c
        .create(
            &shop.owner,
            input(
                shop,
                "Discontinued mug",
                ProductType::Stock,
                vec![variant("MUG", 800, None)],
            ),
        )
        .await
        .unwrap();
    c.archive(&shop.owner, old.id, old.version).await.unwrap();
    (c, shirt)
}

fn names(page: &pos_application::queries::ProductPage) -> Vec<&str> {
    page.rows.iter().map(|r| r.name.as_str()).collect()
}

#[tokio::test]
async fn lists_active_products_by_name_with_summaries() {
    let shop = common::shop().await;
    let (c, shirt) = catalogue(&shop).await;
    let page = c
        .list(&shop.owner, &ProductFilter::default(), 0, 50)
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(names(&page), ["Café latte", "Coca-Cola 330ml", "T-shirt"]);
    let tee = &page.rows[2];
    assert_eq!(tee.product_id, shirt.id);
    assert_eq!(
        (tee.variant_count, tee.price_min.minor(), tee.price_max.minor()),
        (6, 1500, 1700)
    );
    assert_eq!(
        tee.sku.as_deref(),
        Some("TEE-S-Red"),
        "the default (first) variant's SKU"
    );
    let coke = &page.rows[1];
    assert_eq!((coke.barcode_count, coke.track_stock), (1, true));
    // A non-stock product never tracks stock (E06-T02).
    assert!(!page.rows[0].track_stock);
}

#[tokio::test]
async fn filters_by_text_status_and_stock_tracking_and_pages() {
    let shop = common::shop().await;
    let (c, _) = catalogue(&shop).await;
    let q = |query: &str| ProductFilter {
        query: query.into(),
        ..ProductFilter::default()
    };
    assert_eq!(
        names(&c.list(&shop.owner, &q("coca"), 0, 50).await.unwrap()),
        ["Coca-Cola 330ml"]
    );
    assert_eq!(
        names(&c.list(&shop.owner, &q("cafe"), 0, 50).await.unwrap()),
        ["Café latte"],
        "diacritics"
    );
    assert_eq!(
        names(&c.list(&shop.owner, &q("TEE-M"), 0, 50).await.unwrap()),
        ["T-shirt"],
        "SKU prefix"
    );
    assert_eq!(
        names(&c.list(&shop.owner, &q("5449000000996"), 0, 50).await.unwrap()),
        ["Coca-Cola 330ml"],
        "barcode"
    );
    assert_eq!(c.list(&shop.owner, &q("--"), 0, 50).await.unwrap().total, 0);

    let archived = ProductFilter {
        status: ProductStatusFilter::Archived,
        ..ProductFilter::default()
    };
    let page = c.list(&shop.owner, &archived, 0, 50).await.unwrap();
    assert_eq!(names(&page), ["Discontinued mug"]);
    assert!(page.rows[0].archived);
    let all = ProductFilter {
        status: ProductStatusFilter::All,
        ..ProductFilter::default()
    };
    assert_eq!(c.list(&shop.owner, &all, 0, 50).await.unwrap().total, 4);
    let untracked = ProductFilter {
        track_stock: Some(false),
        ..ProductFilter::default()
    };
    assert_eq!(
        names(&c.list(&shop.owner, &untracked, 0, 50).await.unwrap()),
        ["Café latte"]
    );

    let first = c
        .list(&shop.owner, &ProductFilter::default(), 0, 2)
        .await
        .unwrap();
    let second = c
        .list(&shop.owner, &ProductFilter::default(), 2, 2)
        .await
        .unwrap();
    assert_eq!(
        (first.total, names(&first), names(&second)),
        (3, vec!["Café latte", "Coca-Cola 330ml"], vec!["T-shirt"])
    );
}

#[tokio::test]
async fn every_role_can_view_the_list() {
    let shop = common::shop().await;
    let (c, _) = catalogue(&shop).await;
    let page = c
        .list(&shop.as_role(Role::Cashier), &ProductFilter::default(), 0, 1)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    // But only managers and owners edit.
    let err = c
        .create(
            &shop.as_role(Role::Cashier),
            input(&shop, "X", ProductType::Stock, vec![variant("X", 1, None)]),
        )
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::PermissionDenied);
}

/// E09-T04 (POS-002): the items beside the bill are active products by name, each with its
/// active variants, a page at a time: the quick ones, all of them, or a category with everything
/// below it.
#[tokio::test]
async fn the_shelf_pages_products_with_their_variants() {
    use pos_application::config::ConfigService;
    use pos_application::queries::Shelf;
    use std::collections::BTreeMap;
    let shop = common::shop().await;
    let catalog = service(&shop);
    let cfg = ConfigService {
        store: Arc::new(shop.store.clone()),
        config: Arc::new(shop.store.clone()),
    };
    let owner = &shop.owner;
    let drinks = cfg
        .save_category(owner, None, "Drinks", None, Default::default(), None)
        .await
        .unwrap();
    let bakery = cfg
        .save_category(owner, None, "Bakery", None, Default::default(), None)
        .await
        .unwrap();
    let make = |name: &str, cat: Option<pos_domain::CategoryId>, quick: bool, variants: Vec<VariantInput>| {
        let mut i = input(&shop, name, ProductType::Stock, variants);
        i.category_id = cat;
        i.quick_select = quick;
        i
    };
    for (name, cat) in [
        ("Tea", drinks.category_id),
        ("Coffee", drinks.category_id),
        ("Bun", bakery.category_id),
    ] {
        let p = make(
            name,
            Some(cat),
            true,
            vec![VariantInput::simple(Money::from_minor(150))],
        );
        catalog.create(owner, p).await.unwrap();
    }
    let sizes: Vec<VariantInput> = ["S", "L"]
        .iter()
        .map(|s| {
            let mut v = VariantInput::simple(Money::from_minor(if *s == "S" { 200 } else { 300 }));
            v.options = BTreeMap::from([("size".into(), (*s).into())]);
            v
        })
        .collect();
    catalog
        .create(owner, make("Smoothie", Some(drinks.category_id), true, sizes))
        .await
        .unwrap();
    catalog
        .create(
            owner,
            make(
                "Water",
                Some(drinks.category_id),
                false,
                vec![VariantInput::simple(Money::from_minor(90))],
            ),
        )
        .await
        .unwrap();
    let gone = catalog
        .create(
            owner,
            make(
                "Archived cake",
                Some(bakery.category_id),
                true,
                vec![VariantInput::simple(Money::from_minor(90))],
            ),
        )
        .await
        .unwrap();
    catalog.archive(owner, gone.id, gone.version).await.unwrap();

    // Milk sits one level down, and still belongs to Drinks.
    let dairy = cfg
        .save_category(
            owner,
            None,
            "Dairy",
            Some(drinks.category_id),
            Default::default(),
            None,
        )
        .await
        .unwrap();
    let milk = make(
        "Milk",
        Some(dairy.category_id),
        false,
        vec![VariantInput::simple(Money::from_minor(90))],
    );
    catalog.create(owner, milk).await.unwrap();
    cfg.save_category(owner, None, "Nothing in it", None, Default::default(), None)
        .await
        .unwrap();

    let names = |page: &pos_application::queries::ShelfPage| -> Vec<String> {
        page.products.iter().map(|p| p.name.clone()).collect()
    };
    let quick = catalog.shelf(owner, Shelf::Quick, 0, 48).await.unwrap();
    assert_eq!(
        names(&quick),
        ["Tea", "Coffee", "Bun", "Smoothie"],
        "marked and active only, in the order they were marked"
    );
    assert_eq!((quick.total, quick.quick), (4, 4));
    let tabs: Vec<&str> = quick.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(tabs, ["Bakery", "Drinks"], "top level, with something to sell");
    let counts: Vec<u32> = quick.categories.iter().map(|c| c.count).collect();
    assert_eq!(counts, [1, 5], "with what is in the categories under them");
    assert_eq!(
        quick.products[3].variants.len(),
        2,
        "both sizes, for the variant picker"
    );

    let all = catalog.shelf(owner, Shelf::All, 0, 48).await.unwrap();
    assert_eq!(names(&all), ["Bun", "Coffee", "Milk", "Smoothie", "Tea", "Water"]);
    assert_eq!((all.total, all.quick, all.all), (6, 4, 6));

    let on = Shelf::Category(drinks.category_id);
    let page1 = catalog.shelf(owner, on, 0, 3).await.unwrap();
    assert_eq!(page1.total, 5);
    assert_eq!(
        names(&page1),
        ["Coffee", "Milk", "Smoothie"],
        "a page counts products, not variants"
    );
    let page2 = catalog.shelf(owner, on, 3, 3).await.unwrap();
    assert_eq!(names(&page2), ["Tea", "Water"]);
}

/// CAT-010: what is chosen on a product or its category (or that category's parent) is what
/// every list shows, and a photo is this till's own: it changes no version and syncs nothing.
#[tokio::test]
async fn a_product_looks_the_way_it_was_chosen_everywhere() {
    use pos_application::config::ConfigService;
    use pos_application::queries::Shelf;
    use pos_domain::catalog::{Chosen, Glyph, Tint};
    let shop = common::shop().await;
    let catalog = service(&shop);
    let cfg = ConfigService {
        store: Arc::new(shop.store.clone()),
        config: Arc::new(shop.store.clone()),
    };
    let owner = &shop.owner;
    let look = async |id| {
        let page = catalog.shelf(owner, Shelf::All, 0, 10).await.unwrap();
        let tile = page.products.iter().find(|p| p.product_id == id).unwrap().clone();
        let row = catalog
            .list(owner, &ProductFilter::default(), 0, 10)
            .await
            .unwrap()
            .rows
            .into_iter()
            .find(|r| r.product_id == id)
            .unwrap();
        let found = catalog.lookup_code(owner, "SKU-1").await.unwrap().unwrap();
        assert_eq!(
            (tile.look, tile.variants[0].look, row.look),
            (found.look, found.look, found.look)
        );
        tile.look
    };

    let mut variant = VariantInput::simple(Money::from_minor(90));
    variant.sku = Some("SKU-1".into());
    let mut i = input(&shop, "Fresh milk", ProductType::Stock, vec![variant]);
    let food = cfg
        .save_category(owner, None, "Food", None, Default::default(), None)
        .await
        .unwrap();
    let dairy = cfg
        .save_category(
            owner,
            None,
            "Dairy",
            Some(food.category_id),
            Default::default(),
            None,
        )
        .await
        .unwrap();
    i.category_id = Some(dairy.category_id);
    let p = catalog.create(owner, i.clone()).await.unwrap();
    let l = look(p.id).await;
    assert_eq!(
        (l.icon, l.colour, l.photo),
        (Glyph::Milk, Tint::Blue, None),
        "from its name"
    );

    let gift = Chosen {
        icon: Some(Glyph::Gift),
        colour: Some(Tint::Green),
    };
    let saved = cfg
        .save_category(
            owner,
            Some(food.category_id),
            "Food",
            None,
            gift,
            Some(food.version),
        )
        .await
        .unwrap();
    assert_eq!((saved.icon, saved.colour), (gift.icon, gift.colour));
    let l = look(p.id).await;
    assert_eq!(
        (l.icon, l.colour),
        (Glyph::Gift, Tint::Green),
        "from the parent of its category"
    );

    i.icon = Some(Glyph::Water);
    i.variants[0].id = Some(p.variants[0].id);
    let p = catalog.update(owner, p.id, p.version, i).await.unwrap();
    assert_eq!(catalog.get(owner, p.id).await.unwrap(), p, "kept as chosen");
    let l = look(p.id).await;
    assert_eq!(
        (l.icon, l.colour),
        (Glyph::Water, Tint::Blue),
        "its own choice comes first"
    );

    // Photos.
    let outbox = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM outbox_events")
            .fetch_one(shop.store.db().readers())
            .await
            .unwrap()
    };
    let pending = outbox().await;
    let shot = vec![7u8; 500];
    catalog.set_photo(owner, p.id, Some(shot.clone())).await.unwrap();
    assert_eq!(catalog.photo(owner, p.id).await.unwrap(), Some(shot));
    let first = look(p.id).await.photo.unwrap().taken_at;
    catalog
        .set_photo(owner, p.id, Some(vec![8u8; 500]))
        .await
        .unwrap();
    assert!(
        look(p.id).await.photo.unwrap().taken_at > first,
        "a new photo has a new number"
    );
    assert_eq!(catalog.get(owner, p.id).await.unwrap().version, p.version);
    catalog.set_photo(owner, p.id, None).await.unwrap();
    assert_eq!(
        (catalog.photo(owner, p.id).await.unwrap(), look(p.id).await.photo),
        (None, None)
    );
    assert_eq!(outbox().await, pending);
    let cashier = shop.as_role(Role::Cashier);
    let err = catalog.set_photo(&cashier, p.id, None).await.unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::PermissionDenied);
}
