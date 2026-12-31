//! Reading stays quick in a large shop. The times themselves are `pos-bench`'s.

mod common;

/// `.cargo/config.toml` switches this option off. With it all connections share one cache, and whoever
/// fills it first leaves the others almost none.
#[tokio::test]
async fn each_connection_has_a_cache_of_its_own() {
    let shop = common::shop().await;
    let options: Vec<String> = sqlx::query_scalar("PRAGMA compile_options")
        .fetch_all(shop.store.db().readers())
        .await
        .unwrap();
    assert!(options.iter().any(|o| o == "THREADSAFE=1"), "{options:?}");
    assert!(
        !options.iter().any(|o| o == "ENABLE_MEMORY_MANAGEMENT"),
        "{options:?}"
    );
}

/// Without a fitting index each of these reads a whole table for every row it shows.
#[tokio::test]
async fn no_list_reads_a_whole_table_for_each_of_its_rows() {
    let shop = common::shop().await;
    for (what, sql, index) in [
        (
            "what there is of an item",
            "SELECT on_hand_milli FROM stock_balances WHERE variant_id = 'x' AND bucket = 'sellable'",
            "ix_balances_variant",
        ),
        (
            "a sale by its number",
            "SELECT sale_id FROM sales WHERE receipt_seq = 12 ORDER BY business_date DESC, occurred_at DESC",
            "ix_sales_receipt_seq",
        ),
        (
            "what sold since a day",
            "SELECT quantity_delta_milli FROM stock_movements WHERE business_date BETWEEN '2026-01-01' AND '2026-01-28'",
            "ix_movements_day",
        ),
        (
            "a page of the products",
            "SELECT product_id FROM products WHERE status = 'active' ORDER BY name COLLATE NOCASE, product_id
              LIMIT 200 OFFSET 40000",
            "ix_products_name",
        ),
    ] {
        let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!("EXPLAIN QUERY PLAN {sql}"))
            .fetch_all(shop.store.db().readers())
            .await
            .unwrap();
        assert!(plan[0].3.contains(index), "{what}: {plan:?}");
    }
}
