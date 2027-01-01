# Settings

<!-- GENERATED from crates/pos-application/src/settings.rs (REGISTRY). Do not edit:
     run `UPDATE_GOLDEN=1 cargo test -p pos-application settings_doc` after changing the registry. -->

Every business setting, its type and default. Owners change them in Settings (E04-T03);
each change is one transaction with an audit row (`settings.updated`) and a `setting.updated`
outbox event, and is refused with `CONFLICT_VERSION` if someone changed it meanwhile.

## Checkout

| Key | Type | Default | What it does |
|---|---|---|---|
| `business.kind` | one of "other", "cafe", "restaurant", "bakery", "grocery", "supermarket", "fashion", "beauty", "pharmacy", "electronics", "hardware", "books", "services" | `"other"` | **What the shop sells.** How the checkout is laid out on every till that did not choose a layout of its own. |

## Branding

| Key | Type | Default | What it does |
|---|---|---|---|
| `brand.colour` | a colour's name, or `#rrggbb` | `"blue"` | **The shop's colour.** What is pressed and what is chosen has it, on every till and on the customer's screen. |
| `display.greeting` | up to 2 lines × 60 chars | `[]` | **Greeting on the customer's screen.** Shown while nobody is served, over the shop's name. Empty: a welcome in the till's language. |
| `display.idle` | one of "products", "pictures", "nothing" | `"products"` | **Beside the greeting.** Products with their prices pass by, or the shop's own pictures, or only the logo and the greeting. |

## Checkout

| Key | Type | Default | What it does |
|---|---|---|---|
| `cart.ask_above_quantity` | whole number 0–1000000 | `100` | **Ask when more than this many are typed.** The till asks whether a typed quantity above this is right, so that one zero too many is noticed. 0 never asks. |

## Inventory

| Key | Type | Default | What it does |
|---|---|---|---|
| `inventory.allow_negative` | true / false | `true` | **Allow selling below zero stock.** On: sell anyway and flag the item for a stock check. Off: refuse the sale and list the items. |

## Products

| Key | Type | Default | What it does |
|---|---|---|---|
| `catalog.default_unit` | one of "ea", "kg", "g", "l", "ml", "m", "cm", "box", "pack" | `"ea"` | **Unit for new products.** What a new product is sold by, in the product editor and for CSV rows without a unit. |
| `catalog.default_track_stock` | true / false | `true` | **Track stock for new products.** Off: new products are not stock-tracked unless you turn it on (editor) or the CSV says so. |
| `catalog.quick_order` | up to 2000 product ids | `[]` | **Order of the quick items.** Kept by "Arrange quick items". A new quick item goes last, so the others stay where hands know them. |

## Payments

| Key | Type | Default | What it does |
|---|---|---|---|
| `payments.qr_code` | payment QR code, or null | `null` | **The shop's QR code for payments.** The code your bank gave you, such as LankaQR. At payment it is shown with the exact amount in it. |

## Cash drawer

| Key | Type | Default | What it does |
|---|---|---|---|
| `cash.require_session_for_sale` | true / false | `true` | **Sales need an open drawer.** In live mode, a sale or a cash refund needs an open cash drawer session. Practice sales never do. |
| `cash.blind_count` | true / false | `true` | **Count without seeing what should be there.** On: nobody sees the expected cash until the drawer is closed. Off: managers and owners see it meanwhile. |
| `cash.rounding_increment` | one of 0, 5, 10, 25, 50, 100, 500, 1000 | `0` | **Round cash to the nearest.** In the smallest unit of the currency: 100 is a whole rupee. For sales and refunds paid all in cash. 0: no rounding. |
| `drawer.open_on_cash_sale` | true / false | `true` | **Open the drawer after a cash sale.** Sends the opening pulse through the receipt printer when cash is taken. Never for card-only sales. |

## Security

| Key | Type | Default | What it does |
|---|---|---|---|
| `discount.cashier_max_ppm` | rate (ppm) | `100000` | **Largest discount a cashier may give.** Above this, a cashier needs a manager's approval and a reason. |
| `discount.below_cost_needs_manager` | true / false | `true` | **Selling below cost needs a manager.** On: a cashier needs a manager for a discount that takes an item below what it cost. Off: only the limit above counts. |
| `prices.wholesale_needs_manager` | true / false | `true` | **Wholesale prices need a manager.** On: a cashier needs a manager's approval to sell at wholesale prices. Off: cashiers choose it on their own. |
| `returns.cashier_requires_approval` | true / false | `true` | **Cashier returns need a manager.** On: a cashier's return asks for a manager's PIN. Off: cashiers make returns on their own. |
| `payments.cashier_external_tender` | true / false | `true` | **Cashiers may record card and other external payments.** Off: only managers and owners can record a card, transfer or QR payment; cashiers take cash. |
| `security.lock_timeout_secs` | whole number 0–3600 | `300` | **Lock the till after this many idle seconds.** 0 never locks. The cart is kept for the next sign-in. |

