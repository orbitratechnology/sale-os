# ADR-044: The next shop starts from this one's setup file

- **Status:** Accepted
- **Date:** 2027-01-02
- **Extends:** ADR-037

## Context

An owner who opens a second shop did everything again: taxes, settings, categories, deals. Only products could be carried
over, as a list, and a backup is the whole first shop with its sales and staff.

## Decision

- **One file with what was chosen and nothing that happened** ([setup-file.md](../setup-file.md)). It is JSON with a
  version, in a ZIP with the photos, so it can be read without Sale OS.
- **Each setting says whether it goes along** (`travels` in `shop_setup.rs`). A new setting without an answer fails a
  test. The bank's QR code stays: with it, one shop's customers would pay another shop.
- **No ids in it.** Things name each other by their place and get new ids. Two shops that started alike are two shops, in a
  cloud too.
- **For a new shop only.** Mixing a file into a shop that sells raises questions of whose price counts, and a second till
  of the same shop joins the main till (ADR-041).
- **Trusted for nothing.** It may come from a chat or a stranger: sizes are limited, and every value passes the checks for
  what is typed.
- **All or nothing.** The shop is made in the one transaction that makes every shop.

## Consequences

- It is not locked. Prices are on the shelf anyway; what goods cost is left out unless the owner says otherwise.
- Suppliers are not in it: Sale OS knows them only from deliveries, which happened in the first shop.
- The logo stays with the shop, as its name does.
- A field that is added later raises `formatVersion`, and older apps then say that they need an update.
- 4,200 products with photos (84 MB) take a few seconds to write and to make a shop of.
