# The shop setup file

**Settings → Business → Save this shop's setup** writes how a shop is set up as one ZIP file. A new shop starts from it
with **Start from a setup file** on the first screen. Why it is as it is: [ADR-044](adr/0044-the-next-shop-starts-from-this-one.md).
In code: `crates/pos-application/src/shop_setup.rs` (what is in it) and `crates/pos-local-db/src/setup_file.rs` (the ZIP).

```text
setup.json
photos/<place>.jpg    the photo of the product at that place in `products`
```

## setup.json

Money is in the smallest unit of the currency, quantities in thousandths, rates in parts per million, days as
`YYYY-MM-DD`. **Nothing has an id.** Things name each other by their place in a list, the first being 0.

| Field | Meaning |
|---|---|
| `format`, `formatVersion` | `"sale-os-setup"`, `1`. A reader refuses a higher version and says that the app needs an update |
| `appVersion` | the app that wrote it |
| `countryCode`, `timezone`, `currencyCode`, `pricesIncludeTax` | of the shop. The new shop has the same |
| `settings` | `{ key: value }` as in [settings.md](settings.md), without those that stay (below) |
| `taxRates[]` | `{ name, ratePpm, from, to }` |
| `taxCategories[]` | `{ name, isDefault, rates: [place] }`. One is the default |
| `categories[]` | `{ name, parent: place or null, sortOrder, icon?, colour? }`. A category stands after the one it is in |
| `products[]` | `{ name, otherName?, description?, category, productType, unit, taxCategory, quick, icon?, colour?, variants[] }` |
| `variants[]` | `{ sku?, options?, price, wholesalePrice?, cost?, trackStock, lowStockThreshold?, scanQty, shelf?, barcodes? }` |
| `barcodes[]` | `{ code, symbology, qualifier, packQty }` |
| `quickOrder` | the quick items in their order, where someone arranged them |
| `extrasCategory` | the category whose products go on other items |
| `deals[]` | `{ name, offer, items: [{ product: place, quantity }], firstDay, lastDay, active }` |

A field that is not in this table is an error. Archived products, categories and rates are left out, and so is a deal
that does not hold without them.

## What is not in it

- What happened: sales, returns, stock, cash, the activity log.
- Who it is and who works there: name, address, telephone, email, tax number, logo, staff, PINs, cards.
- Settings that say something of this shop alone: the bank's QR code (`payments.qr_code`), the greeting on the
  customer's screen, and the shop's own lines at the top and the bottom of receipts.
- Printers and other devices, keys, and the cloud.
- What goods cost, unless the owner turns it on for this file.

The file is not locked, and the page says so.

## Reading one

All of it is read and checked before anything is asked: sizes, checksums, every value by the rules for what is typed,
every place, and that no barcode or product code is on two products. A file is refused over 1 GiB, 50,000 products or
200,000 items. The shop and everything from the file are then made in one transaction.
