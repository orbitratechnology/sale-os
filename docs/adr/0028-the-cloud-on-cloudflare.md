# ADR-028: The cloud runs on Cloudflare, with a database for each business

- **Status:** Accepted; Cloudflare and its free plan chosen by the owner on 2026-12-28
- **Date:** 2026-12-28
- **Supersedes:** ADR-016 (PostgreSQL, row-level security) and ADR-017 (one server with two roles).
  Answers D-06.

## Context

The cloud was an Axum server on PostgreSQL, in a container, hosted nowhere. The owner asked for a
low cost and a place near the shops (Sri Lanka, India), and chose Cloudflare. Its free plan runs no
containers and no PostgreSQL: it runs Workers, and its databases are SQLite. Taking in a sale means
read, decide and write in one step. D1 has no transaction that a program can decide inside;
Cloudflare points to Durable Objects for that.

## Decision

| What | Where |
|---|---|
| The API, in Rust (`apps/cloud-worker` around `apps/cloud-api`) | Workers |
| One business's data: registers, sync, catalogue, figures | **A SQLite Durable Object for each business** |
| Which owner has which business, and passwords' hashes | D1, the *directory* |
| Counting sign-in attempts | A Durable Object for each email and address |
| The back office's files | Workers static assets |

- **One business, one database.** No table names the business, so no query can reach another one's
  data. The Worker checks the token's signature and hands the whole request to the business the
  token names. The business checks the token again against its own records. The id in a request's
  body or address is never what chooses the database.
- **One event, one transaction**, with its place in the inbox, its effects and the acknowledgement.
  A Durable Object does one thing at a time, so the locks of ADR-016's design are gone.
- **A fact is stored once**, as the till sent it (`inbox`). Every row written counts against the
  plan, index rows too. A cash sale of three items writes 11 rows; the old tables would have
  written 40. A test holds that number.
- **The code does not know Cloudflare.** `cloud-api` works on three small traits (`Db`,
  `Businesses`, `Directory`); `cloud-worker` is their Cloudflare side and holds no rule. The tests
  and `cargo run -p cloud-api` use the same code on ordinary SQLite.
- **Place.** A Durable Object is made near the first request for it and stays there. The Worker
  gives no hint, so a shop's database is near the shop. Mumbai cannot be asked for by name. The
  hint `apac` is not used for businesses: in our trial it gave Japan.
- **Deleting a business** is the business's own alarm, set for the end of the grace period.
- **`wrangler`**, Cloudflare's tool, needs Node. It deploys and runs the local Cloudflare runtime;
  nothing in the app, its build or its tests uses it.

## What the free plan gives, for the whole account

| Limit | What it means here |
|---|---|
| 100,000 rows written a day | At most about 9,000 sales of three items; other work takes its share |
| 100,000 requests a day | A till that is on all day asks every 30 seconds: 2,880. About 30 such tills |
| 10 ms of processing for each request in a Worker | Passwords and sync run in Durable Objects, which have 30 s |
| 5 GB in Durable Objects, 1 GB each | About 150,000 sales for a business |

At a daily limit sync stops until 00:00 UTC (5:30 in Sri Lanka). **Tills keep selling** and send
everything afterwards. Workers Paid lifts these limits with no change to the code; turning it on is
the owner's decision. The measurements are in the [runbook](../runbooks/cloud.md).

## Consequences

- There is no query over all businesses. The directory lists them; support opens one at a time.
- Devices are only in their business. A request that names a device and not its business, when an
  owner revokes one, asks each of the owner's businesses.
- Changing the table of a business happens in each one when it is next used, so a migration must be
  small and must only add.
- A business can hold 1 GB on the free plan and 10 GB on the paid one. A shop that comes near needs
  its old facts moved to R2; nothing does that yet.
- Going elsewhere means writing the three traits for that place. The contract, the rules and the
  tests stay.
