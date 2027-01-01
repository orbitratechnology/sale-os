# Data retention and deletion (E19-T10)

> **Status: draft for legal review.** It describes what Sale OS does today. The launch
> country is Sri Lanka (D-02, 2026-11-20). Tax records must be kept there for **five years
> from the end of the taxable period** they belong to (VAT Act No. 14 of 2002; Gazette
> 2463/05, 6.3). That covers sales, returns, tax invoices and the records behind them. A
> lawyer or the shop's accountant should confirm this before production.

## On the till (the shop's own computer)

| Data | Kept | Removed by |
|---|---|---|
| Sales, returns, refunds, cash sessions, stock movements, audit log | For as long as the shop keeps the till's data: these are the shop's business records, often required by tax law | The owner (uninstall, or a new database); never by Sale OS on its own |
| Products, prices, staff, settings | While in use; archived products stay for history | The owner |
| Carts | Open and parked carts until finished or discarded; finished carts stay as audit history | — |
| What the tills of a shop share, on its main till (`<app data>\shop`) | As the sales. It stays when the till is no longer the main till | The owner |
| Logs (`<app data>\logs`): the time, our own short sentences and error codes; no names, addresses or paths | **7 days** (daily files; older ones deleted automatically) | Sale OS (enforced by the log writer) |
| Backups (`<app data>\backups`, and copies on sticks, disks and network folders) | Hourly 24, daily 14, at shutdown 5, before an update 10, made by hand 20, before a restore 5; fewer once they take more than 6 GB in one folder, the daily ones last | Sale OS, per kind and till, as new ones are made |
| Copies in the folder of a drive on the web | The newest 7 of each till | Sale OS, as new ones are made. The drive may keep deleted files longer |
| Copies in a place that was removed from the list, and backups saved or shared by hand | Until someone deletes them | The user |
| Diagnostics bundles and data exports | Where the user saved them | The user |

Everything on the till is encrypted at rest (ADR-023). Staff PINs are stored only as Argon2id
hashes. No card data is ever stored (PCI scope statement, `docs/security/threat-model.md`).

## In the cloud

| Data | Kept | Removed by |
|---|---|---|
| A business's synced records (sales, returns, stock, master data, audit entries, the event inbox and change feed) | While the business is active | Deletion of the business (below) |
| Device registrations and refresh tokens (stored as SHA-256 hashes) | While the business is active; revoked ones stay as history | Deletion of the business |
| Owner accounts (email, Argon2id password hash) | Until the account is deleted | Account deletion: not built yet (see Gaps) |
| Sign-in attempts of an email or an address | A day after they last mattered | Sale OS |
| Tills' backups, encrypted with a key only the shop has | The newest 7 of each till; an unfinished upload 2 days. A file stays for at least 7 days even when asked to be deleted | Sale OS, as new ones arrive; deletion of the business |
| Going back in time (Cloudflare) | Owners' directory: 7 days. A business's database: up to 30 days, as Cloudflare documents | Cloudflare |
| The cloud's logs: addresses of requests and ids, no content of sales | A few days (Cloudflare Workers Logs) | Cloudflare |

### Deleting a cloud business

1. The owner first exports what they need (Settings → Backups → Export all data on a till;
   the cloud keeps nothing that the tills did not send).
2. The owner asks for the deletion and types the business's name to confirm
   (`POST /v1/businesses/{id}/deletion`). From that moment:
   - every till of the business is revoked and stops syncing (each keeps its own data and
     goes on selling locally);
   - the business no longer appears in the owner's reports or listings.
3. **Grace period: 30 days** (`POS_DELETION_GRACE_DAYS`). The owner can cancel during it
   (`DELETE /v1/businesses/{id}/deletion`). The tills must then be linked again.
4. At the end of the grace period the business wakes by itself, deletes its tills' backups and
   makes sure they are gone, takes itself out of the owners' directory and removes **its whole database**. Each business has its own, so others are
   untouched (`apps/cloud-api/tests/retention.rs`). If it fails, it tries again every hour.
5. What Cloudflare keeps for going back in time expires as in the table above.

### What the five years mean for a shop

- **On the till:** Sale OS never deletes sales, returns, tax invoices, cash sessions or the
  audit log on its own, so the till keeps them for as long as the shop keeps the till's data.
  Before replacing or wiping a till, the owner exports all data (Settings > Backups > Export
  all data) and keeps the file for five years after the last taxable period in it.
- **In the cloud:** deleting a business removes its cloud copy after the grace period. The
  owner exports first (step 1 above), and that export, not the cloud, is what they keep for
  the five years.
- **Tax invoices** are on the till, in its backups and in the full export. Since 2026-12-31 a
  linked till also sends them to the cloud, with the sale they belong to (ADR-036).

## Gaps before production

- Legal review of the five-year rule above, by the shop's accountant or a lawyer.
- Deleting an owner account (after its businesses), with the same export → request → grace →
  purge steps.
- An owner-facing button for the business deletion request. Today the request is made
  through the cloud API (by support on the owner's written request).
- Where the data is: Cloudflare keeps each shop's database near the shop, and the country cannot
  be chosen. A lawyer should say whether that needs telling the shop or its customers.
