# Status

What there is, how it is known to work, and what is open. Plans and acceptance criteria are in the
[stages](README.md#how-the-documents-fit-together); the history is in git.

*Checked on 2026-12-31.*

## What there is

| Part | Tasks | Evidence |
|---|---|---|
| **Rules**: money, quantities, tax, discounts, rounding, returns, permissions, error codes | E03, E08, E05-T03 | `crates/pos-domain`: property tests; 70 priced scenarios, worked out a second time in exact fractions (`pricing_reference.rs`) |
| **The till's data**: encrypted SQLite, one write path, migrations, backups, restore, data export | E02, E19-T02 to T04 | `crates/pos-local-db/tests`: a fault at every statement, a full disk, upgrades; [crash runs](../perf/crash-harness.md); the export read back (`crates/pos-devtools/tests/export.rs`) |
| **Operations**: one function each, for a role and with approvals; no card number gets in | E05, E01-T02 | `crates/pos-runtime/tests/operations.rs`: every operation as every role |
| **Setup, staff, products**: first start, PIN sign-in, catalogue, CSV import, search | E04 to E06 | `apps/pos/tests/start.rs`, `catalog.rs`, `settings.rs` |
| **Selling**: scan, cart, discounts, parked carts, cash and external tender, a card terminal in the sandbox | E07 to E10, E21, E22 | `checkout.rs`, `scan.rs`, `safeguards.rs` beside them |
| **Prices**: wholesale, deals, service charge, SSCL, whole amounts in cash, second names | [ADR-031](../adr/0031-what-a-sale-costs.md) | `prices.rs` in `crates/pos-local-db/tests` and `apps/pos/tests`; the best use of deals against an exhaustive search |
| **QR payments with the amount** in the shop's own code | [ADR-032](../adr/0032-qr-payments-with-the-amount.md) | `payment_qr.rs` against the example of the EMVCo specification; the drawn code read back by the scanner library |
| **Cash and approvals**: drops, paid in and out, blind count, staff cards | E13, [ADR-030](../adr/0030-staff-cards.md) | `cash_sessions.rs`, `staff_auth.rs`, `records.rs`; the crash runs cover drops and recorded payments |
| **Slips at the counter**: a payment corrected, card and QR checked at closing, questions about odd amounts, below cost, refunds over the drawer, help with devices | [ADR-033](../adr/0033-a-payment-is-corrected-beside-its-sale.md) | `mistakes.rs`; `cash_sessions.rs`; the crash runs correct payments too |
| **Finding and labelling goods**: search that forgives slips, unknown barcodes onto existing products, price labels with the shop's own barcodes, quick items that stay, shelves, a CSV import with stock and categories | [ADR-034](../adr/0034-price-labels-and-the-shops-own-barcodes.md) | `goods.rs`; `catalog.rs`, `import.rs`, `labels.rs` in `crates/pos-local-db/tests`; every kind of label read back by a decoder (`labels.rs` in `crates/pos-receipts`) |
| **Restaurants and cafes**: tables, takeaway, notes, extras, tickets for the kitchen and the bar, the bill before it is paid, split bills | [ADR-035](../adr/0035-orders-are-carts-and-tickets-are-kept.md) | `orders.rs` (core and app), `kitchen.rs`; every screen on phone, tablet and desktop in three languages (`phone.rs`) |
| **The owner's figures**: what to order, the VAT by rate with its tax invoices, a service charge or SSCL that changes on a day | [ADR-036](../adr/0036-dated-rates-and-tax-invoices-in-the-cloud.md) | `figures.rs` (core and app): the VAT is the sum of the receipts; `restore.rs`: tax invoices come back with their numbers |
| **Copies of the backups** in up to five places, a drive on the web among them; read back every week, with a reminder when none has left the till | [ADR-038](../adr/0038-copies-go-to-several-places.md) | `places.rs` and `phone_folder.rs` in `crates/pos-runtime/tests`; `phone.rs` |
| **Getting a till back** without a cloud: on a new device from a stick or a file, and from damaged data with the sales since the backup | [ADR-037](../adr/0037-a-till-comes-back-without-a-cloud.md) | `recovery.rs` in `crates/pos-local-db/tests`: one damaged page after another; `recover.rs` in `crates/pos-runtime/tests`; `start.rs`, `phone.rs` |
| **The next shop from a setup file**: settings, taxes, categories, products with photos, deals | [ADR-044](../adr/0044-the-next-shop-starts-from-this-one.md) | `setup_file.rs` in `crates/pos-local-db/tests`, `next_shop.rs` in `apps/pos/tests`; killed while it is made |
| **Smaller data**: events and receipts packed, what earlier versions stored still read | [ADR-045](../adr/0045-events-and-receipts-are-kept-packed.md) | `packed.rs` in `crates/pos-local-db/tests`; [a third smaller, as fast](../perf/2027-01-02-packed.md) |
| **After the sale**: receipts, returns, stock, cash sessions, reports, audit, Sri Lankan tax invoices | E11 to E15 | `records.rs`; `crates/pos-receipts/tests`: bytes, PDF, previews |
| **Devices**: network, serial, USB and system printers, drawers, serial and USB HID scanners, scales, pole displays | E20, E21 | `crates/pos-device-hw/tests`, against emulators; [the list of devices](../hardware/README.md) |
| **Native**: menus, tray, notifications, a customer's screen, reports in their own window, one copy at a time, a backup before closing | E01, [ADR-025](../adr/0025-native-shell-everywhere.md) | `native.rs`, `window.rs`; the window on a virtual screen (`cargo xtask window-smoke`) |
| **Phones and tablets**: the till with a tab bar and sheets, live camera scanning, network printers, USB printers on Android, backups to a second folder | ADR-025 | `phone.rs`; the Android and iOS packages |
| **Cloud and sync**: accounts, linking, push, pull, conflicts, reports, retention, on Cloudflare | E16 to E18, [ADR-028](../adr/0028-the-cloud-on-cloudflare.md) | `apps/cloud-api/tests`, `crates/sync-e2e/tests`: several tills over a network that fails; `live.rs` against the real Worker ([measurements](../runbooks/cloud.md#measurements)) |
| **A till's backups in the cloud**: one a day, encrypted, in pieces; restored on the same till or a new device | [ADR-028](../adr/0028-the-cloud-on-cloudflare.md#the-tills-backups) | `cloud_backups.rs` in `crates/sync-e2e/tests`: two whole tills and a cut-off line, also against staging; `start.rs` on the real screens |
| **The owner's back office** on the web | [ADR-026](../adr/0026-the-web-is-the-owners-back-office.md) | `office.rs`; every page in Chromium (`apps/cloud-api/tests/back_office.rs`) |
| **Languages**: English, Sinhala, Tamil | D-02 | `words.rs`: every text in every language, no overflow. Accepted by the owner on 2026-12-28 |
| **Speed and size** | E19-T01 | [Performance runs](../perf/README.md); `cargo xtask footprint`: start, memory and idle processor over a day of sales; `work.rs` compares the work of each step on every change |
| **Security** | E19-T05 | [Threat model and findings](../security/threat-model.md) |
| **Packages** for every system from one workflow | E19-T06 | `release.yml`; [Releasing](../releasing.md) |

The MVP's acceptance tests, AT-01 to AT-13, run on Windows and Linux with every change; the last
report is in [`docs/acceptance`](../acceptance/2026-12-31-linux.md).

## Open

**To be tested:**

| What | Task |
|---|---|
| The app on real Windows, macOS, Linux, Android and iOS devices ([list](../releasing.md#before-calling-it-released)) | — |
| Real scanners, printers, drawers, scales, displays and card readers | E20-T02 |
| A QR payment with a bank's own app: does it take the amount, and pass the reference on? | [ADR-032](../adr/0032-qr-payments-with-the-amount.md) |
| Memory and speed on an old till PC with Windows (`cargo xtask footprint` measures Linux) | E19-T01 |
| Sessions with cashiers in a shop; a screen reader through a sale | E19-T08 |
| Power cuts on a Windows machine ([crash runs](../perf/crash-harness.md)) | E02-T04 |

**Waiting, as the owner decided on 2026-12-28:**

| What | Task |
|---|---|
| Accounts, certificates, signing, the stores; with them updates, which are built and off | E19-T06 |
| The cloud for real shops: production on Cloudflare, its address, its metrics ([runbook](../runbooks/cloud.md)) | E16-T07 to T09 |

**Needs someone else:**

| What | Who |
|---|---|
| SSCL as a line on the receipt and the tax invoice: the tax office's rules for invoices do not list it | The shop's accountant |
| The Sinhala and Tamil texts added on 2026-12-30 and 31, about prices, cash, cards, QR, labels, restaurants and the figures | Someone who speaks them |
| Per-document VAT rounding, and the Sri Lankan profile as a whole ([D-02](03-decisions.md#d-02-draft-sri-lanka-compliance-profile-2026-11-20-to-be-confirmed)) | The shop's accountant |
| A penetration test of the cloud (F-10), before it goes beyond the pilot | A third party |
| Connectors for card terminals (E22-T03) | A provider's agreement |

**Not built:**

- Tables and orders shared between tills and waiters' phones, and a screen in the kitchen (ADR-035).
- Customers: look-up at the till, their own prices, credit and store credit (POS-014). The owner said "not now" on 2026-12-30.
- Tax credit notes for goods on a tax invoice that come back; the VAT report says who needs one. The VAT of several tills in one report.
- The developer's scanner panel (E07-T03): tests type scans into the real screens instead.
- "Verified" marks in the app from the list of devices (E20-T01): there is nothing verified yet.
- Owners stay signed in on the web for 15 minutes; more needs a refresh cookie in the API.
- The update prompt on a phone is in English.
- An iPhone or iPad prints on network printers only.
- USB printers and the second backup folder are not yet tried on real phones ([releasing](../releasing.md)).
- On Linux the app ends if the desktop's message bus goes away while it runs, at logout (`gio` 0.22;
  a fix in gtk-rs). Sales are safe on disk.

## Known advisories

Each exception in `deny.toml` says why it does not block and what removes it. **Review by 2027-02-01.**

| Advisory | What | Why it can stay for now |
|---|---|---|
| RUSTSEC-2026-0459 | SQLite before 3.54 beside a crafted `-wal` | No `sqlx` release takes the fixed version. The app opens its own database, and a backup from elsewhere only as a private copy (F-11) |
| RUSTSEC-2026-0206 | `rustybuzz` is unmaintained | No known weakness; the PDF writer needs it too |
| RUSTSEC-2026-0543, -0555 | `chrono` and `chrono-tz` are unmaintained | No known weakness; a move to `jiff` is to be planned |
| RUSTSEC-2026-0724 | `zbus` 4, under the Linux keychain | Only a program of the same person can use it, to make keychain calls fail |

## Working on it

`sqlx` stays at 0.8.6 until an upgrade of its own. A full debug build fills a small disk:
`CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0` keeps it to a few GB.
