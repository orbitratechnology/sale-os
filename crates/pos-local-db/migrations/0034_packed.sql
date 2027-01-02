-- 0034 (ADR-045): events and receipts are kept packed. The text of a packed one stands in `packed`
-- (`crates/pos-local-db/src/packed.rs`), and its old column says null. Nothing is packed here: what is
-- there already is packed bit by bit while the till runs (`packing.rs`), up to the row that was the last.
-- Append-only once merged to main.

ALTER TABLE outbox_events ADD COLUMN packed BLOB;
ALTER TABLE receipts ADD COLUMN packed BLOB;

CREATE TABLE packing (
  table_name TEXT PRIMARY KEY CHECK (table_name IN ('outbox_events', 'receipts')),
  -- The rowid up to which it is done, and the last one that was there before.
  done       INTEGER NOT NULL,
  last       INTEGER NOT NULL
) STRICT;
INSERT INTO packing SELECT 'outbox_events', 0, coalesce(max(rowid), 0) FROM outbox_events;
INSERT INTO packing SELECT 'receipts', 0, coalesce(max(rowid), 0) FROM receipts;

-- As before nothing of an event can change, but for its text giving way to the same text packed.
DROP TRIGGER outbox_payload_immutable;
CREATE TRIGGER outbox_payload_immutable
BEFORE UPDATE OF event_id, local_sequence, event_type, schema_version, payload_json, base_version, packed ON outbox_events
WHEN NOT (OLD.packed IS NULL AND NEW.packed IS NOT NULL AND NEW.payload_json = 'null'
          AND NEW.event_id = OLD.event_id AND NEW.local_sequence = OLD.local_sequence
          AND NEW.event_type = OLD.event_type AND NEW.schema_version = OLD.schema_version
          AND NEW.base_version IS OLD.base_version)
BEGIN SELECT RAISE(ABORT, 'outbox payload is immutable'); END;

DROP TRIGGER receipts_no_update;
CREATE TRIGGER receipts_no_update BEFORE UPDATE ON receipts
WHEN NOT (OLD.packed IS NULL AND NEW.packed IS NOT NULL AND NEW.document_json = 'null'
          AND NEW.receipt_id = OLD.receipt_id AND NEW.business_id = OLD.business_id
          AND NEW.source_type = OLD.source_type AND NEW.source_id = OLD.source_id
          AND NEW.content_version = OLD.content_version AND NEW.created_at = OLD.created_at)
BEGIN SELECT RAISE(ABORT, 'receipts are immutable'); END;
