-- One business's database (ADR-028): a SQLite Durable Object of its own, so no table names
-- the business and nothing here can reach another one's data.
--
-- Cloudflare counts every row and index entry written, so a fact is stored once, in `inbox`,
-- as the register sent it. The other tables hold only what a request looks up. A sale of
-- three items paid in cash writes 11 rows. Append-only once merged to main.

CREATE TABLE business (
  one                   INTEGER PRIMARY KEY CHECK (one = 1),
  business_id           TEXT NOT NULL,             -- the till's own id (ADR-005)
  owner_id              TEXT NOT NULL,             -- the account that created it (owners only)
  name                  TEXT NOT NULL,
  country_code          TEXT NOT NULL,
  timezone              TEXT NOT NULL,
  currency_code         TEXT NOT NULL,
  currency_exponent     INTEGER NOT NULL CHECK (currency_exponent BETWEEN 0 AND 4),
  prices_include_tax    INTEGER NOT NULL,
  status                TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'deleted')),
  created_at            INTEGER NOT NULL,          -- times are epoch milliseconds
  deletion_requested_at INTEGER,
  deletion_due_at       INTEGER
);

-- Every master aggregate's version and last snapshot (ADR-011). What linking a register
-- creates (the business, its location, the register) is at version 0 with no snapshot until
-- the register pushes its own.
CREATE TABLE master (
  kind      TEXT NOT NULL,
  id        TEXT NOT NULL,
  version   INTEGER NOT NULL,
  archived  INTEGER NOT NULL DEFAULT 0,
  sort      TEXT,                                  -- products: the name in lower case
  search    TEXT,                                  -- products: name and SKUs in lower case, a line each
  codes     TEXT,                                  -- products: barcodes, a line each
  snapshot  TEXT,
  PRIMARY KEY (kind, id)
) WITHOUT ROWID;

-- The barcodes and SKUs of active products: one product may hold each.
CREATE TABLE claims (
  kind        TEXT NOT NULL CHECK (kind IN ('barcode', 'sku')),
  value       TEXT NOT NULL,
  product_id  TEXT NOT NULL,
  PRIMARY KEY (kind, value)
) WITHOUT ROWID;

CREATE TABLE registers (
  register_id   TEXT PRIMARY KEY,
  location_id   TEXT NOT NULL,
  name          TEXT NOT NULL,
  code          TEXT NOT NULL UNIQUE,
  ack_sequence  INTEGER NOT NULL DEFAULT 0 CHECK (ack_sequence >= 0),
  last_push_at  INTEGER,
  unsent        INTEGER CHECK (unsent >= 0),       -- what it last said it still holds (E14-T05)
  unsent_at     INTEGER
) WITHOUT ROWID;

CREATE TABLE devices (
  device_id        TEXT PRIMARY KEY,
  register_id      TEXT NOT NULL REFERENCES registers(register_id),
  installation_id  TEXT NOT NULL,
  app_version      TEXT NOT NULL,
  os_info          TEXT,
  status           TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'revoked')),
  registered_by    TEXT NOT NULL,
  registered_at    INTEGER NOT NULL,
  last_seen_at     INTEGER,
  revoked_at       INTEGER
) WITHOUT ROWID;
CREATE UNIQUE INDEX ux_active_device ON devices(register_id) WHERE status = 'active';

-- Refresh tokens (ADR-013), numbered per device. Only the SHA-256 is kept. A spent one stays
-- until it expires: used again, it cuts the device off.
CREATE TABLE refresh_tokens (
  device_id   TEXT NOT NULL REFERENCES devices(device_id),
  n           INTEGER NOT NULL,
  token_hash  BLOB NOT NULL,
  expires_at  INTEGER NOT NULL,
  used_at     INTEGER,
  PRIMARY KEY (device_id, n)
) WITHOUT ROWID;

-- Every event the cloud has handled, as it was sent, with what became of it (ADR-010).
CREATE TABLE inbox (
  register_id     TEXT NOT NULL,
  local_sequence  INTEGER NOT NULL CHECK (local_sequence > 0),
  event_id        TEXT NOT NULL UNIQUE,
  event_type      TEXT NOT NULL,
  schema_version  INTEGER NOT NULL,
  aggregate_type  TEXT NOT NULL,
  aggregate_id    TEXT NOT NULL,
  base_version    INTEGER,
  occurred_at     INTEGER NOT NULL,
  received_at     INTEGER NOT NULL,
  payload_sha256  BLOB NOT NULL,
  status          TEXT NOT NULL CHECK (status IN ('applied', 'conflict', 'rejected')),
  result          TEXT NOT NULL,
  payload         TEXT NOT NULL,
  PRIMARY KEY (register_id, local_sequence)
) WITHOUT ROWID;
CREATE TRIGGER inbox_is_final BEFORE UPDATE ON inbox BEGIN SELECT RAISE(ABORT, 'the inbox is append-only'); END;
CREATE TRIGGER inbox_is_kept BEFORE DELETE ON inbox BEGIN SELECT RAISE(ABORT, 'the inbox is append-only'); END;

