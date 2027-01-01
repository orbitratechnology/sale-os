# ADR-042: The shop picks its colour and its kind, and both are data

- **Status:** Accepted
- **Date:** 2027-01-01
- **Extends:** ADR-025, ADR-026

## Context

Every shop saw the same blue app, the customer's screen carried our look and not the shop's, and a restaurant and a
hardware shop differed in one layout. Owners asked for their own colour, their logo where customers look, and a screen
made for what they sell.

## Decision

- **One colour, and the rest is worked out.** The owner gives one colour (`brand.colour`: a name of ours or `#rrggbb`).
  `brand.rs` turns it into the button's colour, the outline and the chosen background in OKLCH, for light and dark, and
  moves its lightness only until words can be read. So no choice can make the till unreadable, and the tests try 216
  colours and not only ours. Meaning never follows it: paid stays green and a warning amber.
- **It is a setting of the shop,** so every till of it has it, and each device keeps the last one to open in it before
  the data is read.
- **The logo is in the database** (`shop_logo`), no longer a file beside it: no backup had that file. Pictures for the
  customer's screen (`display_pictures`, ten at most) are there too. Both stay on the till they were put on.
- **Anyone may read them.** The sign-in and the customer's screen show them while nobody is signed in. They are on the
  shop's front anyway.
- **A kind of shop is one profile** (`till/shop.rs`): layout, what an item says, what is at hand, first categories, usual
  sizes, a colour to start with. Nothing else asks for the kind, so a new kind is one entry. The first categories are made
  at setup in the language of the setup, as if the owner had typed them.

## Consequences

- A till from before this keeps its logo: the file is read until another one is chosen.
- The back office on the web keeps our blue: it belongs to the account and not to one shop.
