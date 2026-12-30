# ADR-031: What a sale costs: two prices, deals, charges and whole cash

- **Status:** Accepted
- **Date:** 2026-12-30
- **Extends:** ADR-004

## Context

Shops in Sri Lanka sell the same goods at a retail and a wholesale price, run offers such as "3 for 500",
add a service charge, may owe SSCL (a levy on turnover), and take cash in whole rupees. Each of these can
make a receipt, a refund, a tax figure or a report disagree with another by a cent, or by much more.

## Decision

One function prices a cart: `pos_domain::pricing::price_cart`. Screens, receipts, refunds and the cloud
check use what it says and add nothing up again. Its steps, in order:

1. **The price.** A variant has a price and may have a second one. The whole sale is retail or wholesale
   (`carts.wholesale`); an item without a second price costs the same in both. A cashier needs a manager
   to turn it on, unless `prices.wholesale_needs_manager` is off. Turning it off needs nobody.
2. **Deals** (`deals.rs`): some for one price, some free with some more, a set for one price. A deal is
   worked out as a **discount on the lines** it takes items from, under the deal's name. An item is in one
   deal at most; the till looks for what is best for the customer. Whole items only.
   - A line whose price or discount somebody set, or whose price is on its label, is left alone.
   - Wholesale sales have no deals: they have prices of their own.
   - What a deal takes off is the shop's, not the cashier's: it never needs an approval.
3. **Discounts** of the line and of the whole sale, as before (ADR-004).
4. **The service charge**, on what is left, and then the **levy**, on that and the service charge. Both are
   off until a rate is set. Each is a line of its own on the bill, shared out over the lines so that a
   return gives back its part. The service charge can be taken off one sale, which is audited.
5. **Tax**, on all of it.
6. **Cash rounding**, only where all of the money is cash, to `cash.rounding_increment`. Refunds in cash are
   rounded the same way. An amount that would round to nothing is taken as it is.

A sale keeps the names and the amounts of all of this as they were. Later changes to prices, deals and rates
never reach it.

In data shared with the cloud these are **optional fields**, absent where there is nothing to say, so
yesterday's records and other versions stay valid (E17-T01). `deal.upserted` is new.

## Consequences

- Refunds, tax, reports and tax invoices need no rules of their own for deals: a line cost what it cost.
- The best use of several deals on the same items is searched for within limits (every order of the best four,
  and fewer of the first). Against an exhaustive search over 20,000 random carts it was never more than 1%
  dearer, and never dearer than no deal.
- Whether SSCL may be shown to customers as a line is for the shop's accountant to say. The setting says so.
- The independent price check (`tests/pricing_reference.rs`) covers charges, deals and rounding too.
