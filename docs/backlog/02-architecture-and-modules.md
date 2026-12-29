# 02 — Architecture and Modules

This document refines PRD §8. It sets the repository layout, what each module owns, the
dependency rules, and how an operation flows through the system.

## 1. Repository layout

```text
/apps
  /pos                     The app, in Rust on Native Shell (ADR-025)
    /src/till              the till: checkout, catalogue, stock, sales, reports, settings, native integration
    /src/office            the owner's back office: the web build (ADR-026)
    /src/ui                the components both are made of; every size and colour comes from its tokens
    /src/scan              keyboard-scanner detection (ADR-027)
    /locales               the words: English, Sinhala, Tamil
    /tests                 the real screens on a real database, without a window
  /cloud-api               The cloud's API (Axum), on small traits; also a development server
  /cloud-worker            Its Cloudflare side: Workers, Durable Objects, D1 (ADR-028)
/crates
  /pos-domain              Pure domain: types, rules, calculations. No IO, no async.
  /pos-application         Use cases, permissions, WriteSet, port traits (store, queries, clock, ids, devices)
  /pos-local-db            SQLite implementation of store + query ports; migrations; backup
  /pos-cloud-db            The cloud's SQLite: a business's tables, the directory, sign-in limits
  /pos-sync                Event envelope, event payload types, schema versioning, sync protocol DTOs, conflict types
  /pos-device-ports        Barcode / receipt-output / payment / cash-drawer port traits and event types
  /pos-device-virtual      Virtual scanner, virtual printer, mock payment provider, network fault injector
  /pos-device-hw           Real device adapters: TCP/serial/device-file/spooler transports, printer profiles, discovery, serial scanners (ADR-024)
  /pos-runtime             The till without a screen: services, session, workers, one function per operation
  /pos-cloud-client        The owner's calls to the cloud, without a transport (runs in a browser)
  /pos-receipts            ReceiptDocument model, builders, PDF + ESC/POS + plain-text renderers
  /pos-observability       JSON logging with secret redaction and card-number masking (till + cloud)
  /pos-testkit             Builders, fixtures, golden-file helpers, fake clock/ids, in-memory transport
  /pos-devtools            `pos-dev`, behind xtask: reset or seed a till database through the services (E00-T04), read a full export (E19-T04)
/contracts
  /openapi                 pos-cloud.v1.yaml (source of truth for REST)
  /events                  JSON Schema per event type + version (generated from pos-sync, checked in CI)
/tests
  /fixtures                catalogue CSVs (20 / 5k / 50k variants), pricing golden scenarios, receipt goldens
/xtask                     cargo xtask: db-reset, seed, export, gen-schemas, acceptance, window-smoke, crash-harness, …
/docs                      PRD, ADRs, this backlog
```

## 2. Module responsibilities

