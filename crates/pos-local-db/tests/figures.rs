//! The owner's figures against a real database: the VAT of a period and its tax invoices (REP-009),
//! what to order (INV-012), and a service charge or a levy that changes on a day.

mod common;

use pos_application::cart::CartService;
use pos_application::catalog::CatalogService;
use pos_application::checkout::{CheckoutService, CompleteSale};
use pos_application::config::{ConfigService, RateInput, TaxCategoryInput};
use pos_application::export::{Dataset, ExportService};
use pos_application::ordering::OrderingService;
use pos_application::reports::{OrderFor, ReportService, VatReport};
use pos_application::returns::{CreateReturn, ReturnService};
use pos_application::settings::SettingsService;
use pos_application::stock::StockService;
use pos_application::tax_invoice::{Purchaser, TaxInvoiceService};
use pos_device_virtual::printer::VirtualPrinter;
use pos_domain::cart::AddVia;
use pos_domain::catalog::{ProductInput, ProductType, Unit, VariantInput};
use pos_domain::returns::{Disposition, ReturnLineRequest, ReturnReason};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::stock_docs::{DocumentDraft, DocumentLine, DocumentType};
use pos_domain::{BusinessDate, Money, Quantity, RatePpm, SaleId, TaxCategoryId, VariantId};
use serde_json::{Value, json};
use std::sync::Arc;

/// 2026-01-01, a Thursday, in London.
const DAY: i64 = 24 * 60 * 60 * 1000;

struct Desk {
    shop: common::Shop,
    carts: Arc<CartService>,
}

impl Desk {
    /// A live shop, VAT 20% in its prices, that sells without a drawer.
    async fn live() -> Self {
        let shop = common::shop().await;
        let a = Arc::new(shop.store.clone());
        let desk = Self {
            carts: Arc::new(CartService::new(a.clone(), a.clone(), a)),
            shop,
        };
        desk.exec("UPDATE device_identity SET mode = 'live'").await;
        desk.set("cash.require_session_for_sale", json!(false)).await;
        desk
    }

