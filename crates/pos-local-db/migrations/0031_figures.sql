-- 0031_figures: indexes for the owner's figures and for long lists. Without them each of these reads a
-- whole table for every row or page: with 50,000 products and 500,000 lines sold, many seconds.

-- What sold since a day (INV-012).
CREATE INDEX ix_movements_day ON stock_movements(business_date);
-- What there is of an item, wherever it stands (the stock screen, the product list).
CREATE INDEX ix_balances_variant ON stock_balances(variant_id, bucket);
-- A page of the product list, wherever it stands. The status comes last, or other questions would go
-- through all active products by this index.
CREATE INDEX ix_products_name ON products(name COLLATE NOCASE, product_id, status);
-- A sale by the digits of its number, on any register.
CREATE INDEX ix_sales_receipt_seq ON sales(receipt_seq);
