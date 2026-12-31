# ADR-035: An order is a cart, and the kitchen's tickets are kept until they print

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-009, ADR-014, ADR-024

## Context

A restaurant sells the way a shop does, but later: people sit down, order, order more, and pay in parts. Meanwhile
a cook has to know what to make, and nobody may cook what was taken back. Many tills solve this with a second
kind of document, the "order", that turns into a bill. The two then disagree: about prices, stock, or what was
cancelled.

## Decision

- **An order is a cart** with a few words more: its table or that it is taken away, a number, and what the kitchen
  has been told. An open table is a parked cart with the table's name. So it survives a power cut, is priced, taxed,
  discounted and refunded like any sale, and needs no second document.
- **An extra is an ordinary product** on a line that belongs to another line. Its price, tax and stock work as they
  always do. It has so many on each of its item; changing the item changes it too.
- **What the kitchen hears is the difference** between what it was told and what the bill says now. Something taken
  off prints as cancelled, before anything new. An item whose note or extras changed is cancelled and ordered again,
  because it is another dish.
- **A ticket is written in the same transaction as the order it tells of**, and printed after it, as a receipt is
  after its sale. A printer that is off holds up nobody: the ticket waits, the till says so in red, and tries again
  every 15 seconds for half an hour. A ticket that may be on paper is never printed again without being asked.
- **What was cancelled after the kitchen had it goes into the audit log.** Food that was served and then taken off
  the bill is money that went missing.
- **Printers are chosen by category.** The nearest category that has a printer decides; one printer can take
  everything else. The till's own receipt printer may do it too, for a cafe with one printer.
- Order numbers count from 1 each day at each till. They are for calling out; the receipt number stays the one that
  counts.
- After an order for a table is sent, or its bill printed, **it goes back to its table by itself**. Otherwise the next
  customer's items end up on it.
- A **split** takes items onto a new cart. What the kitchen was told moves with them, so nothing is cooked twice.
- All of it shows in restaurants and cafes, or where it is switched on.

## Alternatives

- Orders as documents of their own: two prices for one meal, and a conversion that can fail halfway.
- A screen in the kitchen instead of paper: needs a network, a second device and accounts. The tickets are kept as
  data, so a screen can show them later.
- Tables shared between tills and waiters' phones: needs the cloud or a server in the shop. Later.

## Consequences

- Tables live on one till.
- A line can only say one thing about itself: "one of the two without onion" is two lines.
- The kitchen's printer prints text in English, and dish names in either language of the shop.
