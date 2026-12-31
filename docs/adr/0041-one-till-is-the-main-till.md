# ADR-041: Several tills in one shop work together through a main till, without a cloud

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-010, ADR-013, ADR-028, ADR-037

## Context

Tills keep each other in step through the cloud, which nobody runs yet, and which some shops do not want: they have a
network of their own and no wish to send their sales anywhere. The cloud's program already runs without Cloudflare in
the tests (`apps/cloud-api/src/local.rs`), and a till already knows how to talk to it.

## Decision

- **One computer is the main till.** It runs the cloud's program inside Sale OS (`crates/pos-shop-server`), and is a till
  of its own shop at the same time. To the syncing of every till it *is* the cloud: the same calls, the same events, the
  same conflicts. Nothing about sales, stock or conflicts is decided twice. A phone or tablet cannot be it, because its
  system stops an app that nobody looks at.
- **Its data** is in `shop/` in the till's data folder, encrypted with the till's key and re-encrypted when the owner
  changes that key.
- **What a till is** (main, or joined, and to whom) stands in its database (`main_till`), so every backup knows it.
- **A code lets one till in.** Twelve characters from a random source, good once and for ten minutes; five wrong ones take
  it back. It never goes over the network: each side proves with an HMAC over the main till's certificate that it knows
  the code, so whoever stands between them learns nothing and cannot stand in for the main till.
- **From then on the till accepts that one certificate only.** The certificate is the main till's own, made on it. Its
  address may change: the till looks for the certificate in its own networks, again and again while it does not answer.
- **The door is small.** TLS, 64 connections, and only what a till that joined may ask. The port is 47811 (or one of the
  next three) and open only on a main till.
- **A till that joins starts with the shop's stock**, not with nothing: the first page of a bootstrap holds the stock at
  exactly the point of the feed where the till goes on. Every till brings its ledger to that, plus what it did that the
  server does not have yet. After that point each fact counts once.
- **Joining is all or nothing.** The till's database is made ready beside the old one and put in its place at once, so a
  power cut leaves the one or the other.
- **The main till's backups hold what the tills share.** Those files are copied first and the till's own data after them,
  into the one encrypted backup file. When the main till comes back from one, it says so with each new token (an *epoch*).
  The others then send again what it lost, and take its goods, prices and stock as they are there.
- **A joined till that is lost** comes back with a new code from the main till, and gets what it did after its backup from
  there. Without a code it goes on alone. A till that sold on alone from an old backup cannot join again: its numbers are
  taken twice, and that is found by comparing its last event.
- **An older backup and the shared data are never mixed.** At each start the main till compares its last event with what
  the tills share. More there: it comes back first. Others under the same numbers: the shared data of the backup is taken,
  or it begins anew, and the old stays beside it (`shop-before-…`). A joined till without its pass says that it has to
  join again.
- **A pass for a till does not change** with each use, as the cloud's do. It says all there is to know of the till,
  sealed by the main till, so that one whose backup is from before that till joined lets it in all the same.

## Consequences

- The main till has to be on for the others to be in step. While it is off they sell on, each with what it has.
- What the main till itself did after its last backup is gone with it, as on a till that is alone. The other tills still
  lack nothing of theirs.
- Only the till where the shop was set up can be the main till. When that computer is lost, its backup makes another
  computer the main till; one of the others cannot take over.
- Not shared between the tills: photos of products, parked sales and open tables, printers and other devices. Goods come
  back at the till that sold them.
- Windows asks once whether Sale OS may use the network. Without it the others cannot reach the main till; the page and
  the message of a till that finds none say so.
- A main till is for one network. Two branches need the cloud.
