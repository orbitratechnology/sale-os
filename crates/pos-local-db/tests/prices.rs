//! Wholesale prices, second names, deals, the service charge with a levy, and whole amounts in
//! cash, against a real database: from the catalogue to the receipt, the return and the report.

mod common;

use pos_application::cart::CartService;
use pos_application::catalog::CatalogService;
use pos_application::checkout::{CheckoutService, CompleteSale, CompletedSale};
use pos_application::config::ConfigService;
use pos_application::context::{AppError, ApprovalToken, CommandContext};
use pos_application::reports::ReportService;
use pos_application::returns::{CreateReturn, ReturnService};
use pos_application::scan::ScanSource;
use pos_application::tax_invoice::{Purchaser, TaxInvoiceService};
use pos_domain::catalog::{Product, ProductInput, ProductType, Unit, VariantInput};
use pos_domain::deals::{DealInput, DealItem, Offer};
use pos_domain::pricing::Discount;
use pos_domain::returns::{Disposition, ReturnLineRequest, ReturnReason};
use pos_domain::settlement::{TenderInput, TenderKind};
use pos_domain::{
    ApprovalId, ApprovalScope, ErrorCode, HasErrorCode, Money, Permission, Quantity, RatePpm, Role,
    ScanEventId, Timestamp, UserId, UuidV7Generator,
};
use std::sync::Arc;

struct Till {
    shop: common::Shop,
    carts: Arc<CartService>,
    soap: Product,
}

fn m(minor: i64) -> Money {
    Money::from_minor(minor)
}

fn cash(minor: i64) -> TenderInput {
    TenderInput {
        kind: TenderKind::Cash,
        amount: m(minor),
        external_reference: None,
    }
}

impl Till {
    /// Soap 2.00 (wholesale 1.50, with a Tamil name) and rice 3.33, VAT 20% in the prices.
    async fn open() -> Self {
        let shop = common::shop().await;
        let s = Arc::new(shop.store.clone());
        let carts = Arc::new(CartService::new(s.clone(), s.clone(), s.clone()));
        let soap = product(&shop, "Soap", Some("சோப்பு"), 200, Some(150), "SOAP").await;
        product(&shop, "Rice", None, 333, None, "RICE").await;
        Self { shop, carts, soap }
    }

    async fn set(&self, key: &str, value: &str) {
        sqlx::query(
            "INSERT OR REPLACE INTO business_settings (business_id, key, value_json, updated_at)
             SELECT business_id, ?, ?, 0 FROM businesses",
        )
        .bind(key)
        .bind(value)
        .execute(self.shop.store.db().writer())
        .await
        .unwrap();
    }

    async fn scan(&self, ctx: &CommandContext, code: &str, times: usize) {
        for _ in 0..times {
            let id = ScanEventId::generate(&UuidV7Generator);
            self.carts.scan(ctx, code, id, ScanSource::Manual).await.unwrap();
        }
    }

    /// A cashier who is on the staff.
    async fn cashier(&self) -> CommandContext {
        let ctx = self.shop.as_role(Role::Cashier);
        sqlx::query(
            "INSERT INTO staff_users (user_id, business_id, display_name, role, pin_hash, pin_updated_at, created_at, updated_at)
             SELECT ?, business_id, 'Sam', 'cashier', 'x', 0, 0, 0 FROM businesses",
        )
        .bind(ctx.actor.as_ref().unwrap().user_id.to_string())
        .execute(self.shop.store.db().writer())
        .await
        .unwrap();
        ctx
    }

    fn checkout(&self) -> CheckoutService {
        let s = Arc::new(self.shop.store.clone());
        CheckoutService {
            carts: self.carts.clone(),
            store: s.clone(),
            setup: s.clone(),
            stock: s.clone(),
            receipts: s,
        }
    }

    async fn pay(&self, tenders: Vec<TenderInput>) -> Result<CompletedSale, AppError> {
        let cart = self.carts.current(&self.shop.owner).await.unwrap().cart;
        let input = CompleteSale {
            cart_id: cart.id,
            revision: cart.revision,
            tenders,
        };
        self.checkout().complete_sale(&self.shop.owner, input).await
    }

    fn returns(&self) -> ReturnService {
        let s = Arc::new(self.shop.store.clone());
        ReturnService {
            store: s.clone(),
            returns: s.clone(),
            setup: s.clone(),
            receipts: s.clone(),
            pricing: s,
        }
    }