    fn a(&self) -> Arc<pos_local_db::SqliteStore> {
        Arc::new(self.shop.store.clone())
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql)
            .execute(self.shop.store.db().writer())
            .await
            .unwrap();
    }

    fn settings(&self) -> SettingsService {
        SettingsService {
            store: self.a(),
            settings: self.a(),
        }
    }

    /// What the owner sees.
    async fn setting(&self, key: &str) -> (Value, u64) {
        let all = self.settings().list(&self.shop.owner).await.unwrap();
        let s = all.into_iter().find(|s| s.def.key == key).unwrap();
        (s.value, s.version)
    }

    async fn set(&self, key: &str, value: Value) {
        let (_, version) = self.setting(key).await;
        self.settings()
            .update(&self.shop.owner, key, value, version)
            .await
            .unwrap();
    }

    /// A tax category with these rates.
    async fn taxed(&self, name: &str, rates_ppm: &[u32]) -> TaxCategoryId {
        let config = ConfigService {
            store: self.a(),
            config: self.a(),
        };
        let mut rates = Vec::new();
        for (n, ppm) in rates_ppm.iter().enumerate() {
            let rate = RateInput {
                name: if n == 0 {
                    name.into()
                } else {
                    format!("{name} {n}")
                },
                rate: RatePpm::new(*ppm).unwrap(),
                from: None,
                to: None,
            };
            rates.push(
                config
                    .save_rate(&self.shop.owner, None, rate, None)
                    .await
                    .unwrap()
                    .tax_rate_id,
            );
        }
        let category = TaxCategoryInput {
            name: name.into(),
            rates,
            is_default: false,
        };
        config
            .save_tax_category(&self.shop.owner, None, category, None)
            .await
            .unwrap()
            .tax_category_id
    }

    async fn product(&self, name: &str, minor: i64, tax: TaxCategoryId, low_at: Option<i64>) -> VariantId {
        let mut v = VariantInput::simple(Money::from_minor(minor));
        v.low_stock_threshold = low_at.map(|n| Quantity::from_milli(n * 1000));
        v.cost = Some(Money::from_minor(minor / 2));
        let input = ProductInput {
            other_name: None,
            name: name.into(),
            description: None,
            category_id: None,
            product_type: ProductType::Stock,
            unit: Unit::Ea,
            tax_category_id: tax,
            quick_select: false,
            icon: None,
            colour: None,
            variants: vec![v],
        };
        CatalogService {
            store: self.a(),
            catalog: self.a(),
        }
        .create(&self.shop.owner, input)
        .await
        .unwrap()
        .variants[0]
            .id
    }

    async fn receive(&self, variant: VariantId, n: i64, supplier: Option<&str>) {
        StockService {
            store: self.a(),
            carts: self.a(),
            stock: self.a(),
        }
        .post(
            &self.shop.owner,
            DocumentDraft {
                doc_type: DocumentType::Receipt,
                reason: None,
                supplier_name: supplier.map(Into::into),
                reference: None,
                note: None,
                lines: vec![DocumentLine {
                    variant_id: variant,
                    quantity: Quantity::from_milli(n * 1000),
                    unit_cost: None,
                }],
            },
        )
        .await
        .unwrap();
    }

    async fn sell(&self, items: &[(VariantId, i64)]) -> pos_domain::sale::SaleSnapshot {
        for (variant, n) in items {
            let n = Some(Quantity::from_milli(n * 1000));
            self.carts
                .add_variant(&self.shop.owner, *variant, n, AddVia::Search)
                .await
                .unwrap();
        }
        let v = self.carts.current(&self.shop.owner).await.unwrap();
        CheckoutService {
            carts: self.carts.clone(),
            store: self.a(),
            setup: self.a(),
            stock: self.a(),
            receipts: self.a(),
        }
        .complete_sale(
            &self.shop.owner,
            CompleteSale {
                cart_id: v.cart.id,
                revision: v.cart.revision,
                tenders: vec![TenderInput {
                    kind: TenderKind::CardExternal,
                    amount: v.priced.total,
                    external_reference: None,
                }],
            },
        )
        .await
        .unwrap()
        .sale
    }

    /// One of the sale's first item comes back.
    async fn bring_back(&self, sale: &pos_domain::sale::SaleSnapshot, line: usize) {
        let returns = ReturnService {
            store: self.a(),
            returns: self.a(),
            setup: self.a(),
            receipts: self.a(),
            pricing: self.a(),
        };
        let lines = vec![ReturnLineRequest {
            sale_line_id: sale.lines[line].id,
            quantity: Quantity::from_milli(1000),
            disposition: Disposition::Restock,
        }];
        let plan = returns.preview(&self.shop.owner, sale.id, &lines).await.unwrap();
        returns
            .create(
                &self.shop.owner,
                CreateReturn {
                    beyond_drawer: true,
                    sale_id: sale.id,
                    lines,
                    reason: ReturnReason::ChangedMind,
                    note: None,
                    refunds: vec![TenderInput {
                        kind: TenderKind::CardExternal,
                        amount: plan.total,
                        external_reference: None,
                    }],
                },
            )
            .await
            .unwrap();
    }

    fn reports(&self) -> ReportService {
        ReportService { reports: self.a() }
    }

    async fn vat(&self, from: &str, to: &str) -> VatReport {
        let day = |s: &str| s.parse::<BusinessDate>().unwrap();
        self.reports()
            .vat(&self.shop.owner, day(from), day(to))
            .await
            .unwrap()
    }

    fn ordering(&self) -> OrderingService {
        OrderingService {
            store: self.a(),
            reports: self.reports(),
            pricing: self.a(),
            receipts: self.a(),
            printer: Arc::new(VirtualPrinter::new(self.shop._dir.path().join("paper"))),
        }
    }

    async fn invoice(&self, sale: SaleId) {
        let buyer = Purchaser {
            tin: "114 223 344".into(),
            name: "Ceylon Offices, Ltd".into(),
            address: vec!["Colombo 04".into()],
        };
        TaxInvoiceService {
            store: self.a(),
            receipts: self.a(),
            sales: self.a(),
            pricing: self.a(),
            printer: None,
        }
        .issue(&self.shop.owner, sale, buyer)
        .await
        .unwrap();
    }
}

