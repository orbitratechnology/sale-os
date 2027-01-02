# Audit: where JSON helps

On 2027-01-02 the owner asked how and where JSON can help Sale OS. JSON is the plain text form in which programs keep and
exchange data. This went through the code, measured a test shop, and read the tax office's own documents.

## Right as it is

| Where | How it is used |
|---|---|
| Between tills and with the cloud | 19 kinds of event, each with a fixed form in [`contracts/events`](../contracts/events). GitHub refuses a change that an older till could not read |
| Receipts and tax invoices | Each is kept whole, so an old one prints as it did |
| Settings, texts, colours, printer models | One checked list for each |
| The full export | Tables as CSV, with a description in JSON ([export-format.md](export-format.md)) |
| Google Drive, OneDrive | They speak nothing else |
| Support report, logs, speed records | For programs to read |

## Where it stays out

- **Money, stock and sales** are columns of the database. In JSON they would be slower to sum and easier to get wrong.
- **What owners and accountants get** is paper, PDF and CSV. People do not read JSON.

## What was changed

| Found | Done |
|---|---|
| A second shop was set up by hand all over again | [A setup file](setup-file.md), from which a new shop starts ([ADR-044](adr/0044-the-next-shop-starts-from-this-one.md)) |
| Events and receipts were over a third of a till's data, and every backup copied them | They are kept packed ([ADR-045](adr/0045-events-and-receipts-are-kept-packed.md)), measured in [`docs/perf`](perf/2027-01-02-packed.md) |
| A stored receipt has a version, and nobody looked at it | One from a newer app asks for an update, and is not guessed at |
| Nothing held on to what earlier versions stored | `crates/pos-local-db/tests/stored_forms.json` has one of every form, written by the versions themselves; a test reads them all |

## Not now

- **Names for unknown barcodes** from Open Food Facts: its Sri Lankan page showed 909 products. It needs the internet, and
  would send the barcodes of a shop to others.
- **Invoices to the tax office:** see below.

## The tax office

What its own documents say, for the day a shop is registered for VAT. The facts with their sources are in
[D-02](backlog/03-decisions.md#d-02-draft-sri-lanka-compliance-profile-2026-11-20-to-be-confirmed).

- Invoices are to go to its system (RAMIS) through a Web API, in time from every VAT-registered business. The form of the
  data is not published; businesses ask for it.
- What was sent cannot be changed, only corrected with a tax credit or debit note. **Sale OS does not make those yet.**
- The VAT Act asks for a till that the Commissioner-General approved, from a day that is not set yet. **Sale OS has to be
  approved before it can serve a VAT-registered shop after that day.**
