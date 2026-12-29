# 05 — Cloud databases: the directory, and one for each business

The cloud runs on Cloudflare ([ADR-028](../adr/0028-the-cloud-on-cloudflare.md)). All its databases
are SQLite. The tables are in `crates/pos-cloud-db`, and their files say what each column is for:

| Database | Runs as | Holds | File |
|---|---|---|---|
| **A business** | A Durable Object for each | Its registers and devices, catalogue, sync, figures, the list of its tills' backups | [`business/0001_business.sql`](../../crates/pos-cloud-db/business/0001_business.sql), [`0002_backups.sql`](../../crates/pos-cloud-db/business/0002_backups.sql) |
| **The directory** | One D1 database | Owners, which business each has, and how much room its backups take | [`directory/0001_directory.sql`](../../crates/pos-cloud-db/directory/0001_directory.sql), [`0002_stored.sql`](../../crates/pos-cloud-db/directory/0002_stored.sql) |
| **A sign-in desk** | A Durable Object for each email and address | Attempts and waiting times. It empties itself a day after it is last needed | [`limits/0001_limits.sql`](../../crates/pos-cloud-db/limits/0001_limits.sql) |

## Whose data a request reaches

1. The Worker checks the signature of the token. An owner's request names a business, and the
   directory says whether it is theirs; a till's token names its business itself.
2. The whole request goes to that business's Durable Object. Nothing else in it chooses the database.
3. The business checks the token again: the device is known and not revoked, or the account is the
   owner's.

A business that does not exist answers like someone else's, and is not created by being asked for.
`apps/cloud-api/tests/isolation.rs` tries every route with another business's ids (AT-12).

## An event, step by step

Each event of a push is one transaction (ADR-010):

1. An event that is in `inbox` already gets its stored answer. The same id with other content is
   refused.
2. An event that is not the register's next one stops the batch (`out_of_order`).
3. The applier checks it with the rules of `pos-domain` and writes its effects.
4. The event, its answer and the register's new acknowledgement are written.

A conflict or a refusal is an answer too, and is kept. A failure undoes the whole event and stops
the batch, and the till sends it again. A Durable Object handles one thing at a time, so two
registers' events never mix, and the feed's numbers come out in order.

## What is stored

- **Facts once.** A sale, return, stock document or audit entry is the `payload` of its row in
  `inbox`. The views `sales`, `tenders`, `refunds` and `movements` show them as tables and store
  nothing. `inbox` and `feed` cannot be changed or deleted; triggers see to it.
- **Master data as snapshots.** `master` has each aggregate's version and last snapshot. The row
  that linking makes for the business, location and register is at version 0, so the register's
  own first event takes it to 1.
- **One product for a barcode or SKU.** `claims` holds those of active products. A second product
  gets a conflict that shows the first one (`BARCODE_TAKEN`).
- **The feed points to the inbox**, and only a change made in the cloud carries its own snapshot.
  The cursor of a pull is `v1:<server_seq>`. Sandbox sales and audit entries are stored and not
  passed on.
- **Figures** (`sales_by_day`, `tenders_by_day`, `balances`, `returned`) change in the event's
  transaction.
- `flags` are for the owner's eye: stock below zero, more returned than sold.
- Times are milliseconds, money is in minor units, quantities in thousandths. An integer beyond
  2^53 is refused, because JavaScript, which is under every Worker, cannot hold it.

## Rows count

Cloudflare counts each row and each index entry written, 100,000 a day on the free plan. So there
are no foreign keys with indexes of their own, tables are `WITHOUT ROWID`, and what changes with
every request ("last seen", "still to send") is written at most every few minutes.
`a_cash_sale_of_three_items_writes_eleven_rows` (`apps/cloud-api/tests/sync_facts.rs`) fails when
a sale gets dearer.

## Changing a table

Add a file with the next number; a file that is on `main` never changes.

- **A business** applies what it has not had when it next wakes, in one transaction. It must be
  quick for a large business, and must only add, because the version before may be needed again.
- **The directory:** `wrangler d1 migrations apply` before the deployment
  ([runbook](../runbooks/cloud.md)).