-- What the other registers pull. A row from a register's event points at the inbox; a change
-- made in the cloud carries its own snapshot.
CREATE TABLE feed (
  server_seq      INTEGER PRIMARY KEY,
  event_type      TEXT NOT NULL,
  schema_version  INTEGER NOT NULL,
  aggregate_type  TEXT NOT NULL,
  aggregate_id    TEXT NOT NULL,
  version         INTEGER,
  change_kind     TEXT NOT NULL CHECK (change_kind IN ('upsert', 'archive', 'fact')),
  register_id     TEXT,
  local_sequence  INTEGER,
  snapshot        TEXT,
  CHECK ((snapshot IS NULL) = (register_id IS NOT NULL AND local_sequence IS NOT NULL))
);
CREATE TRIGGER feed_is_final BEFORE UPDATE ON feed BEGIN SELECT RAISE(ABORT, 'the feed is append-only'); END;
CREATE TRIGGER feed_is_kept BEFORE DELETE ON feed BEGIN SELECT RAISE(ABORT, 'the feed is append-only'); END;

-- Which facts have arrived, and in which event: a sale, a return, a stock document, a drawer
-- opened or closed, an audit entry, and each register's receipt numbers.
CREATE TABLE facts (
  kind            TEXT NOT NULL,
  id              TEXT NOT NULL,
  register_id     TEXT NOT NULL,
  local_sequence  INTEGER NOT NULL,
  PRIMARY KEY (kind, id)
) WITHOUT ROWID;

-- How much of each sale line has come back, over all registers.
CREATE TABLE returned (
  sale_line_id    TEXT PRIMARY KEY,
  quantity_milli  INTEGER NOT NULL CHECK (quantity_milli > 0)
) WITHOUT ROWID;

CREATE TABLE balances (
  location_id    TEXT NOT NULL,
  variant_id     TEXT NOT NULL,
  bucket         TEXT NOT NULL CHECK (bucket IN ('sellable', 'damaged')),
  on_hand_milli  INTEGER NOT NULL,
  PRIMARY KEY (location_id, variant_id, bucket)
) WITHOUT ROWID;

CREATE TABLE sales_by_day (
  business_date   TEXT NOT NULL,                   -- YYYY-MM-DD
  register_id     TEXT NOT NULL,
  sales_count     INTEGER NOT NULL,
  sales_total     INTEGER NOT NULL,                -- money is in minor units
  tax             INTEGER NOT NULL,
  discount        INTEGER NOT NULL,
  returns_count   INTEGER NOT NULL,
  refunds_total   INTEGER NOT NULL,
  PRIMARY KEY (business_date, register_id)
) WITHOUT ROWID;

CREATE TABLE tenders_by_day (
  business_date   TEXT NOT NULL,
  kind            TEXT NOT NULL,
  taken_count     INTEGER NOT NULL,
  taken_total     INTEGER NOT NULL,
  refunded_count  INTEGER NOT NULL,
  refunded_total  INTEGER NOT NULL,
  PRIMARY KEY (business_date, kind)
) WITHOUT ROWID;

-- What an owner should look at: stock below zero, more returned than sold.
CREATE TABLE flags (
  flag_id     INTEGER PRIMARY KEY,
  kind        TEXT NOT NULL CHECK (kind IN ('negative_stock', 'over_return')),
  subject_id  TEXT NOT NULL,
  detail      TEXT NOT NULL,
  event_id    TEXT NOT NULL,
  created_at  INTEGER NOT NULL
);

-- The facts as tables, for support and for checking the figures. They store nothing.
CREATE VIEW sales AS
  SELECT aggregate_id AS sale_id, register_id, local_sequence,
         payload ->> 'mode' AS mode, payload ->> 'receiptNumber' AS receipt_number,
         payload ->> 'businessDate' AS business_date, payload ->> 'total' AS total,
         payload ->> 'taxTotal' AS tax,
         (payload ->> 'lineDiscountTotal') + (payload ->> 'orderDiscountTotal') AS discount
    FROM inbox WHERE event_type = 'sale.completed' AND status = 'applied';
CREATE VIEW tenders AS
  SELECT i.aggregate_id AS sale_id, t.value ->> 'kind' AS kind, t.value ->> 'amount' AS amount,
         t.value ->> 'status' AS status
    FROM inbox i, json_each(i.payload, '$.tenders') t
   WHERE i.event_type = 'sale.completed' AND i.status = 'applied';
CREATE VIEW refunds AS
  SELECT i.aggregate_id AS return_id, i.payload ->> 'originalSale' AS sale_id,
         t.value ->> 'kind' AS kind, t.value ->> 'amount' AS amount, t.value ->> 'status' AS status
    FROM inbox i, json_each(i.payload, '$.refunds') t
   WHERE i.event_type = 'return.completed' AND i.status = 'applied';
CREATE VIEW movements AS
  SELECT i.event_id, m.value ->> 'locationId' AS location_id, m.value ->> 'variantId' AS variant_id,
         m.value ->> 'bucket' AS bucket, m.value ->> 'movementType' AS movement_type,
         m.value ->> 'delta' AS delta_milli
    FROM inbox i, json_each(i.payload, '$.stockMovements') m
   WHERE i.status = 'applied';