    async fn deal(&self, name: &str, offer: Offer, of: &[&Product]) {
        let s = Arc::new(self.shop.store.clone());
        let config = ConfigService {
            store: s.clone(),
            config: s,
        };
        let input = DealInput {
            name: name.into(),
            offer,
            items: of
                .iter()
                .map(|p| DealItem {
                    product_id: p.id,
                    quantity: 1,
                })
                .collect(),
            first_day: None,
            last_day: None,
            active: true,
        };
        config
            .save_deal(&self.shop.owner, None, input, None)
            .await
            .unwrap();
    }

    async fn receipt(&self, sale: &CompletedSale) -> String {
        let json: String = sqlx::query_scalar("SELECT document_json FROM receipts WHERE source_id = ?")
            .bind(sale.sale.id.to_string())
            .fetch_one(self.shop.store.db().readers())
            .await
            .unwrap();
        let doc: pos_receipts::ReceiptDocument = serde_json::from_str(&json).unwrap();
        let lines = pos_receipts::text::render(&doc, 48);
        lines.iter().map(|l| format!("{}\n", l.text)).collect()
    }
}

async fn product(
    shop: &common::Shop,
    name: &str,
    other: Option<&str>,
    price: i64,
    wholesale: Option<i64>,
    sku: &str,
) -> Product {
    let mut v = VariantInput::simple(m(price));
    v.sku = Some(sku.into());
    v.wholesale_price = wholesale.map(m);
    let s = Arc::new(shop.store.clone());
    CatalogService {
        store: s.clone(),
        catalog: s,
    }
    .create(
        &shop.owner,
        ProductInput {
            name: name.into(),
            other_name: other.map(Into::into),
            description: None,
            category_id: None,
            product_type: ProductType::Stock,
            unit: Unit::Ea,
            tax_category_id: shop.tax_category,
            quick_select: false,
            icon: None,
            colour: None,
            variants: vec![v],
        },
    )
    .await
    .unwrap()
}

fn has(text: &str, label: &str, amount: &str) {
    assert!(
        text.lines()
            .any(|l| l.trim_start().starts_with(label) && l.ends_with(amount)),
        "{label} {amount}\n{text}"
    );
}

#[tokio::test]
async fn a_product_keeps_its_second_name_and_price_and_is_found_by_it() {
    let t = Till::open().await;
    let s = &t.shop.store;
    use pos_application::queries::CatalogQueries;
    let soap = s.product(t.soap.id).await.unwrap().unwrap();
    assert_eq!(soap, t.soap);
    assert_eq!(soap.other_name.as_deref(), Some("சோப்பு"));
    assert_eq!(soap.variants[0].wholesale_price, Some(m(150)));
    let catalog = CatalogService {
        store: Arc::new(s.clone()),
        catalog: Arc::new(s.clone()),
    };
    let hits = catalog.search(&t.shop.owner, "சோப்பு", 10).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "Soap");
}

#[tokio::test]
async fn wholesale_prices_need_a_manager_and_say_so_on_the_receipt() {
    let t = Till::open().await;
    let cashier = t.cashier().await;
    t.scan(&cashier, "SOAP", 2).await;
    t.scan(&cashier, "RICE", 1).await;
    let e = t.carts.set_wholesale(&cashier, true).await.unwrap_err();
    assert_eq!(e.error_code(), ErrorCode::ApprovalRequired);
    let cart = t.carts.current(&cashier).await.unwrap().cart;
    let mut approved = cashier.clone();
    approved.approval = Some(ApprovalToken {
        id: ApprovalId::generate(&UuidV7Generator),
        approver: UserId::generate(&UuidV7Generator),
        scope: ApprovalScope {
            permission: Permission::WholesalePrices,
            entity_id: cart.id.to_string(),
            max_ppm: None,
        },
        expires_at: Timestamp::from_millis(i64::MAX),
    });
    let view = t.carts.set_wholesale(&approved, true).await.unwrap();
    // Rice has no wholesale price: it costs the same.
    assert_eq!(view.priced.total, m(2 * 150 + 333));
    // The next scan joins the line, at the same price; the choice survives a restart and parking.
    t.scan(&cashier, "SOAP", 1).await;
    let view = t.carts.current(&cashier).await.unwrap();
    assert_eq!((view.cart.lines.len(), view.priced.total), (2, m(3 * 150 + 333)));
    let id = view.cart.id;
    t.carts.park(&cashier, view.cart.revision, None).await.unwrap();
    assert_eq!(t.carts.parked(&cashier).await.unwrap()[0].total, m(783));
    let view = t.carts.resume(&cashier, id).await.unwrap();
    assert!(view.cart.wholesale && view.repriced_lines.is_empty());

    // Not while the shop leaves it to cashiers.
    t.carts.set_wholesale(&cashier, false).await.unwrap();
    t.set("prices.wholesale_needs_manager", "false").await;
    t.carts.set_wholesale(&cashier, true).await.unwrap();
    let done = t.pay(vec![cash(1000)]).await.unwrap();
    assert!(done.sale.wholesale);
    let text = t.receipt(&done).await;
    assert!(text.contains("Wholesale prices"), "{text}");
    has(&text, "3 x 1.50", "4.50");
    // The next sale is retail again.
    t.scan(&cashier, "SOAP", 1).await;
    assert_eq!(t.carts.current(&cashier).await.unwrap().priced.total, m(200));
}

