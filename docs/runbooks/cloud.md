# The cloud: deploying it and looking after it

The cloud runs on Cloudflare ([ADR-028](../adr/0028-the-cloud-on-cloudflare.md)). Everything about
it is in `apps/cloud-worker`: `wrangler.toml` names the parts, `build.sh` builds them. Tills keep
selling whatever happens here.

## Needed

- Rust, with `rustup target add wasm32-unknown-unknown`.
- `nsh` 0.11, for the back office.
- Node 22 and Cloudflare's tool: `npm install -g wrangler@4.177.0`, then `wrangler login`. On a
  machine without a browser, `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` instead.

## On this computer

What the API answers needs none of this: `cargo run -p cloud-api --features local`
([README](../../README.md)). To try the Worker on Cloudflare's own runtime:

```sh
cd apps/cloud-worker
echo "POS_JWT_SIGNING_KEY=$(head -c 32 /dev/urandom | base64)" > .dev.vars   # git ignores it
echo "POS_DELETION_GRACE_DAYS=0" >> .dev.vars
wrangler d1 migrations apply DIRECTORY --local
WITHOUT_BACK_OFFICE=1 wrangler dev --local --port 8799

# in another terminal, at the top of the repository
SALE_OS_CLOUD_URL=http://127.0.0.1:8799 SALE_OS_CLOUD_GRACE=0 \
  cargo test -p sync-e2e --test live --test cloud_backups -- --ignored --nocapture
```

## Deploying

```sh
(cd apps/pos && nsh package --target web)
cd apps/cloud-worker
wrangler d1 migrations apply DIRECTORY --remote    # before the Worker that needs it
wrangler deploy
curl https://<address>/v1/health                   # {"status":"ok",…,"database":"ok"}
```

Wait a minute: for some seconds a data centre may still answer with the version before. Then run
both tests against the address, without `SALE_OS_CLOUD_GRACE`. Each makes an account and a shop of
its own, sends a backup of 9 to 10 MB, and asks for the shop's deletion at the end. The accounts
stay in the directory. (With a grace of 0 a locked bucket holds the deletion up for a week.)

**Taking a deployment back:** `wrangler rollback`. It changes the program, never the data, so a
table must fit the version before it too.

**The first time only:**

1. `wrangler d1 create <name> --location apac`, and put its id in `wrangler.toml`.
2. A signing key, made and sent without being shown:

   ```sh
   head -c 32 /dev/urandom | base64 | wrangler secret put POS_JWT_SIGNING_KEY
   ```

   A new key signs every owner out, and each till fetches a new token by itself. So change it at
   once if it was ever seen.
3. The bucket for backups, held for a week:

   ```sh
   wrangler r2 bucket create <name> --location apac
   wrangler r2 bucket lock add <name> keep-a-week "" --retention-days 7
   ```

**Production** does not exist yet. It gets its own section in `wrangler.toml` with its own Worker,
directory and key, and an address of the owner's. Then set the variable `POS_CLOUD_URL`
([Releasing](../releasing.md)).

## Looking after it

| Question | Where |
|---|---|
| Is it up? | `/v1/health` |
| What went wrong? | Dashboard → Workers → the Worker → Logs, or `wrangler tail`. Each line is JSON; passwords, tokens and card numbers never get in |
| How much of the day's allowance is used? | Dashboard → Durable Objects → Metrics (rows written), Workers → Metrics (requests). The log's `rows written` lines say which request wrote how many |
| Who are the owners? | `wrangler d1 execute DIRECTORY --remote --command "SELECT …"` |

**A daily limit is reached** (free plan). Every till shows "waiting to sync" and goes on selling.
It ends by itself at 00:00 UTC, 5:30 in Sri Lanka. If it happens again, the owner decides about
Workers Paid (from $5 a month). Nothing in the code changes for it.

**A deletion failed.** The log says `a business could not be deleted`. The business tries again
every hour until it works. `is still there: the store holds it` means that a backup is younger than
a week.

**The room for backups is used up** (`SYNC_BACKUPS_FULL` on the tills, `the room for backups is used
up` in the log). All backups together have reached 9 GB, and R2 is free up to 10. Backups on the tills
go on. The owner of the Cloudflare account decides: pay for more (R2 charges by the GB), and then set
`POS_BACKUP_LIMIT_MB` higher under `[vars]`.

## Going back in time

- **The directory:** `wrangler d1 time-travel restore <name> --timestamp <time>`, up to 7 days back
  on the free plan. An account or business made since then is lost from it, so make a list of those
  first.
- **One business:** Cloudflare can take a Durable Object's database back up to 30 days, as it
  documents. The trial of 2026-12-28 did this over minutes only, and **there is no command for it
  yet**. Tills hold their own sales, so lost cloud data is no lost sale.
- **A till:** its backups are on the till's own screens, or on a new device
  ([restore drill](restore-drill.md#a-new-device-from-the-cloud)).
- **The whole Cloudflare account lost:** every till still has its own data. Deploy anew, and link
  the tills again.

## Measurements

Staging, 28 December 2026, free plan, called from the east of the United States: the shop of
`crates/sync-e2e/tests/live.rs`, 200 sales with every batch sent three times at once.

| What | Measured |
|---|---|
| Rows written | 2,354 for the shop's set-up and 200 sales of one to three items: about 11 a sale. Repeats wrote none. |
| So on 100,000 rows a day | About 8,500 sales a day over all shops, when nothing else is written |
| The first batch in the business's object | 266 ms of processing, 0.3 s in all |
| A password | 163 to 213 ms of processing, in the sign-in object |
| An ordinary request in the front Worker, a batch of a hundred sales or a piece of a backup included | 1 to 6 ms of processing |
| The first request after a while or after a deployment, in the front Worker | 10 to 40 ms |
| A backup of 9.4 MB sent, every piece twice | 7 to 8 s; 16 to 52 ms of processing for each piece, in the business's object |
| A till of 10 MB sent, then restored on a new device | 7.4 s and 3.7 s |

**The line about the first request is over the free plan's 10 ms.** Cloudflare let all of them through, and its
documentation does not promise that it always will. A request it stops is answered with an error
(1102); the till keeps the sales and sends them again. If this shows in the logs, the answer is
Workers Paid.

What each request used is in the dashboard under Workers, `sale-os-staging`, Observability; the
rows are in the log lines `rows written`.
