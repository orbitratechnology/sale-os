-- 0025_counter: what must not be forgotten at the counter.
-- Append-only: once merged to main this file is never edited.

-- Payments recorded for a cart before its sale is complete (a card taken on another terminal, a
-- part in cash): they outlive the payment panel, the lock and a power cut. JSON list of
-- { kind, amount, reference }. Like the cart itself, local only: the sale carries them as tenders.
ALTER TABLE carts ADD COLUMN payments_json TEXT CHECK (payments_json IS NULL OR json_valid(payments_json));

-- Receipts that did not reach paper are looked for whenever the printer comes back.
CREATE INDEX ix_print_jobs_waiting ON print_jobs(created_at) WHERE status IN ('queued','submitted','failed','unknown');
CREATE INDEX ix_print_jobs_receipt ON print_jobs(receipt_id, created_at);