#[tokio::test]
async fn deals_apply_by_themselves_and_give_way_to_what_somebody_set() {
    let t = Till::open().await;
    let owner = &t.shop.owner;
    let offer = Offer::ForPrice {
        quantity: 3,
        price: m(500),
    };
    t.deal("3 soaps for 5.00", offer, &[&t.soap]).await;
    t.scan(owner, "SOAP", 3).await;
    let view = t.carts.current(owner).await.unwrap();
    assert_eq!(view.priced.total, m(500));
    assert_eq!(view.priced.lines[0].deal.as_deref(), Some("3 soaps for 5.00"));
    // Wholesale has prices of its own.
    let view = t.carts.set_wholesale(owner, true).await.unwrap();
    assert_eq!(view.priced.total, m(450));
    t.carts.set_wholesale(owner, false).await.unwrap();
    // A discount by hand takes its place.
    let line = view.cart.lines[0].id;
    let five = Discount::percent(RatePpm::new(50_000).unwrap());
    let view = t.carts.set_line_discount(owner, line, Some(five)).await.unwrap();
    assert_eq!(
        (view.priced.total, view.priced.lines[0].deal.clone()),
        (m(570), None)
    );
    t.carts.set_line_discount(owner, line, None).await.unwrap();

    let done = t.pay(vec![cash(500)]).await.unwrap();
    let sold = &done.sale.lines[0];
    assert_eq!((sold.line_discount, sold.total), (m(100), m(500)));
    assert_eq!(sold.deal.as_deref(), Some("3 soaps for 5.00"));
    let text = t.receipt(&done).await;
    has(&text, "3 soaps for 5.00", "-1.00");
    // Both names are printed.
    assert!(text.contains("Soap") && text.contains("சோப்பு"), "{text}");
    // One of three comes back for a third of what was paid.
    let back = t
        .returns()
        .create(owner, one_back(&done, 1000, vec![cash(167)]))
        .await
        .unwrap();
    assert_eq!(back.ret.total, m(167));
}

fn one_back(sale: &CompletedSale, milli: i64, refunds: Vec<TenderInput>) -> CreateReturn {
    CreateReturn {
        beyond_drawer: false,
        sale_id: sale.sale.id,
        lines: vec![ReturnLineRequest {
            sale_line_id: sale.sale.lines[0].id,
            quantity: Quantity::from_milli(milli),
            disposition: Disposition::Restock,
        }],
        reason: ReturnReason::ChangedMind,
        note: None,
        refunds,
    }
}

