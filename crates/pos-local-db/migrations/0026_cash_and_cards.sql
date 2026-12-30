-- 0026_cash_and_cards: cash that moves without a sale, and staff cards.
-- Append-only: once merged to main this file is never edited.

-- Money taken to the safe, put in, or paid out during a drawer session (DER-001). Each counts in
-- the cash the drawer should hold. Recorded once and never changed: a mistake is moved back.
CREATE TABLE cash_movements (
  movement_id      TEXT PRIMARY KEY,
  business_id      TEXT NOT NULL,
  cash_session_id  TEXT NOT NULL REFERENCES cash_sessions(cash_session_id),
  kind             TEXT NOT NULL CHECK (kind IN ('drop','paid_in','paid_out')),
  amount_minor     INTEGER NOT NULL CHECK (amount_minor > 0),
  reason           TEXT CHECK (reason IS NULL OR length(reason) BETWEEN 1 AND 200),
  made_by          TEXT NOT NULL,
  approved_by      TEXT,
  made_at          INTEGER NOT NULL
) STRICT;
CREATE INDEX ix_cash_movements_session ON cash_movements(cash_session_id, made_at);
CREATE TRIGGER cash_movements_no_update BEFORE UPDATE ON cash_movements
BEGIN SELECT RAISE(ABORT, 'cash movements are append-only'); END;
CREATE TRIGGER cash_movements_no_delete BEFORE DELETE ON cash_movements
BEGIN SELECT RAISE(ABORT, 'cash movements are append-only'); END;

-- A card or tag that signs someone in or approves for them. An Argon2id PHC string like the PIN's,
-- salted per business, not per person: the card alone says who it is.
ALTER TABLE staff_users ADD COLUMN card_hash TEXT;