## Receipts

| Key | Type | Default | What it does |
|---|---|---|---|
| `receipt.paper_width_mm` | one of 58, 80 | `80` | **Paper width (mm).** 58 mm prints 32 characters a line, 80 mm prints 48. |
| `receipt.auto_print` | true / false | `false` | **Print the receipt after every sale.** Off: the cashier prints when asked. |
| `receipt.names` | one of "first", "both", "second" | `"both"` | **Item names on receipts.** For products with a name in a second language: the first name, both, or the second name only. |
| `receipt.header_lines` | up to 5 lines × 48 chars | `[]` | **Extra lines at the top of receipts.** Up to 5 lines, e.g. opening hours. |
| `receipt.footer_lines` | up to 5 lines × 48 chars | `[]` | **Lines at the bottom of receipts.** Up to 5 lines, e.g. the returns policy. |

## Scanner

| Key | Type | Default | What it does |
|---|---|---|---|
| `scanner.variable_measure_rules` | up to 10 lines × 64 chars | `[]` | **Scale and price labels.** One rule per line: prefixes, layout, price|weight|count, decimals. E.g. `21 PPIIIIIVVVVVC price 2` or `2 PIIIIIXVVVVC price 2` (US). P prefix, I item, V value, X price check, C check digit. |
| `scanner.suffix` | one of "Enter", "Tab", "none" | `"Enter"` | **Key the scanner sends after a code.** Match the scanner's setting. "none" ends a code by the pause after it. |
| `scanner.max_key_gap_ms` | whole number 10–100 | `35` | **Fastest typing that counts as a scan (ms between keys).** Raise it for slow wireless scanners; people type far slower than any scanner. |
| `scanner.error_sound` | true / false | `true` | **Beep when a code is not found or an action is refused.** A short low tone. The message is always shown on screen too. |

## Taxes

| Key | Type | Default | What it does |
|---|---|---|---|
| `tax.registered` | true / false | `true` | **Registered for VAT.** Off: sales carry no tax and receipts show no tax and no tax number, whatever the rates below; no tax invoices. The rates are kept for when you register. Setup turns it off when no rates are entered. |
| `charges.service_ppm` | rate (ppm) | `0` | **Service charge.** Added to every bill after its discounts and before tax. 0: none. It can be taken off a sale, such as for takeaway. |
| `charges.service_change` | rate (ppm) and the day it begins, or null | `null` | **Another service charge from a day on.** The rate above holds until the day before. Sales keep the rate they were made with. |
| `charges.levy_ppm` | rate (ppm) | `0` | **SSCL or another levy on sales.** Added to every bill after the service charge and before VAT, on a line of its own. 0: none. Ask your accountant first. |
| `charges.levy_change` | rate (ppm) and the day it begins, or null | `null` | **Another rate of SSCL from a day on.** For a new rate that was announced: the one above holds until the day before. Sales keep the rate they were made with. |

## Orders

| Key | Type | Default | What it does |
|---|---|---|---|
| `orders.mode` | one of "auto", "on", "off" | `"auto"` | **Tables and orders.** Tables, takeaway, notes and extras on items, and tickets for the kitchen. auto: in a restaurant or a cafe. |
| `orders.tables` | up to 200 lines × 24 chars | `["1","2","3","4","5","6","7","8","9","10"]` | **Tables.** The tables, in the order they stand on the page: a number or a short name. Empty: orders are only numbered. |
| `orders.notes` | up to 30 lines × 80 chars | `["Less spicy","Extra spicy","No onion","Less sugar","No sugar","No ice"]` | **Notes to choose from.** Offered when a note is put on an item. Any other note can be typed. |
| `orders.extras_category` | category id, or null | `null` | **Extras.** The category whose products can be put on another item, such as extra cheese. They have their own price, tax and stock. |
| `orders.send_when_paid` | true / false | `true` | **Tell the kitchen when the bill is paid.** What was not sent before goes to the kitchen's printers when the bill is paid. Off: only what is sent by hand. |
