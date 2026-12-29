-- The shared directory (Cloudflare D1, ADR-028): who the owners are, and which business
-- each one has. Everything else about a business is in its own database.
-- Append-only once merged to main.

CREATE TABLE accounts (
  account_id     TEXT PRIMARY KEY,
  email          TEXT NOT NULL COLLATE NOCASE UNIQUE,
  password_hash  TEXT NOT NULL,                    -- Argon2id PHC (ADR-013)
  status         TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'locked', 'deleted')),
  created_at     INTEGER NOT NULL                  -- epoch milliseconds
) WITHOUT ROWID;

CREATE TABLE businesses (
  business_id  TEXT PRIMARY KEY,
  owner_id     TEXT NOT NULL REFERENCES accounts(account_id),
  created_at   INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX ix_businesses_owner ON businesses(owner_id);