/// Every cent of the period is in the report once: what is taxable, its tax, and what has none.
async fn adds_up(desk: &Desk, vat: &VatReport, from: &str, to: &str) {
    let tax = |of: fn(&pos_application::reports::VatRow) -> Money| -> i64 {
        vat.rows.iter().map(|r| of(r).minor()).sum()
    };
    let sold = vat.taxable.minor() + tax(|r| r.tax) + vat.untaxed.minor();
    let back = vat.refunded_taxable.minor() + tax(|r| r.refunded_tax) + vat.refunded_untaxed.minor();
    let day = |s: &str| s.parse::<BusinessDate>().unwrap();
    let all = desk
        .reports()
        .sales_summary(&desk.shop.owner, day(from), day(to))
        .await
        .unwrap()
        .total;
    assert_eq!(sold, all.sales_total.minor() - all.rounding.minor(), "sales");
    assert_eq!(back, all.refunds.minor(), "refunds");
    assert_eq!(
        (tax(|r| r.tax), tax(|r| r.refunded_tax)),
        (all.tax.minor(), all.refunded_tax.minor())
    );
}

#[tokio::test]
async fn the_vat_of_a_month_is_the_sum_of_its_receipts() {
    let d = Desk::live().await;
    d.set("charges.levy_ppm", json!(25_000)).await;
    let vat18 = d.taxed("VAT 18%", &[180_000]).await;
    let zero = d.taxed("Zero-rated", &[0]).await;
    let exempt = d.taxed("Exempt", &[]).await;
    let shirt = d.product("Shirt", 249_900, vat18, None).await;
    let tea = d.product("Tea", 33_333, d.shop.tax_category, None).await;
    let export = d.product("Export", 10_000, zero, None).await;
    let rice = d.product("Rice", 22_001, exempt, None).await;
    let first = d.sell(&[(shirt, 2), (tea, 3), (rice, 1)]).await;
    d.sell(&[(tea, 1), (export, 1)]).await;
    d.bring_back(&first, 0).await;
    d.bring_back(&first, 2).await;
    // The next month's sales are the next month's.
    d.shop.clock.advance_ms(31 * DAY);
    let february = d.sell(&[(tea, 7)]).await;
    d.bring_back(&first, 1).await;

    let january = d.vat("2026-01-01", "2026-01-31").await;
    let names: Vec<(&str, u32)> = january
        .rows
        .iter()
        .map(|r| (r.name.as_str(), r.rate_ppm))
        .collect();
    assert_eq!(
        names,
        [("VAT 20%", 200_000), ("VAT 18%", 180_000), ("Zero-rated", 0)]
    );
    adds_up(&d, &january, "2026-01-01", "2026-01-31").await;
    assert!(january.rows[1].refunded_tax.minor() > 0 && january.rows[0].refunded_tax.is_zero());
    assert_eq!(
        january.refunded_untaxed, january.untaxed,
        "the only rice came back"
    );
    let next = d.vat("2026-02-01", "2026-02-28").await;
    adds_up(&d, &next, "2026-02-01", "2026-02-28").await;
    assert_eq!(next.rows[0].tax, february.tax_total);
    assert!(!next.rows[0].refunded_tax.is_zero());
    adds_up(
        &d,
        &d.vat("2026-01-01", "2026-02-28").await,
        "2026-01-01",
        "2026-02-28",
    )
    .await;

    // The same as a file, with the rate as a percentage.
    let export = ExportService {
        store: d.a(),
        exports: d.a(),
        reports: d.a(),
    };
    let day = |s: &str| s.parse::<BusinessDate>().unwrap();
    let range = Some((day("2026-01-01"), day("2026-01-31")));
    let file = export.build(&d.shop.owner, Dataset::Vat, range).await.unwrap();
    assert_eq!(file.file_name, "vat_2026-01-01_2026-01-31.csv");
    let csv = String::from_utf8(file.bytes).unwrap();
    let rows: Vec<&str> = csv.lines().collect();
    assert_eq!(rows.len(), 5, "{csv}");
    assert!(
        rows[1].starts_with("VAT 20%,20,") && rows[4].starts_with("No tax,,"),
        "{csv}"
    );
}

