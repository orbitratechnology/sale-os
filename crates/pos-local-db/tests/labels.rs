//! CAT-014: price labels, numbers for goods without a barcode, and the paper they go to.

mod common;

use pos_application::catalog::CatalogService;
use pos_application::context::AppError;
use pos_application::labels::{LabelOrder, LabelService};
use pos_application::queries::CatalogQueries;
use pos_device_ports::PrintResult;
use pos_device_virtual::printer::VirtualPrinter;
use pos_domain::catalog::{BarcodeInput, Product, ProductInput, ProductType, Unit, VariantInput};
use pos_domain::{Money, Role, VariantId};
use pos_receipts::labels::LabelPaper;
use std::collections::BTreeMap;
use std::sync::Arc;

struct Till {
    shop: common::Shop,
    catalog: CatalogService,
    labels: LabelService,
}

async fn till() -> Till {
    let shop = common::shop().await;
    let s = Arc::new(shop.store.clone());
    let printer = Arc::new(VirtualPrinter::new(shop._dir.path().join("paper")));
    Till {
        catalog: CatalogService {
            store: s.clone(),
            catalog: s.clone(),
        },
        labels: LabelService {
            store: s.clone(),
            labels: s.clone(),
            catalog: s.clone(),
            carts: s.clone(),
            setup: s.clone(),
            receipts: s,
            printer,
        },
        shop,
    }
}

impl Till {
    async fn product(&self, name: &str, unit: Unit, sizes: &[(&str, Option<&str>)]) -> Product {
        let variants = sizes
            .iter()
            .map(|(size, code)| {
                let mut v = VariantInput::simple(Money::from_minor(125_000));
                if !size.is_empty() {
                    v.options = BTreeMap::from([("Size".to_owned(), (*size).to_owned())]);
                }
                v.barcodes = code.iter().map(|c| BarcodeInput::alias(c)).collect();
                v
            })
            .collect();
        self.catalog
            .create(
                &self.shop.owner,
                ProductInput {
                    name: name.into(),
                    other_name: Some("සම්බා".into()),
                    description: None,
                    category_id: None,
                    product_type: ProductType::Stock,
                    unit,
                    tax_category_id: self.shop.tax_category,
                    quick_select: false,
                    icon: None,
                    colour: None,
                    variants,
                },
            )
            .await
            .unwrap()
    }

    async fn code(&self, variant: VariantId) -> Option<String> {
        let items = self.labels.items(&self.shop.owner, &[variant]).await.unwrap();
        items[0].barcode.clone()
    }
}

fn order(items: Vec<(VariantId, u32)>, give_numbers: bool) -> LabelOrder {
    LabelOrder {
        items,
        price: true,
        other_name: true,
        give_numbers,
    }
}

#[tokio::test]
async fn goods_without_a_barcode_get_numbers_that_scan() {
    let t = till().await;
    let owner = &t.shop.owner;
    let shirt = t
        .product(
            "T-shirt",
            Unit::Ea,
            &[("S", None), ("M", None), ("L", Some("4006381333931"))],
        )
        .await;
    let candle = t.product("Candle", Unit::Ea, &[("", None)]).await;
    let without: Vec<String> = t
        .labels
        .without_barcode(owner)
        .await
        .unwrap()
        .into_iter()
        .map(|i| format!("{} {}", i.name, i.label).trim().to_owned())
        .collect();
    assert_eq!(without, ["Candle", "T-shirt S", "T-shirt M"]);

    let all: Vec<(VariantId, u32)> = shirt
        .variants
        .iter()
        .chain(&candle.variants)
        .map(|v| (v.id, 2))
        .collect();
    // Without leave to number them they print without bars, and nothing changes.
    let (pdf, given) = t
        .labels
        .pdf(owner, &order(all.clone(), false), LabelPaper::Sheet24, 0)
        .await
        .unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert_eq!((given, t.code(candle.variants[0].id).await), (0, None));

    let (_, given) = t
        .labels
        .pdf(owner, &order(all.clone(), true), LabelPaper::Roll50x25, 0)
        .await
        .unwrap();
    assert_eq!(given, 3);
    let mut codes = Vec::new();
    for (variant, _) in &all {
        let code = t.code(*variant).await.unwrap();
        // It scans to the very size it is on.
        let hit = t.shop.store.lookup_code(&code).await.unwrap().unwrap();
        assert_eq!(hit.variant_id, *variant);
        codes.push(code);
    }
    let own: Vec<&String> = codes.iter().filter(|c| c.starts_with("2901")).collect();
    assert_eq!((own.len(), codes[2].as_str()), (3, "4006381333931"));
    // One change of the product, however many of its sizes got a number.
    assert_eq!(t.shop.store.product(shirt.id).await.unwrap().unwrap().version, 2);
    // Once is enough.
    let (_, given) = t
        .labels
        .pdf(owner, &order(all, true), LabelPaper::Roll50x25, 0)
        .await
        .unwrap();
    assert_eq!(given, 0);

    // A number is never given twice, also when its first owner has gone.
    t.catalog.archive(owner, candle.id, 2).await.unwrap();
    let soap = t.product("Soap", Unit::Ea, &[("", None)]).await;
    t.labels
        .pdf(
            owner,
            &order(vec![(soap.variants[0].id, 1)], true),
            LabelPaper::Sheet65,
            64,
        )
        .await
        .unwrap();
    let new = t.code(soap.variants[0].id).await.unwrap();
    assert!(!codes.contains(&new), "{new} in {codes:?}");
}

#[tokio::test]
async fn labels_come_out_of_the_receipt_printer() {
    let t = till().await;
    let owner = &t.shop.owner;
    let rice = t
        .product("Samba rice", Unit::Kg, &[("", Some("4791234567891"))])
        .await;
    let v = rice.variants[0].id;
    let (result, _) = t.labels.print(owner, &order(vec![(v, 3)], false)).await.unwrap();
    assert_eq!(result, PrintResult::Printed);
    let paper = t.shop._dir.path().join("paper");
    let job = std::fs::read_dir(paper)
        .unwrap()
        .map(|f| f.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "bin"))
        .map(|p| std::fs::read(p).unwrap())
        .unwrap();
    let says = pos_receipts::printer::decode(&job, pos_receipts::Dialect::EscPos, &[]);
    assert_eq!(says.matches("Samba rice").count(), 3, "{says}");
    assert_eq!(says.matches("CUT").count(), 3, "{says}");
    assert!(says.contains("GBP 1,250.00") && says.contains("/ kg"), "{says}");
    assert_eq!(says.matches("SIZE 2x2").count(), 3, "{says}");

    // Too many for it, or none at all.
    for n in [201, 0] {
        let refused = t.labels.print(owner, &order(vec![(v, n)], false)).await;
        assert!(
            matches!(refused, Err(AppError::Validation(..))),
            "{n}: {refused:?}"
        );
    }
    // A cashier prints labels too, but does not number goods.
    let mut cashier = owner.clone();
    cashier.actor.as_mut().unwrap().role = Role::Cashier;
    assert!(t.labels.print(&cashier, &order(vec![(v, 1)], true)).await.is_ok());
    let soap = t.product("Soap", Unit::Ea, &[("", None)]).await;
    let refused = t
        .labels
        .print(&cashier, &order(vec![(soap.variants[0].id, 1)], true))
        .await;
    assert!(
        matches!(refused, Err(AppError::PermissionDenied(_))),
        "{refused:?}"
    );
}
