# Checkout keyboard map (E09-T05)

Every checkout action works from the keyboard. The screen is never left to do any of them.

| Key | Action | Notes |
|---|---|---|
| *scan* | Add the item | Whatever is open over the bill: a field gives back what it held, a dialog closes, and payment goes back to the bill while no money is recorded. Where a scan cannot be taken the till beeps and says why ([ADR-029](adr/0029-scans-are-heard-everywhere-in-the-checkout.md)) |
| `F1` | Keys | All of these on one page |
| `F2` | Search products | Type; `↑`/`↓` choose; `Enter` adds; `Esc` closes |
| `Shift+F2` | Show or hide the items | The items to pick by sight stand beside the bill: quick items, all products, or one category, in the layout this till uses (Gallery, Tiles, Compact or List). A press adds one; a product with variants asks which, at the item. Hiding them is the Scan layout: the bill gets the whole width, for a shop that only scans. The till remembers, and the same key brings the last layout back. In a window with no room for both, and on a phone, the same items open over the bill and stay open until `Esc` or Done |
| `F3` | Change the selected line's quantity | Typed inline; `Enter` saves, `Esc` cancels. Zero is refused: use `Del` |
| `Shift+F3` | Weigh the selected line again | With a scale set up (E20-T06), for items sold by kg or g: the line takes the scale's stable weight. Items sold by weight are also weighed when they are scanned or picked; a refusal (moving, nothing on the scale, below zero, overloaded) says why and offers "Weigh again" or "Type the weight" |
| `F4` | Discount on the selected line (%) | Empty removes it |
| `Shift+F4` | Discount on the whole sale | |
| `Shift+F8` | Change the price of the selected line | With a reason; a cashier needs a manager |
| `Shift+F7` | Wholesale prices for the whole sale, or retail again | A cashier needs a manager to turn them on, unless the shop switched that off |
| `Del` | Remove the selected line | |
| `↑` / `↓` | Select the previous or next line | |
| `Numpad +` / `Numpad −` | One more or one fewer of the selected line | Whole-unit items only, never below one |
| `Ctrl+E` (`⌘E`) | Extras and a note on the selected line | In a restaurant or a cafe (POS-022, POS-023). `Enter` in the note is Done |
| `Shift+F9` | Send the order to the kitchen | What is new, and what was taken off (POS-024). An order for a table goes back there by itself |
| `F5` | Park the cart | At once, for the next customer (POS-012). The message offers a name for it, and the way back; at most 20 per till. Not while money is recorded for it |
| `Shift+F5` | Tables | In a restaurant or a cafe: a table's number or name and `Enter` opens it. Elsewhere, and from the tables page: |
| | Parked carts | Oldest first; `↑`/`↓` choose, `Enter` resumes (a sale that is open is parked for it; prices are checked again), Discard… asks a reason (a cashier needs a manager); `Esc` closes |
| `F6` | Products | The product list and editor; `Esc` comes back to the till |
| `F7` | Returns | Find a sale by its receipt number (or scan the receipt), choose what comes back, refund; `Esc` steps back |
| `F8` | Sales | Sales history: filter by date, receipt number, cashier and payment; open a sale for its detail, receipt, reprint and "Return items"; `Esc` steps back |
| `F9` | Pay | The payment panel: cash (empty + `Enter` pays exact), card and other external tenders, splits. Its own keys are below |
| `Ctrl+P` (`⌘P`) | Print the receipt | Of the sale just completed; while selling, of the last one. With an order for a table open: its bill, for the guests to see before they pay (POS-025) |
| `F10` | Cash drawer | Open with a float, take cash to the safe, pay in or out, close with a count. Counts are blind (a setting lets managers see the expected cash meanwhile); managers see the variance and the Z summary; `Esc` comes back |
| `Shift+F6` | Stock | Everyone: stock on hand (OK / Low / Negative) and each item's history. Managers and owners also receive goods, enter opening stock, adjust with a reason and write off; scan to add lines (a second scan adds to the line); `Esc` comes back |
| `Ctrl+K` (`⌘K`) | Find anything | Type part of a name: a screen, an action or a settings page; `↑`/`↓` choose, `Enter` goes there |
| `Ctrl+,` (`⌘,`) | Settings | |
| `F12` | Lock | Signs out; the cart is kept for the next sign-in |
| `Esc` | Back | Closes an editor, search or message, and returns to scanner-ready |

`F11` was Stock until December 2026. macOS and most Linux desktops keep `F11` for themselves, so
Stock moved next to Products.

On a Mac the function keys need `fn` unless "Use F1, F2, etc. keys as standard function keys" is on
in System Settings → Keyboard. Everything is also in the menu bar, the rail at the left and `⌘K`.

## While money is taken

| Key | Way to pay |
|---|---|
| `Enter` | The exact amount in cash, or what was typed |
| `F2` | Cash |
| `F3` | Card: on the terminal where one is set up, else recorded by hand |
| `Shift+F3` | Card recorded by hand, beside a terminal |
| `F4` | Bank transfer |
| `F5` | QR payment |
| `Shift+F5` | Another way |
| `Esc` | Back to the bill. What was recorded stays with the sale, also through a lock or a power cut |

## Everywhere

| Key | What it does |
|---|---|
| `Tab`, `Shift+Tab` | To the next or the previous group: the rail, the search field, the categories, the items, the bill |
| `←` `↑` `→` `↓` | To the neighbour in the group: items, categories, tables, people at the sign-in, kinds of shop, pages of the settings, reasons to pick |
| `Home`, `End` | To the first and the last of it |
| `Enter`, `Space` | Presses what has the outline |
| `Enter` in a field | To the next field; in the last one it does what the form is for |
| `Esc` | One step back: closes a menu, a dialog, a page |

The arrows belong to a group only while someone came to it with the keyboard. After a click on an item
`↑` and `↓` still choose a line of the bill.

## Why `+`/`−` are on the numpad

A keyboard-wedge scanner types like a keyboard. In scanner-ready mode the app treats every
printable key as the possible start of a scan (E07-T01), and Code 39 barcodes can contain
`-` and `+`. Wedge scanners send main-row keys, never numpad keys, so the numpad `+`/`−`
cannot be confused with scanner input. The scan detector lets those two keys through.

## Sign-in

The PIN pad takes digits from the keyboard, `Backspace` deletes the last one, and `Enter`
signs in once four or more digits are entered.

## Products and the editor

`Esc` goes back (editor → list → till). In the editor, a scan while no text field has focus
adds the barcode to the selected variant; a scan into a variant's barcode field adds it to that
variant. `Ctrl+S` (`⌘S`) saves the editor and the business page.
