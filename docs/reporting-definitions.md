# Reporting definitions (E14-T01, PRD §15)

Every report figure is defined here, and the queries in
`crates/pos-local-db/src/report_queries.rs` implement exactly this. All amounts are integer
minor units; nothing is converted to floating point.

## Scope

- **This device only** (Stage 2). Reports read the local database: the sales, returns and
  stock movements recorded on this till. Stage 3 adds "Cloud — last synced HH:MM" and
  "Fully synchronized".
- **Live only.** Practice (sandbox) sales and returns are excluded from every report.
- **Days are business days.** A sale belongs to the `business_date` it was given when it
  was made, in the business's time zone (a sale at 23:30 in Kolkata is on the Kolkata date,
  whatever the UTC date). A range `from..to` is inclusive.
- Sales are counted on their own business date; returns and refunds on **the return's**
  business date (not the original sale's).

## Sales summary (per day and for the range)

| Measure | Definition |
|---|---|
| Sales | Number of completed live sales |
| Gross sales | Σ `sales.subtotal_minor` = Σ of each line's quantity × unit price charged, before discounts. Tax-inclusive when prices include tax, tax-exclusive when they do not (the till's tax mode is shown with the report) |
| Line discounts | Σ `sales.line_discount_total_minor` |
| Order discounts | Σ `sales.order_discount_total_minor` |
| Discounts | Line discounts + order discounts. Deals ("3 for 500") are line discounts |
| Service charge | Σ `sales.service_charge_minor` − Σ `return_lines.service_charge_minor`; shown when there is any |
| Levy (SSCL) | Σ `sales.levy_minor` − Σ `return_lines.levy_minor`; shown when there is any |
| Tax | Σ `sales.tax_total_minor`: the tax captured on each sale snapshot |
| Cash rounding | Σ `sales.rounding_minor` − Σ `returns.rounding_minor` (ADR-004; not a sale) |
| Sales total | Σ `sales.total_minor`: what customers were charged, including tax and rounding |
| Returns | Number of live returns |
| Refunds | Σ `refunds.amount_minor` (what was paid back, including tax) |
| Refunded tax | Σ `returns.tax_minor` |
| **Net sales (incl. tax)** | Sales total − cash rounding − refunds |
| **Net sales (excl. tax)** | Net sales (incl. tax) − (tax − refunded tax) |

So, before any returns and with prices including tax: gross − discounts + service charge + levy =
sales total − rounding; with prices excluding tax, tax is added on the left. The service charge
and the levy are part of the sales total and of both net figures.

## Payment mix (tender totals)

Per tender type, for sales in the range: the number of tenders and Σ `tenders.amount_minor`
(the amount **applied to the sale**: for cash, what was handed over less change). Confirmed
tenders only. Each type is split by who confirmed it: **recorded by the operator**
(card on a separate terminal, transfer, QR, cash) or **confirmed by a payment provider**
(none until payment integrations exist). Refunds per type are listed separately for returns
in the range, and **net** = taken − refunded.

A payment that was corrected (ADR-033) counts as what it was, on the day of its sale: once "Cash" is
corrected to "Card", every figure here has it under card.

## Closing the drawer

| Measure | Definition |
|---|---|
| Expected cash | Float + cash kept from sales − cash refunds + paid in − paid out − taken to the safe |
| Variance | Counted − expected |
| Card machine, bank app | What was typed at closing for a way to pay, against Σ payments − Σ refunds of that kind in the session. "Not checked" where nothing was typed |

## Top products

Per variant, for the range: quantity sold = Σ `sale_lines.quantity_milli` of sales in the
range, **less** Σ `return_lines.quantity_milli` of returns in the range; value = Σ
`sale_lines.total_minor` (after discounts, as charged) less Σ `return_lines.refund_minor`.
Returns are netted in the period they happen, so a return of an item sold last month lowers
this period's figures. Ranked by net quantity or net value; ties by name. The name is the
name on the most recent sale line (sale lines keep the name at the time of sale).

## Stock

From the balance projection (`stock_balances`), i.e. **calculated from recorded
movements, not a physical count** (PRD §6.6). Per stock-tracked variant: sellable on hand,
damaged on hand, low-stock threshold, and status:

- **Negative**: sellable < 0;
- **Low**: a threshold is set and sellable ≤ threshold;
- **OK**: otherwise.

Archived products are left out. The low-stock report is the Low and Negative rows.

## VAT (REP-009)

What the sales and returns of the days recorded, never the rates of today (ADR-036). Live only, this device only.

| Measure | Definition |
|---|---|
| Sales, VAT, per rate | Σ `taxable` and Σ `tax` of each sale's `tax_breakdown_json`, by name and rate |
| Refunds, per rate | Σ `return_lines.refund_minor`, its tax shared over the rates of the line it was sold on as that line's tax was |
| Sales without VAT | Σ `sale_lines.total_minor` of lines with no tax, less Σ refunds of such lines |
| Total | Σ (`total_minor` − `tax_minor`) of the lines with a tax, each once: one with two taxes stands under both rates |
| Tax invoices | Those issued on the days, whenever the sale was: number, day, buyer's TIN and name, value of supply, VAT, total, and the tax of what came back since |

So the total + the VAT of all rates + sales without VAT = sales total − cash rounding, and the same holds for the
refunds. A zero-rated sale has a row of its own; an exempt one is without VAT. The service charge and SSCL are in
the taxable amount of the lines they were added to. VAT on what the shop bought is not known here.

## What to order (INV-012)

Per stock-tracked, active item that sold, or has a low-stock threshold:

| Measure | Definition |
|---|---|
| Sold | −Σ of the `sale` and `return_*` movements of the days looked back at (2, 4, 8 or 12 weeks, today included), other tills' included, practice left out |
| Days | The days looked back at, or since the item's first movement where that is later; at least 7 |
| Sold a week | Sold ÷ days × 7 |
| Lasts | On hand ÷ (sold ÷ days), in whole days; what is below zero counts as none |
| Order | What sells in the weeks asked for (1, 2, 4 or 8), or the threshold where that is more, less what is on hand; rounded up to whole units, for grams and millilitres to hundreds |
| Supplier | The one named on the last goods received |
| Cost | Order × the unit cost of the last goods received, or the product's own cost |

Only items to order are listed, those gone soonest first. It is a suggestion: goods already on their way are not
known, and an item that was sold out for a while sells more than its figures say.

## Gross margin

Not shown (REP-007, P1): the cost snapshot on sale lines exists, but there is no valuation
policy yet.