| Module | Owns | Must not |
|---|---|---|
| `pos-domain` | Money, Quantity, RatePpm and ID types. Product aggregate rules. Pricing, tax and discount engine. Cart aggregate. Tender settlement. Return planning. Stock movement derivation. Permission enum and role matrix. Receipt numbering format. | Do IO or async, depend on `sqlx`, `axum` or a UI toolkit, or read the clock directly |
| `pos-application` | Use-case services (`CheckoutService`, `CatalogService`, …). `CommandContext`, `Authorizer`, approval tokens. `WriteSet` builder and validation. Port traits: `LocalStore`, `*Queries`, `Clock`, `IdGenerator`, `CredentialStore`, `SyncTransport`. Audit and outbox event construction. | Know about SQL, HTTP or the UI |
| `pos-local-db` | SQLite pool (one writer actor, N readers). Migrations. `LocalStore::apply`. Query implementations. FTS maintenance. Backups and integrity checks. | Contain business rules beyond constraints and invariants |
| `pos-sync` | `EventEnvelope`, every event payload type and version, upcasters, the push/pull/bootstrap DTOs, `PushResult` statuses, conflict snapshots | Depend on any database crate |
| `pos-receipts` | `ReceiptDocument`, builders from `SaleSnapshot`/`ReturnSnapshot`, renderers (PDF, ESC/POS, text) | Talk to printers (that is the adapters' job) |
| `pos-device-ports` | Async port traits, `ScanEvent`, `PrintStatus`, `PaymentStatus`, capability profiles | Contain implementations |
| `pos-device-virtual` | Simulators that implement the ports, with a scriptable scenario API | Ship to release builds unless `devtools` is enabled |
| `pos-device-hw` | Transports (raw TCP, serial/COM, device files, OS spooler RAW), ESC/POS and Star printers with status and drawer kick, model profiles and identification, discovery, serial scanners (ADR-024) | Encode receipts (that is `pos-receipts`), know about sales, or use `unsafe` |
| `pos-cloud-db` | The tables and queries of one business (inbox, feed, projections), of the directory and of sign-in limits, over a small `Db` trait | Know which platform it runs on |
| `pos-runtime` | Start-up and migration, `AppServices`, the session, sync and print workers, backups, database keys, and one function per operation (`api::*`): check the permission, call the service, shape the answer | Contain business rules, or depend on a UI toolkit |
| `apps/pos` | Start-up of the app, screens, scanner capture, formatting, navigation, native integration (tray, menus, notifications, windows, files, camera) | Contain business rules or do arithmetic on money; decide permissions (it may only *hide* controls); reach a database, a device or a crate behind `pos-runtime` directly |
| `apps/cloud-api` | HTTP routing, checking tokens, handing a request to its business, event appliers (using `pos-domain` validation), reports, deletion | Bypass `pos-domain` validation for ingested events; choose a business from anything but the token |
| `apps/cloud-worker` | The Cloudflare side of `cloud-api`'s traits: Durable Objects, D1, alarms, logs | Hold a rule of its own |

## 3. Dependency rules (enforced in CI by `cargo deny` bans and an `xtask check-deps` graph test)

```text
pos-domain        ← (no internal deps)
pos-sync          ← (no internal deps)
pos-receipts      ← pos-domain
pos-device-ports  ← pos-domain
pos-application   ← pos-domain, pos-sync, pos-receipts, pos-device-ports
pos-local-db      ← pos-application, pos-domain, pos-sync
pos-device-virtual← pos-device-ports, pos-domain, pos-receipts (decodes captures)
pos-device-hw     ← pos-device-ports, pos-domain
pos-cloud-db      ← pos-domain, pos-sync
pos-runtime       ← everything till-side; no UI toolkit (never nsh)
pos-cloud-client  ← pos-domain, pos-sync   (the owner's calls; no transport, runs in a browser)
pos-app           ← pos-runtime, pos-domain, pos-observability, pos-cloud-client (the NSH app, `apps/pos`)
cloud-api         ← pos-domain, pos-sync, pos-cloud-db, pos-observability   (never pos-local-db, never nsh)
cloud-worker      ← cloud-api, pos-cloud-db, pos-observability   (WebAssembly: no C, no sockets)
pos-observability ← (no internal deps; used by pos-runtime, the app and cloud-api)
pos-testkit       ← dev-dependency only
pos-devtools      ← pos-domain, pos-application, pos-local-db   (a developer tool; nothing depends on it)
```

The PRD's main reuse claim is that the same domain crate runs on the desktop and in the cloud
(§8.1). `cloud-api` therefore validates incoming `sale.completed` events by recomputing the
totals with `pos-domain::pricing::verify_snapshot()` and rejects any mismatch. This uses the
same code that produced the totals on the desktop. It is a check only. The server never
*replaces* desktop totals (PRD §8.3, "sync must not recalculate").

## 4. Command flow: completing a cash sale

```text
pos-app, payment panel
  └─ api::sale::checkout_complete(&services, input)                    [an async call, on Tokio's threads]
      └─ pos-runtime                                                   [session, card-number guard, error codes]
          └─ CheckoutService::complete_sale(ctx, input)                [pos-application]
              1. ctx.authorize(Permission::SaleComplete)
              2. queries.load_cart(cart_id) → Cart (check revision = optimistic UI guard)
              3. queries.load_pricing_context() → tax rates, settings, variants
              4. domain::pricing::price_cart(...) → PricedCart
              5. domain::settlement::settle(total, tenders, policy) → Settlement
              6. domain::inventory::movements_for_sale(...) + negative-stock policy
              7. build SaleSnapshot (immutable lines with name/sku/price/tax snapshots)
              8. pos_receipts::build_sale_receipt(snapshot, receipt_settings) → ReceiptDocument
              9. WriteSet::builder()
                   .insert_sale(snapshot).insert_tenders(..).append_movements(..)
                   .close_cart(cart_id).insert_receipt(doc)
                   .audit(AuditAction::SaleCompleted, ..)
                   .outbox(SaleCompletedV1 { .. })
                   .build()?                                           [rejects missing audit/outbox]
             10. store.apply(write_set)                                [ONE BEGIN IMMEDIATE txn:
                                                                        allocates receipt_seq + local_sequence,
                                                                        writes all rows, updates stock_balances]
             11. print_queue.enqueue_if_auto_print(receipt_id)         [after commit; failure ≠ sale failure]
          ← CompletedSaleDto { saleId, receiptNumber, change, syncState: "pending" }
  UI shows "Saved on this device · Sync pending" (PRD §7.3)
```

Notes:

- The receipt number is allocated inside `apply`. The `ReceiptDocument` therefore holds a
  placeholder that `apply` fills in before the receipt row is written, or the builder is
  called again inside a store callback. `E09-T08` picks one approach and records it.
- Printing happens **after** the commit, through the print queue, so a printer failure can
  never roll back a sale (PRD §11.2, RCP-006).

## 5. Background workers in the till

| Worker | Trigger | Responsibility |
|---|---|---|
| `SyncWorker` | Startup, after commit (notify), connectivity change, backoff timer | Push the outbox, then pull changes, then tell the screens |
| `PrintWorker` | Job enqueued, retry requested by the operator | Submit jobs to the adapter, poll status, move to `unknown` on timeout (never auto-resubmit) |
| `BackupWorker` | Hourly when changes exist, on shutdown, before a migration | `VACUUM INTO` with rotation |
| `CheckpointWorker` | Idle for 60 s | `wal_checkpoint(TRUNCATE)` |
| `LockTimer` | Inactivity setting | Lock the session |

All workers run on the Tokio runtime owned by the app, take a cancellation token,
and report into `tracing`.

## 6. The app's screens (`apps/pos`)

| Area (PRD §5) | Where | What it holds |
|---|---|---|
| Checkout | `till/checkout` | The scan and search field, items to pick by sight, cart, total, weighing, parked carts, payment beside the cart |
| Products | `till/catalog` | List, editor, categories, CSV import |
| Stock | `till/stock` | On hand, history, receiving, adjustments, write-offs, the stock check, the stock report |
| Sales | `till/sales`, `till/returns.rs` | History, a sale, returns and exchanges, tax invoices, reprints |
| Cash, reports, audit | `till/cash.rs`, `till/reports`, `till/audit.rs` | Drawer sessions, X and Z, reports and exports, who did what |
| Settings | `till/settings` | Business, staff, taxes, selling, devices, backups, cloud, updates |
| Around every screen | `till/shell`, `till/native`, `till/approval.rs` | Sidebar or tab bar, command search, status, lock, a manager's approval; menu, tray, notifications, the customer's screen |
| Back office (web) | `office` | Sign-in, sales, products, registers, account |

State lives in a few stores (`Till`, `Cart`, `Native`) as signals; a screen reads them and asks
`pos-runtime` for the rest. `ui` holds every component, size and colour; `tests/style.rs` refuses
raw colours and sizes in the screens, and `tests/words.rs` checks the three languages.
