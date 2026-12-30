# Audit against POS best practice

On 2026-12-30 the owner gave a list of what a first-rate point of sale must do. This compares it with Sale OS,
says what was changed and where that is tested. What is still open is at the end.

## 1. Speed and reliability

| Asked for | Sale OS | How it is known |
|---|---|---|
| Works without the internet, sends later | Every sale is written to the till's own database and sent in the background | `crates/sync-e2e`: several tills over a network that fails |
| Under 100 ms for a scan, a total, a discount | A scan takes 8 ms on the development machine; with 50,000 products 95% stay under 14 ms | [`docs/perf`](perf/README.md), `work.rs` |
| Light on old PCs | **Now measured:** the window is there in 0.4 s; 190 MB of memory at most over a day of 500 sales; 0.1% of a processor core when idle | [`cargo xtask footprint`](perf/2026-12-30-footprint.md), weekly |
| One payment, one sale | **Fixed:** when an answer got lost, the till said "the cart changed". Completing the same cart again now shows the finished sale | `payments.rs` |

## 2. The cashier

| Asked for | Sale OS | How it is known |
|---|---|---|
| Everything by keyboard | **Added:** keys for each way to pay, printing, prices, the whole-sale discount and wholesale; F1 shows them all | [`docs/keyboard.md`](keyboard.md) |
| The scanner is always heard | **Fixed three faults:** a scan became the quantity being typed; it was ignored under a dialog; its Enter could press a dialog's button ([ADR-029](adr/0029-scans-are-heard-everywhere-in-the-checkout.md)) | `scan.rs`: each fault was a failing test first |
| Easy to read, large buttons | Met: contrast is tested, sizes follow touch | `colour.rs`, `style.rs` |
| Park a sale with one key | **Fixed:** F5 parks at once; a parked sale comes back while another is open | `checkout.rs` |
| Split payments that are not lost | **Fixed:** recorded payments stay with the cart through a step back, a lock and a power cut | `payments.rs`, the crash runs |

## 3. Hardware

| Asked for | Sale OS | How it is known |
|---|---|---|
| Talks to printers, drawers, scales and displays directly | Met in code, for Windows, macOS, Linux and Android | `crates/pos-device-hw/tests`, against emulators |
| A printer in trouble does not stop the sale | **Fixed:** the receipt was forgotten at the next sale. It now waits, and prints when the printer is back | `printing.rs`, `safeguards.rs` |
| The amount goes to the terminal | **Added:** QR payments with the exact amount in the shop's own code ([ADR-032](adr/0032-qr-payments-with-the-amount.md)). Card terminals need a bank | `payment_qr.rs` |

## 4. Stock, prices, control

| Asked for | Sale OS | How it is known |
|---|---|---|
| The last item sold on two tills | Both sales are kept, and the stock below zero is flagged. **Added:** the owner sees it on the web; "Correct the count" at the till | `sync_facts.rs`, `office.rs`, `records.rs` |
| Wholesale, bundles, buy one get one, weights, tax in or on the price | Weights and both tax ways were there. **Added:** wholesale prices, deals, service charge, SSCL, whole rupees in cash ([ADR-031](adr/0031-what-a-sale-costs.md)) | `pricing_reference.rs` works each scenario out a second time |
| A manager's card or PIN, and a log nobody can change | The PIN and the log were there. **Added:** staff cards ([ADR-030](adr/0030-staff-cards.md)) | `staff_auth.rs` |
| Shifts, cash drops, a blind count | **Added:** cash to the safe, paid in and out; everybody counts blind, managers too | `cash_sessions.rs` |

## 5. The law, and power cuts

| Asked for | Sale OS | How it is known |
|---|---|---|
| Tax receipts with the shop's own lines | VAT, tax invoices, header and footer were there. **Added:** service charge and SSCL lines, names in a second language | `crates/pos-receipts/tests/golden` |
| The unfinished sale comes back after a power cut | It did, but without its recorded payments. **Fixed** | [Crash runs](perf/crash-harness.md) |

## Still open

- **Card terminals** need a bank's or provider's documents and test equipment.
- **QR payments** have to be tried with the bank's app before a shop relies on them.
- **Real hardware**: scanners, printers, drawers, scales, card readers, and an old till PC with Windows.
- **SSCL** on receipts and invoices is for the shop's accountant to confirm.
- **Customers and store credit** were left out by the owner's choice.
- The new Sinhala and Tamil texts should be read by someone who speaks them.
