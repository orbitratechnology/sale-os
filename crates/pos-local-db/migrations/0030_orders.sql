-- 0030_orders: tables, notes, extras and kitchen tickets for restaurants and cafes (ADR-035).
-- Append-only: once merged to main this file is never edited.

-- The table, takeaway, the order's number and what the kitchen has been told. NULL: none of it.
ALTER TABLE carts ADD COLUMN order_json TEXT CHECK (order_json IS NULL OR json_valid(order_json));
-- "No onion", and the item an extra goes on.
ALTER TABLE cart_lines ADD COLUMN note TEXT;
ALTER TABLE cart_lines ADD COLUMN extra_of TEXT;

ALTER TABLE sale_lines ADD COLUMN note TEXT;
ALTER TABLE sale_lines ADD COLUMN extra_of TEXT;
ALTER TABLE sales ADD COLUMN order_no INTEGER CHECK (order_no IS NULL OR order_no > 0);
ALTER TABLE sales ADD COLUMN table_name TEXT;
ALTER TABLE sales ADD COLUMN takeaway INTEGER NOT NULL DEFAULT 0 CHECK (takeaway IN (0,1));

-- Order numbers start again at 1 every day.
CREATE TABLE order_numbers (
  register_id    TEXT NOT NULL REFERENCES registers(register_id),
  business_date  TEXT NOT NULL,
  last           INTEGER NOT NULL CHECK (last > 0),
  PRIMARY KEY (register_id, business_date)
) STRICT;

-- One ticket for one printer. It is written with the order it tells of, and waits until it is on
-- paper: the content is what the kitchen has to hear, whatever happens to the bill meanwhile.
CREATE TABLE kitchen_tickets (
  ticket_id        TEXT PRIMARY KEY,
  register_id      TEXT NOT NULL REFERENCES registers(register_id),
  cart_id          TEXT NOT NULL,
  device_id        TEXT NOT NULL,
  content_json     TEXT NOT NULL CHECK (json_valid(content_json)),
  status           TEXT NOT NULL CHECK (status IN ('queued','submitted','completed','failed','unknown','cancelled')),
  attempt_count    INTEGER NOT NULL DEFAULT 0,
  last_error_code  TEXT,
  requested_by     TEXT NOT NULL,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL
) STRICT;
CREATE INDEX ix_kitchen_tickets_waiting ON kitchen_tickets(register_id, created_at)
  WHERE status IN ('queued','submitted','failed','unknown');
