# ADR-033: A payment is corrected beside its sale

- **Status:** Accepted
- **Date:** 2026-12-30
- **Extends:** ADR-008

## Context

In a rush, "Cash" is pressed for a card. The drawer is then short in the evening and the card machine has more
than the till, and nobody can say why. A finished sale is never rewritten (RET-002), and a return with a new
sale would move stock and use up receipt numbers for a slip of the finger.

## Decision

- A manager, or a cashier with a manager's approval, says what a payment really was. This writes a
  **correction** (`payment_corrections`) beside the sale: who, when, from which kind to which. The sale, its
  payments and its receipt stay as they were recorded.
- The **last correction of a payment says what it counts as**. The view `payments` shows every payment that way.
  Everything that adds up money reads the view: the expected cash, the closing summary, the reports, the sales
  list and the export, which also names what was recorded first. Nothing else reads `tenders` for sums.
- The **whole payment** is corrected, never a part. A wrong amount is another matter: the sale is returned.
- Only while the **drawer it is in is open**: a counted drawer is final, and its summary is printed. A sale made
  without a drawer can be corrected on its day.
- What a **terminal confirmed** is never touched: the provider's word stands over ours.
- The till sends `sale.payment_corrected` v1 to the cloud, where the payment moves from one kind to the other in
  the figures of the sale's day.

At closing, the till asks for the totals of the card machine and the bank's app, shows how they differ from its
own, and prints it on the summary. What nobody checked is printed as "not checked". A cashier is not told the
difference, as with cash.

## Consequences

- A slip is found the same evening and put right in seconds, with a name on it.
- A receipt that is printed again still says "Cash". It is the record of what was handed over then.
- A report over days that are closed never changes.
