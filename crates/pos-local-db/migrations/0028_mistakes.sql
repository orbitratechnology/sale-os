-- 0028_mistakes: payments that were recorded the wrong way, and closing against the card machine.
-- Append-only: once merged to main this file is never edited.

-- "Cash" pressed for a card (POS-018). The sale and its tenders stay as they were recorded; the
-- last correction of a payment says what it counts as.
CREATE TABLE payment_corrections (
  correction_id       TEXT PRIMARY KEY,
  business_id         TEXT NOT NULL,
  sale_id             TEXT NOT NULL REFERENCES sales(sale_id),
  tender_id           TEXT NOT NULL REFERENCES tenders(tender_id),
  seq                 INTEGER NOT NULL CHECK (seq > 0),
  from_type           TEXT NOT NULL,
  to_type             TEXT NOT NULL CHECK (to_type IN
                        ('cash','card_external','bank_transfer_external','qr_external','other_external')),
  amount_minor        INTEGER NOT NULL CHECK (amount_minor > 0),
  external_reference  TEXT,
  made_by             TEXT NOT NULL,
  approved_by         TEXT,
  made_at             INTEGER NOT NULL,
  CHECK (from_type <> to_type),
  UNIQUE (tender_id, seq)
) STRICT;
CREATE INDEX ix_payment_corrections_sale ON payment_corrections(sale_id);
CREATE TRIGGER payment_corrections_no_update BEFORE UPDATE ON payment_corrections
BEGIN SELECT RAISE(ABORT, 'payment corrections are append-only'); END;
CREATE TRIGGER payment_corrections_no_delete BEFORE DELETE ON payment_corrections
BEGIN SELECT RAISE(ABORT, 'payment corrections are append-only'); END;

-- Every payment as it counts today. What adds up money reads this, not `tenders`.
CREATE VIEW payments AS
  SELECT t.tender_id, t.sale_id, t.seq, t.amount_minor, t.received_minor, t.change_minor, t.status,
         t.confirmation_source, t.tender_type AS recorded_type,
         coalesce((SELECT c.to_type FROM payment_corrections c WHERE c.tender_id = t.tender_id
                    ORDER BY c.seq DESC LIMIT 1), t.tender_type) AS tender_type,
         coalesce((SELECT c.external_reference FROM payment_corrections c WHERE c.tender_id = t.tender_id
                    ORDER BY c.seq DESC LIMIT 1), t.external_reference) AS external_reference
    FROM tenders t;

-- What the card machine and the bank's app said when the drawer was closed (CheckedTotal, JSON).
ALTER TABLE cash_sessions ADD COLUMN checked_json TEXT CHECK (checked_json IS NULL OR json_valid(checked_json));
