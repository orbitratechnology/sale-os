# tests/fixtures

See docs/backlog/08-test-strategy.md for what belongs here.

- `pricing/`: the ADR-004 golden scenarios (E08-T03). Write a scenario's inputs;
  `crates/pos-domain/tests/pricing_reference.rs` works out what to expect and prints it. Read by
  `crates/pos-domain/tests/pricing_goldens.rs` and `apps/pos/src/money.rs`.
- `sync/end_of_day.json`: the end-of-day event stream (`UPDATE_SYNC_FIXTURE=1`).