/// Whatever is sold and brought back, also of things with two taxes on them and with prices that leave
/// the tax out, the report is the sum of the receipts.
#[tokio::test]
async fn any_sales_and_returns_add_up() {
    for (include, mut seed) in [(true, 7_u64), (false, 11)] {
        let d = Desk::live().await;
        if !include {
            d.exec("UPDATE businesses SET prices_include_tax = 0").await;
        }
        d.set("charges.service_ppm", json!(100_000)).await;
        d.set("charges.levy_ppm", json!(25_000)).await;
        let mut random = |below: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % below
        };
        let both = d.taxed("VAT and more", &[180_000, 33_000]).await;
        let one = d.taxed("VAT", &[180_000]).await;
        let none = d.taxed("Exempt", &[]).await;
        let mut goods = Vec::new();
        for (n, tax) in [both, one, none, both, one].into_iter().enumerate() {
            let minor = i64::try_from(random(300_000)).unwrap() + 1;
            goods.push(d.product(&format!("Item {n}"), minor, tax, None).await);
        }
        for _ in 0..12 {
            let mut items = Vec::new();
            for v in &goods {
                if random(2) == 0 {
                    items.push((*v, i64::try_from(random(4)).unwrap() + 1));
                }
            }
            if items.is_empty() {
                continue;
            }
            let sale = d.sell(&items).await;
            for line in 0..items.len() {
                if random(3) == 0 {
                    d.bring_back(&sale, line).await;
                }
            }
        }
        let vat = d.vat("2026-01-01", "2026-01-01").await;
        assert_eq!(vat.rows.len(), 3, "{:?}", vat.rows);
        assert!(!vat.refunded_taxable.is_zero() && !vat.untaxed.is_zero());
        adds_up(&d, &vat, "2026-01-01", "2026-01-01").await;
    }
}

#[tokio::test]
async fn tax_invoices_stand_in_the_month_they_were_issued() {
    let d = Desk::live().await;
    d.exec("UPDATE businesses SET tax_registration_no = '104567890'")
        .await;
    let tea = d.product("Tea", 12_000, d.shop.tax_category, None).await;
    let first = d.sell(&[(tea, 2)]).await;
    d.invoice(first.id).await;
    // Sold in January, asked for in February.
    let second = d.sell(&[(tea, 1)]).await;
    d.shop.clock.advance_ms(35 * DAY);
    d.invoice(second.id).await;
    d.bring_back(&first, 0).await;

    let january = d.vat("2026-01-01", "2026-01-31").await;
    assert_eq!(january.invoices.len(), 1);
    let i = &january.invoices[0];
    assert_eq!(
        (
            i.number.as_str(),
            i.purchaser_tin.as_str(),
            i.issued_on.to_string()
        ),
        ("26JAN_R01_00001", "114223344", "2026-01-01".to_owned())
    );
    assert_eq!(
        (i.value.minor(), i.vat.minor(), i.total.minor()),
        (20_000, 4_000, 24_000)
    );
    // The buyer took back the VAT of two; one was returned since.
    assert_eq!(i.refunded_vat.minor(), 2_000);
    let february = d.vat("2026-02-01", "2026-02-28").await;
    assert_eq!(february.invoices[0].number, "26FEB_R01_00002");
}

