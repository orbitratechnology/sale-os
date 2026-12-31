# ADR-036: A new rate waits beside the old one, and tax invoices leave the till

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-031

## Context

A government announces a new rate of SSCL weeks before it begins. VAT rates already had a first and a last
day. The service charge and SSCL were one number each: somebody had to change it at midnight.

At the end of the month the shop's accountant needs the VAT by rate and a schedule of the tax invoices with
the buyers' tax numbers. Both stood only on receipts. A tax invoice was also the one paper of the till that
its copy in the cloud did not have: a till restored from there would have given its number out again.

## Decision

**Rates**

- `charges.service_change` and `charges.levy_change` hold `{"ppm", "from"}`: another rate from a day on. A sale
  uses it once its business date is that day or later. Finished sales keep the rate they were made with.
- When the day has come, the change **is** the rate: the settings show it as such. A rate set by hand ends a
  change that has begun, and a new change first turns the last one into the rate. Nothing runs at midnight, so
  a till that was switched off has the right rate too.

**VAT**

- The report adds up what each sale and return **recorded**, never the rates of today. By rate, plus what was
  sold without VAT, it is the sum of the receipts to the cent, and a test holds it to that.
- A return keeps its tax in one sum. It is shared out over the rates of the line it came from, as the tax was.

**Tax invoices**

- Issuing one writes `tax_invoice.issued` v1 with the whole document. The cloud checks it against its sale and
  keeps it. A restored till has the paper back as it was, and its numbers go on after it.

## Consequences

- Rates can be entered the day they are announced.
- A tax credit note for goods that come back is still not made. The report says which buyers need one.
- The VAT is that of one till. A shop with several tills adds them up until the cloud has this report.
- Tax invoices issued before this version stay on the till, in its backups and in the full export.
