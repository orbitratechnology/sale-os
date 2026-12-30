-- 0027_prices: wholesale prices, second names, deals, a service charge and a levy on turnover.
-- Append-only: once merged to main this file is never edited.

-- The product's name in the shop's second language, and the price in a wholesale sale.
ALTER TABLE products ADD COLUMN other_name TEXT CHECK (other_name IS NULL OR length(trim(other_name)) > 0);
ALTER TABLE product_variants ADD COLUMN wholesale_price_minor INTEGER
  CHECK (wholesale_price_minor IS NULL OR wholesale_price_minor >= 0);

-- Deals, worked out as a discount on the lines they take items from. `offer_json` is
-- {kind: for_price|buy_get|set, ...}; `items_json` a list of {productId, quantity}.
CREATE TABLE deals (
  deal_id      TEXT PRIMARY KEY,
  business_id  TEXT NOT NULL,
  name         TEXT NOT NULL CHECK (length(trim(name)) > 0),
  offer_json   TEXT NOT NULL CHECK (json_valid(offer_json)),
  items_json   TEXT NOT NULL CHECK (json_valid(items_json)),
  first_day    TEXT,
  last_day     TEXT,
  active       INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0,1)),
  version      INTEGER NOT NULL DEFAULT 1,
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
) STRICT;

-- What the cashier chose for this sale.
ALTER TABLE carts ADD COLUMN wholesale INTEGER NOT NULL DEFAULT 0 CHECK (wholesale IN (0,1));
ALTER TABLE carts ADD COLUMN no_service_charge INTEGER NOT NULL DEFAULT 0 CHECK (no_service_charge IN (0,1));

-- The charges as they were on the bill, and each line's part of them (in its total already).
ALTER TABLE sales ADD COLUMN wholesale INTEGER NOT NULL DEFAULT 0 CHECK (wholesale IN (0,1));
ALTER TABLE sales ADD COLUMN service_ppm INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sales ADD COLUMN service_charge_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sales ADD COLUMN levy_ppm INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sales ADD COLUMN levy_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sale_lines ADD COLUMN service_charge_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sale_lines ADD COLUMN levy_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sale_lines ADD COLUMN deal_name TEXT;
ALTER TABLE sale_lines ADD COLUMN other_name_snapshot TEXT;

-- A return gives back its part of the charges; refunds all in cash are rounded like a sale.
ALTER TABLE return_lines ADD COLUMN service_charge_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE return_lines ADD COLUMN levy_minor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE returns ADD COLUMN rounding_minor INTEGER NOT NULL DEFAULT 0;