#[tokio::test]
async fn what_sells_is_ordered_before_it_is_gone() {
    let d = Desk::live().await;
    let tax = d.shop.tax_category;
    let milk = d.product("Milk", 40_000, tax, None).await;
    let soap = d.product("Soap", 10_000, tax, None).await;
    let lamp = d.product("Lamp", 90_000, tax, Some(3)).await;
    let vase = d.product("Vase", 90_000, tax, None).await;
    d.receive(milk, 30, Some("Lanka Dairy")).await;
    d.receive(soap, 500, Some("Old Soap Co")).await;
    d.receive(lamp, 1, None).await;
    d.receive(vase, 1, None).await;
    d.shop.clock.advance_ms(DAY);
    d.receive(soap, 1, Some("New Soap Co")).await;
    // Four weeks: 24 milk, 20 soap, and one milk that came back.
    let mut last = None;
    for _ in 0..4 {
        d.shop.clock.advance_ms(6 * DAY);
        last = Some(d.sell(&[(milk, 6), (soap, 5)]).await);
    }
    d.bring_back(&last.unwrap(), 0).await;
    let what = OrderFor {
        look_back_weeks: 4,
        cover_weeks: 4,
        supplier: None,
    };
    let list = d.ordering().list(&d.shop.owner, &what).await.unwrap();
    let seen: Vec<(&str, i64, Option<u32>)> = list
        .rows
        .iter()
        .map(|r| {
            (
                r.item.name.as_str(),
                r.advice.order.milli() / 1000,
                r.advice.days_left,
            )
        })
        .collect();
    // 23 milk in 26 days: 7 are left for a week, and four weeks need 25. Of the lamp the shop always
    // wants three; there is enough soap, and nobody asked for a vase.
    assert_eq!(seen, [("Milk", 18, Some(7)), ("Lamp", 2, None)]);
    assert_eq!(list.rows[0].item.supplier.as_deref(), Some("Lanka Dairy"));
    // Half the price is what they cost.
    assert_eq!(list.cost, Some(Money::from_minor(18 * 20_000 + 2 * 45_000)));

    // For half a year there is not enough soap either; it comes from the last who brought it.
    let what = OrderFor {
        look_back_weeks: 4,
        cover_weeks: 26,
        supplier: None,
    };
    d.exec("UPDATE stock_balances SET on_hand_milli = 100000 WHERE on_hand_milli = 481000")
        .await;
    let list = d.ordering().list(&d.shop.owner, &what).await.unwrap();
    let soap = list.rows.iter().find(|r| r.item.name == "Soap").unwrap();
    assert_eq!(soap.item.supplier.as_deref(), Some("New Soap Co"));
    assert_eq!(list.suppliers, ["Lanka Dairy", "New Soap Co"]);
    let one = OrderFor {
        supplier: Some("New Soap Co".into()),
        ..what.clone()
    };
    let only = d.ordering().list(&d.shop.owner, &one).await.unwrap();
    assert_eq!((only.rows.len(), only.suppliers.len()), (1, 2));
    let csv = String::from_utf8(d.ordering().csv(&d.shop.owner, &what).await.unwrap()).unwrap();
    assert!(csv.contains("Milk,,,Lanka Dairy,,ea,7,6.192,7,"), "{csv}");
    assert!(
        d.ordering()
            .pdf(&d.shop.owner, &what)
            .await
            .unwrap()
            .starts_with(b"%PDF")
    );
    let cashier = d.shop.as_role(pos_domain::Role::Cashier);
    assert!(d.ordering().list(&cashier, &what).await.is_err());
}

#[tokio::test]
async fn practice_is_no_reason_to_buy() {
    let d = Desk::live().await;
    let tea = d.product("Tea", 10_000, d.shop.tax_category, None).await;
    d.exec("UPDATE device_identity SET mode = 'sandbox'").await;
    d.sell(&[(tea, 50)]).await;
    let what = OrderFor {
        look_back_weeks: 4,
        cover_weeks: 4,
        supplier: None,
    };
    assert!(
        d.ordering()
            .list(&d.shop.owner, &what)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
}

#[tokio::test]
async fn a_levy_changes_on_its_day() {
    let d = Desk::live().await;
    let tea = d.product("Tea", 100_000, d.shop.tax_category, None).await;
    d.set("charges.levy_ppm", json!(25_000)).await;
    d.set(
        "charges.levy_change",
        json!({ "ppm": 30_000, "from": "2026-01-03" }),
    )
    .await;
    let levy = |s: &pos_domain::sale::SaleSnapshot| s.charges.as_ref().map(|c| c.levy_rate.ppm());
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), Some(25_000));
    d.shop.clock.advance_ms(DAY);
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), Some(25_000));
    assert_eq!(d.setting("charges.levy_ppm").await.0, json!(25_000));
    d.shop.clock.advance_ms(DAY);
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), Some(30_000));
    // From its day on it simply is the rate.
    assert_eq!(d.setting("charges.levy_ppm").await.0, json!(30_000));
    assert_eq!(d.setting("charges.levy_change").await.0, Value::Null);

    // The next change is planned: today's rate stays until then.
    d.set("charges.levy_change", json!({ "ppm": 0, "from": "2026-01-10" }))
        .await;
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), Some(30_000));
    d.shop.clock.advance_ms(7 * DAY);
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), None);
    // And a rate that is set by hand counts at once, whatever was planned before.
    d.set("charges.levy_ppm", json!(20_000)).await;
    assert_eq!(levy(&d.sell(&[(tea, 1)]).await), Some(20_000));
    let bad = d
        .settings()
        .update(
            &d.shop.owner,
            "charges.levy_change",
            json!({ "ppm": 2_000_000, "from": "2026-02-01" }),
            0,
        )
        .await;
    assert!(bad.is_err());
}
