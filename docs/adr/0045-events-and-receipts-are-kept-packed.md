# ADR-045: Events and receipts are kept packed

- **Status:** Accepted
- **Date:** 2027-01-02
- **Extends:** ADR-009, ADR-014

## Context

Every sale is written as rows, as an event for the other tills, and as the receipt it printed. The last two are JSON. In a
month of a test shop they were a third of the database, and each of up to 58 backups, each stick and each upload to a
drive had all of it. Nothing of it may go: the event is what a restore and a main till are fed with, and a receipt must
print the same in five years.

## Decision

- **The same text, packed** (`crates/pos-local-db/src/packed.rs`). What leaves the till does not change: sync, the main
  till, the cloud and the full export have the JSON as before.
- **Each by itself, against a sample.** One event is too short to pack well alone, and packing many together would make one
  unreadable without the others. So each is packed with zlib against a fixed 31 KB of typical events and receipts that is
  part of the app. A sale goes from 3,450 bytes to about 640, a receipt from 1,040 to about 120.
- **A sample never changes** once it was in a release. Each packed text says which one it needs; a better one is added
  after it. A test holds on to the sample and to one text packed with it.
- **Never on trust.** A packed text carries a check number and its length. It is unpacked and compared before it takes the
  place of the text, and one that does not come back as it was, or is no smaller, stays as it is.
- **Older ones are packed while the till runs** (`packing.rs`), a hundred at a time with a pause, each step a transaction.
  The upgrade itself only adds a column, so it takes no longer for a large shop.
- **The rule that an event and a receipt never change stays** in the database: the one change it allows is text giving way
  to packed text, with everything else the same.

## Why not

- **JSONB in SQLite:** smaller by a tenth at most, and the format is SQLite's own business.
- **zstd:** a little better, and it is C. zlib-rs is Rust.
- **Packing whole backups:** they are encrypted page by page, and what is encrypted does not get smaller.

## Consequences

- A backup of the test month is over a third smaller. Numbers: [`docs/perf/2027-01-02-packed.md`](../perf/2027-01-02-packed.md).
- The till's own file does not shrink; what is freed is used again before it grows.
- SQL cannot look into an event or a receipt. The few figures that did are read in Rust. A test that looks for a secret
  must look at the unpacked text, or it finds nothing and passes.
- An older app cannot open the database, as after every migration.