#[tokio::test]
async fn charges_and_whole_amounts_from_the_bill_to_the_report() {
    let t = Till::open().await;
    let owner = &t.shop.owner;
    for (key, value) in [
        ("charges.service_ppm", "100000"),
        ("charges.levy_ppm", "25000"),
        ("cash.rounding_increment", "100"),
        ("receipt.names", "\"second\""),
    ] {
        t.set(key, value).await;
    }
    sqlx::query("UPDATE businesses SET tax_registration_no = '104567890'")
        .execute(t.shop.store.db().writer())
        .await
        .unwrap();
    // The day counts only live sales.
    sqlx::query("UPDATE device_identity SET mode = 'live'")
        .execute(t.shop.store.db().writer())
        .await
        .unwrap();
    t.set("cash.require_session_for_sale", "false").await;

    t.scan(owner, "SOAP", 5).await;
    let view = t.carts.current(owner).await.unwrap();
    // 10.00, service 1.00, levy 0.28 of 11.00: 11.28, with 1.88 VAT in it.
    let p = &view.priced;
    assert_eq!((p.service_charge_total, p.levy_total), (m(100), m(28)));
    assert_eq!((p.total, p.tax_total), (m(1128), m(188)));
    // Takeaway: without the service, and back.
    let view = t.carts.set_service_charge(owner, false).await.unwrap();
    assert_eq!(view.priced.total, m(1025));
    t.carts.set_service_charge(owner, true).await.unwrap();

    // All in cash: 11.00. With a card in it, to the last unit.
    let e = t.pay(vec![cash(1000)]).await.unwrap_err();
    assert_eq!(e.error_code(), ErrorCode::TenderInsufficient);
    let done = t.pay(vec![cash(1100)]).await.unwrap();
    assert_eq!((done.sale.rounding, done.sale.total), (m(-28), m(1100)));
    let text = t.receipt(&done).await;
    has(&text, "Service charge 10%", "1.00");
    has(&text, "Levy 2.5%", "0.28");
    has(&text, "Rounding", "-0.28");
    assert!(text.contains("சோப்பு") && !text.contains("Soap"), "{text}");

    // The tax invoice has the charges on lines of their own, and adds up.
    let s = Arc::new(t.shop.store.clone());
    let invoices = TaxInvoiceService {
        store: s.clone(),
        receipts: s.clone(),
        sales: s.clone(),
        pricing: s.clone(),
        printer: None,
    };
    let buyer = Purchaser {
        tin: "114223344".into(),
        name: "Buyer".into(),
        address: vec!["1 Road".into()],
    };
    invoices.issue(owner, done.sale.id, buyer).await.unwrap();
    let json: String =
        sqlx::query_scalar("SELECT document_json FROM receipts WHERE source_type = 'tax_invoice'")
            .fetch_one(t.shop.store.db().readers())
            .await
            .unwrap();
    let doc: pos_receipts::ReceiptDocument = serde_json::from_str(&json).unwrap();
    let section = doc.tax_invoice.unwrap();
    let lines: Vec<_> = section
        .lines
        .iter()
        .map(|l| (l.description.as_str(), l.amount.minor()))
        .collect();
    assert_eq!(
        lines,
        [("Soap", 834), ("Service charge 10%", 83), ("Levy 2.5%", 23)]
    );
    assert_eq!(section.value_of_supply, m(940));

    // Two of five come back: 4.51 of the bill, 5.00 of it in whole amounts of cash.
    let e = t
        .returns()
        .create(owner, one_back(&done, 2000, vec![cash(451)]))
        .await
        .unwrap_err();
    assert_eq!(e.error_code(), ErrorCode::ReturnRefundMismatch);
    let back = t
        .returns()
        .create(owner, one_back(&done, 2000, vec![cash(500)]))
        .await
        .unwrap();
    let line = &back.ret.lines[0].line;
    assert_eq!((back.ret.total, back.ret.rounding), (m(451), m(49)));
    assert_eq!((line.service_charge, line.levy), (m(40), m(11)));
    // The rest: all of the bill has been given back, to the last unit.
    let rest = t
        .returns()
        .create(owner, one_back(&done, 3000, vec![cash(700)]))
        .await
        .unwrap();
    assert_eq!(back.ret.total.minor() + rest.ret.total.minor(), 1128);

    let reports = ReportService { reports: s };
    let day = done.sale.business_date;
    let f = reports.sales_summary(owner, day, day).await.unwrap().total;
    assert_eq!((f.service_charge, f.levy), (Money::ZERO, Money::ZERO));
    assert_eq!(f.net_incl_tax(), Money::ZERO, "{f:?}");
    assert_eq!(f.refunds, m(1200));
}

#[tokio::test]
async fn a_full_return_gives_back_what_was_paid() {
    let t = Till::open().await;
    let owner = &t.shop.owner;
    t.set("cash.rounding_increment", "100").await;
    t.scan(owner, "RICE", 4).await;
    // 13.32 is 13.00 in cash, and 13.00 goes back.
    let done = t.pay(vec![cash(1300)]).await.unwrap();
    let back = t
        .returns()
        .create(owner, one_back(&done, 4000, vec![cash(1300)]))
        .await
        .unwrap();
    assert_eq!((back.ret.total, back.ret.rounding), (m(1332), m(-32)));
    // Back on a card it is not rounded.
    t.scan(owner, "RICE", 4).await;
    let done = t.pay(vec![cash(1300)]).await.unwrap();
    let card = TenderInput {
        kind: TenderKind::CardExternal,
        amount: m(1332),
        external_reference: None,
    };
    t.returns()
        .create(owner, one_back(&done, 4000, vec![card]))
        .await
        .unwrap();
}
