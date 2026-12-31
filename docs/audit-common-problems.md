# Audit against common POS problems

On 2026-12-30 the owner sent a second list: what goes wrong with point-of-sale systems, in general and in
Sri Lanka. The [first audit](audit-best-practices.md) had covered much of it. This is what it added, and what
applies to Sale OS. The [third](audit-private-data-and-backups.md) is about private data and backups.

## Already right

| Problem | Sale OS | How it is known |
|---|---|---|
| Internet drops, power cuts, damaged data | Sells offline; 65 forced crashes lost nothing | [Crash runs](perf/crash-harness.md) |
| A large catalogue is slow, scans freeze the screen | With 50,000 products 95% of scans stay under 14 ms, of searches under 35 ms | [`docs/perf`](perf/2026-12-31.md) |
| Printing blocks the till | Receipts print after the sale, and wait where the printer is off | `printing.rs` |
| Sinhala and Tamil on receipts | Drawn as pictures, for any ESC/POS printer | `crates/pos-receipts/tests` |
| Needless steps after payment | An exact cash sale takes two keys | `checkout.rs` |
| A held or stuck Enter sells twice | It finishes one sale and starts no other | `mistakes.rs` |
| Updates that move buttons overnight | Nothing installs until someone agrees | `updates.rs` |
| LankaQR stalls without mobile data | The till draws the code itself; the customer's phone still needs a connection | `payment_qr.rs` |
| The new tax invoice format, required since 1 October 2026 | Follows Gazette 2481/22 | `tax_invoice.rs` |

## Changed

| Problem | What was done | How it is known |
|---|---|---|
| "Cash" pressed instead of "Card" | Corrected beside the sale, while its drawer is open ([ADR-033](adr/0033-a-payment-is-corrected-beside-its-sale.md)) | `cash_sessions.rs`, `mistakes.rs` |
| Card slips and the till differ | Closing compares the card machine and the bank's app with the till | `cash_sessions.rs` |
| 20,000 typed for 2,000; 1,000 items for 10 | "Is that right?" Enter goes back to the number | `mistakes.rs` |
| The change did not show while cash was typed | **A fault found on the way**, fixed | `mistakes.rs` |
| Discounts below cost | Need a manager; deals and prices below cost are marked | `mistakes.rs`, `deals.rs` |
| Refunds larger than the cash in the drawer | Need a manager, who is not told how much is missing | `cash_sessions.rs` |
| Printers that change their address, drawers that don't open | Steps in three languages, and "Look for it on the network" | `operations.rs`, `phone.rs` |
| A misspelled name finds nothing | The nearest names are shown; Enter alone adds none of them | `spelling.rs`, `goods.rs` |
| Items without a barcode | Price labels with a number of the shop's own ([ADR-034](adr/0034-price-labels-and-the-shops-own-barcodes.md)) | `labels.rs`: read back by a decoder |
| An unknown barcode on goods the shop has | "It's on a product I have", also for cartons | `goods.rs` |
| Moving from another system loses stock and shelves | The CSV import takes both, makes missing categories, reads "Rs. 1,250.00", and names the columns it leaves out | `import.rs` |
| Buttons that move | A new quick item goes last; a manager arranges them for every till | `catalog.rs` |
| Sizes stood as M, L, S beside the bill | **A fault found on the way**, fixed | `catalog.rs` |
| No kitchen printing | Tickets by category; only what is new prints, what is taken off prints as cancelled, and a ticket waits for its printer ([ADR-035](adr/0035-orders-are-carts-and-tickets-are-kept.md)) | `orders.rs` |
| No open tables, no split bills | Tables with totals and times, moved or split; the order is a parked sale, so it survives a power cut | `orders.rs`, crash runs |
| Menu items a till cannot describe | Notes and extras on an item, with their own price, tax and stock | `orders.rs` |
| A menu's last line under a phone's home bar | **A fault found on the way**, fixed | `phone.rs` |
| A quantity typed just before a scan could undo the scan on a slow computer | **A fault found on the way**, fixed: changes to a bill keep the order they were asked for | `cart.rs`, `safeguards.rs` |
| A power cut in the first second of a new till left a file it then called encrypted | **A fault found on the way**, fixed: a file nothing was written to is made anew | `encryption.rs`, crash runs on Windows |
| "Do you have it in blue?" means a walk to the shelf | The menu of sizes and colours says how many are left of each | `goods.rs` |
| On an upright tablet the item scanned last had no name; on small phones in Tamil some words were taken apart | **Faults found on the way**, fixed. The layout test now also notices broken words | `phone.rs` |
| On a Mac, looking for USB scanners a second time stopped the whole till | **A fault found on the way**, fixed: one lasting thread looks for them | `hidpos.rs`, `operations.rs` on macOS |
| Reordering by guesswork | "What to order": what sells in a week, how long the stock lasts, how much to buy, by supplier; printed, as PDF or CSV | `figures.rs` |
| VAT added up by hand at month's end | The VAT of any days by rate and the tax invoices with the buyers' numbers, for the accountant ([ADR-036](adr/0036-dated-rates-and-tax-invoices-in-the-cloud.md)) | `figures.rs`: equal to the sum of the receipts |
| SSCL changes on a date | A new rate, also of the service charge, is entered ahead with its day | `figures.rs` |
| Tax invoices stood on one till only | They go to the cloud with the sales, and come back with a restored till | `restore.rs` |
| The stock and product lists, and a sale found by its number, grow slow with the shop; every second read of a large shop slow at random | **Faults found on the way**, fixed: 8.3 s became 17 ms | [Measured](perf/2026-12-31.md), `reads.rs` |

## Does not apply, or waits

- **Printed prices (MRP), batches and expiry dates:** left out by the owner's choice. The till does not stop a sale
  above the printed price.
- **Card machines, bank payouts and fees:** need a bank or a provider.
- **Links to accounting and online shops, and anything shared live between branches:** need accounts and hosting.
- **Approved POS machines:** the VAT (Amendment) Act No. 14 of 2026 asks VAT-registered businesses for an approved
  secured POS within three months of a date to be set. By August 2026 its technical rules were not published.
