# Architecture Decision Records

Each ADR is one decision. ADRs are never edited after acceptance except to change their
status; a changed decision is a new ADR that supersedes the old one.

Template: [0000-template.md](0000-template.md)

| ADR | Title | Status |
|---|---|---|
| ADR-001 | [Money representation](0001-money-representation.md) | Proposed |
| ADR-002 | [Quantity representation](0002-quantity-representation.md) | Proposed |
| ADR-003 | [Rates](0003-rates.md) | Proposed |
| ADR-004 | [Rounding policy (the single documented policy, PRD §9.3)](0004-rounding-policy-the-single-documented-policy-prd-9-3.md) | Proposed |
| ADR-005 | [Identifiers](0005-identifiers.md) | Proposed |
| ADR-006 | [Time](0006-time.md) | Proposed |
| ADR-007 | [SQLite durability settings (PRD §9.1, §14.1)](0007-sqlite-durability-settings-prd-9-1-14-1.md) | Proposed |
| ADR-008 | [Single write path: `WriteSet` → `LocalStore::apply`](0008-single-write-path-writeset-localstore-apply.md) | Proposed |
| ADR-009 | [Outbox from day zero](0009-outbox-from-day-zero.md) | Proposed |
| ADR-010 | [Sync delivery semantics](0010-sync-delivery-semantics.md) | Proposed |
| ADR-011 | [Master-data versioning (optimistic local versions)](0011-master-data-versioning-optimistic-local-versions.md) | Proposed |
| ADR-013 | [Authentication and credentials](0013-authentication-and-credentials.md) | Proposed |
| ADR-014 | [Receipt rendering](0014-receipt-rendering.md) | Proposed |
| ADR-015 | [Local search](0015-local-search.md) | Proposed |
| ADR-016 | [Cloud tenancy](0016-cloud-tenancy.md) | Superseded by ADR-028 |
| ADR-017 | [Deployment shape](0017-deployment-shape.md) | Superseded by ADR-028 |
| ADR-019 | [Product aggregate always has at least one variant](0019-product-aggregate-always-has-at-least-one-variant.md) | Proposed |
| ADR-020 | [Stock buckets](0020-stock-buckets.md) | Proposed |
| ADR-022 | [Keyboard-wedge scan detection](0022-keyboard-wedge-scan-detection.md) | Amended by ADR-027 |
| ADR-023 | [Local database encryption (SQLCipher)](0023-local-database-encryption.md) | Accepted |
| ADR-024 | [Device adapters for any printer, scanner, drawer and payment terminal](0024-device-adapters.md) | Proposed |
| ADR-025 | [The app is one Rust program on Native Shell (NSH)](0025-native-shell-everywhere.md) | Accepted |
| ADR-026 | [The web version is the owner's back office](0026-the-web-is-the-owners-back-office.md) | Accepted, confirmed by the owner |
| ADR-027 | [Keyboard-wedge scans in the native app](0027-scan-detection-in-nsh.md) | Accepted |
| ADR-028 | [The cloud runs on Cloudflare, with a database for each business](0028-the-cloud-on-cloudflare.md) | Accepted, chosen by the owner |
| ADR-029 | [Scans are heard everywhere in the checkout](0029-scans-are-heard-everywhere-in-the-checkout.md) | Accepted |
| ADR-030 | [Staff cards sign in and approve](0030-staff-cards.md) | Accepted |
| ADR-031 | [What a sale costs: two prices, deals, charges and whole cash](0031-what-a-sale-costs.md) | Accepted |
| ADR-032 | [QR payments show the shop's own code with the amount in it](0032-qr-payments-with-the-amount.md) | Accepted |
| ADR-033 | [A payment is corrected beside its sale](0033-a-payment-is-corrected-beside-its-sale.md) | Accepted |
| ADR-034 | [Price labels, and the shop's own barcodes](0034-price-labels-and-the-shops-own-barcodes.md) | Accepted |
| ADR-035 | [An order is a cart, and the kitchen's tickets are kept until they print](0035-orders-are-carts-and-tickets-are-kept.md) | Accepted |
| ADR-036 | [A new rate waits beside the old one, and tax invoices leave the till](0036-dated-rates-and-tax-invoices-in-the-cloud.md) | Accepted |
| ADR-037 | [A till comes back without a cloud, with what it did since its backup](0037-a-till-comes-back-without-a-cloud.md) | Accepted |
| ADR-038 | [Copies of the backups go to several places, and are read back](0038-copies-go-to-several-places.md) | Accepted |
| ADR-039 | [The owner's key is on paper, checked, and can be changed](0039-the-owners-key-on-paper.md) | Accepted |
| ADR-040 | [Backups go to the owner's Google Drive or OneDrive, with a code on their phone](0040-the-owners-drive-with-a-code.md) | Accepted |
| ADR-041 | [Several tills in one shop work together through a main till, without a cloud](0041-one-till-is-the-main-till.md) | Accepted |
| ADR-042 | [The shop picks its colour and its kind, and both are data](0042-the-shop-picks-its-colour-and-its-kind.md) | Accepted |
| ADR-043 | [Nothing technical reaches a person or a shop's log](0043-nothing-technical-reaches-a-person.md) | Accepted |
| ADR-044 | [The next shop starts from this one's setup file](0044-the-next-shop-starts-from-this-one.md) | Accepted |
| ADR-045 | [Events and receipts are kept packed](0045-events-and-receipts-are-kept-packed.md) | Accepted |

The numbers 012, 018 and 021 are retired: ADR-025 replaced what they decided.
