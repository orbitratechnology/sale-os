# ADR-030: Staff cards sign in and approve

- **Status:** Accepted
- **Date:** 2026-12-30
- **Extends:** ADR-013

## Context

Typing a PIN for every approval is slow at a busy counter, and PINs are seen over shoulders. Shops give
their staff a card, a tag or a printed barcode. Their readers type like a keyboard, as scanners do.

## Decision

- An owner gives a person **one** card in Settings, Staff, by holding it to the reader. The card alone says
  who it is: no name is chosen and no PIN is typed. PINs keep working, and everyone keeps one.
- What the reader types is kept as an **Argon2id hash** with the PIN's parameters. The salt comes from the
  business, not the person: one slow hash then tells whose card it is, instead of one for every person. The
  same card means nothing in another business. The hash travels with the staff record, as the PIN's does,
  and like it is left out of exports, conflicts and payloads that are shown.
- A card is 6 to 64 characters; letters count the same in either case. A bank card's number or stripe is
  refused before it is looked at (`CARD_DATA_REJECTED`).
- A card nobody has is audited (`auth.login_failed`, `with: card`). Five in a row and the till waits 30
  seconds, then longer, as for PINs. The count is in memory: every guess costs a slow hash anyway.
- Someone locked out for wrong PINs still gets in with their card. Guessing one says nothing of the other.
- Sign-ins and approvals say in the audit log that a card was used.
- **At a PIN pad** a reader's keys are told from a person's by speed, and by there being at least six: a
  PIN typed very fast is still a PIN. A reader's Enter never sends one, so a card held to the reader over
  someone's pad is not a wrong PIN of theirs.

## Consequences

- Whoever holds a card is that person, until an owner takes the card back. Cheap tags can be copied; the
  settings say so in plain words, and a shop that minds uses PINs.
- A reader that types fewer than six characters, or slower than a scanner, cannot be used.
