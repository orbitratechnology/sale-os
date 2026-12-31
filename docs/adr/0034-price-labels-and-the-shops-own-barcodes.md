# ADR-034: Price labels, and the shop's own barcodes

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-014, ADR-022

## Context

Clothes, cosmetics from small makers, loose goods packed in the shop: much of what a shop sells has no barcode, and
the cashier types its name or price from memory. Shops fix this with a label printer and a second program whose
numbers the till does not know. Label printers all have their own drivers and command languages (ZPL, TSPL, EPL).

## Decision

- **The number belongs to the till.** Goods without a barcode get an EAN-13 when their first label is made. It begins
  with a range GS1 keeps for shops' own use: 29, or the next one down to 20 or 04 where the shop's scale labels use
  29. Then come the till's own two digits and eight that count up. Two tills that are offline never give the same
  number. A number is never given again, also when its product is archived.
- The number is **saved with the product before anything is printed**. A label that exists always scans. Giving
  numbers needs a manager; printing labels does not.
- **Retail numbers print as EAN bars**, the way the maker prints them; anything else as Code 128. A label too narrow
  for bars a scanner reads says the number in print, and the screen says so before.
- Labels are a **PDF** at exact size, for sticker sheets on any office printer and for label printers through their
  own driver, or come out of the **receipt printer**. On rolls, a bar is a whole number of dots of a 203 dpi printer.
- Every kind of label is **read back by a decoder** in the tests, at the size it is printed.

## Alternatives

- Speaking ZPL and TSPL to label printers: two more languages to test on printers we don't have. The driver of the
  printer prints a PDF of the label's size as well.
- Random numbers, or numbers from the product's id: they can collide between tills without anybody noticing.

## Consequences

- One new item takes a scan, a press and a sticker, and scans at every till of the shop.
- PDF programs that "fit to page" make labels too small; the screen says to print at 100%.
- Numbers that begin with 29 mean nothing outside the shop, as GS1 intends.
