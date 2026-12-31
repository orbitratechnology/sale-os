# Restore drill (E19-T03, PRD §13)

How to bring a till back from a backup, and how to rehearse it. Run the drill once before a
shop goes live and again after any change to backups or the database.

## Where backups are

| | Where | Kept |
|---|---|---|
| Daily | `<app data>/backups/pos.daily.<time>.db` | 14 |
| Hourly, when anything changed | `pos.hourly.<time>.db` | 24 |
| When the app closes | `pos.shutdown.<time>.db` | 5 |
| Before a database upgrade | `pos.pre-migrate-v<from>-v<to>-<time>.db` | 10 |
| Made by hand ("Back up now") | `pos.manual.<time>.db` | 20 |
| The database a restore replaced | `pos.pre_restore.<time>.db` | 5 |

When they take more than 6 GB in one folder, as after some years of busy days, older ones go: hourly ones first, the
daily ones last. On a full disk only the newest stay, so that there is room to go on.

`<app data>` is `%APPDATA%\dev.saleos.pos` on Windows. Each backup has a `.json`
description beside it (when, why, schema version, last outbox sequence, number of sales).
Settings → Backups says **where copies go**: up to five places, such as a USB stick that goes home at night,
another disk, a network folder, or the folder that OneDrive, Google Drive, Dropbox or iCloud keeps on this computer
([ADR-038](../adr/0038-copies-go-to-several-places.md)). Each gets every new backup, a drive on the web one a day. The top of
the page says when a copy last left the device, and what is wrong with a place stands at that place. Several tills
may use one folder. A backup is written under a temporary
name and renamed when complete, so a file named like a backup is always whole.

On a phone or tablet the folder belongs to the system (Files on an iPhone or iPad, the folder
picker on Android), where nothing can be renamed safely. There the description is written last:
**a backup without its `.json` was cut off, and Sale OS never offers it.** Android does not give
apps the Download folder or the top of the device's storage. To check or restore a backup that is
only there, the till first copies it into `<app data>/backup-work`, and removes it after.

## Restoring (the owner, in the app)

1. Settings → **Backups**. Pick the backup from just before the problem; **Check** it (a full
   `integrity_check`). "Damaged" or "From a newer version" backups cannot be restored.
2. **Restore…**, read the warning, tick "I understand that sales … after <time> will be lost",
   **Restore and restart**.
3. The app keeps the database it replaces as a "Before a restore" backup, puts the backup in
   place, records `backup.restored` (who, which backup, what was kept), and restarts. Sign in
   again.
4. Check: the sales history ends at the backup's time; stock and the drawer match it.

**A till linked to the cloud** loses nothing: its sales, returns, stock documents and drawer
sessions after the backup come back from the cloud.

- Restore only while the till is online; the app refuses otherwise. The backup must have been
  made since the till was linked as it is now (not before linking or before a relink).
- There is no loss checkbox. After the restart, the till first fetches its own events from the
  cloud, with their original receipt numbers, then re-downloads products, prices, staff and
  settings. Until the events are back, a sale cannot be completed (the cart is kept; the
  message says why). With a normal connection this takes seconds.
- Check: the sales history matches the cloud's for this till; the next receipt number follows
  the last one.

**Undoing a restore:** restore the "Before a restore" backup the same way.

## On a new device

For a till that is lost, stolen or broken. Needed: a backup (a stick, the second folder, or one file that
came by email or from a drive on the web, or the owner's phone to sign in to their Google Drive or OneDrive) and the **recovery key** the owner wrote down.

1. Install Sale OS. On "Set up Sale OS" choose **Bring a till back from a backup**.
2. Choose where the backup is, then the backup. The newest is usually right.
3. Type the recovery key. Sale OS checks the whole backup and shows whose till it is, how many sales it holds and
   the last receipt.
4. **Bring it back here.** Sale OS starts again as that till; on a phone, close it and open it again.
5. Switch the old device off for good: both would give the same receipt numbers. Print a test receipt, and choose
   the
   places for copies again.

Sales made after the backup are only on the old device. If its disk can still be read, its `pos.db` is as good
as a backup: choose it as **One file**.

### One of several tills without a cloud

The page says what the till was ([ADR-041](../adr/0041-one-till-is-the-main-till.md)).

- **The main till:** the steps above, on a computer. Nothing is to be done at the other tills: they look for it, find it
  within minutes also at another address, and send again what its backup lacks. Leave the old computer off.
- **A till that had joined:** show a code on the main till (Settings → Several tills → Show a code) and type or scan it
  where the page asks. The till then gets what it did after the backup from the main till. **Bring it back alone** is for
  when there is no main till any more; it cannot join again later.
- What the main till itself sold after its last backup is on its old disk only. Give it a place for copies that is always
  there, or a drive on the web.

## When the till says its data is damaged

A failing disk, mostly. The message stands over every screen, or in place of the sign-in when the data does not
open at all.

1. Press **Repair…** (or read on, when it is the whole screen). Sale OS finds its newest good backup, here or
   where its copies go, and says how many sales made since then it can still read.
2. The owner types their PIN and presses **Repair and restart**. The backup takes the place of the damaged
   data, and the sales, returns, stock and changes since are done again.
3. When it says that some of the last sales may be missing, compare the sales history with the printed receipts.
4. The damaged file is kept as a "Before a restore" backup. A disk that did this once does it again: replace it,
   and add a place on another one first.

No good backup found: **Another backup** takes one from a stick or a file.

## In the cloud

A linked till also sends its newest backup to the cloud once a day, encrypted (ADR-028). The cloud
keeps the last seven. Settings → Backups says when the newest was made and what went wrong, and
**Send now** sends one at once. A backup marked "in the cloud only" is checked and restored like any
other; the till fetches it first.

### A new device, from the cloud

Needed: the internet, the shop's cloud account, and the **recovery key** the owner wrote down.

1. If the old device still works, let it send everything first (the status bar says so). What it
   has not sent is only on it.
2. Install Sale OS on the new device. On "Set up Sale OS" choose **Bring a till back from a backup**, then **Cloud**.
3. Sign in, choose the till's newest backup, type the recovery key. A wrong key changes nothing.
4. Sale OS restarts as that till; on a phone, close it and open it again. Its later sales come back
   from the cloud with their receipt numbers before the first new sale. Check the last ones.

The old device is disconnected from the cloud by this. Print a test receipt, since the printer may be
reached differently from here, and choose the second folder again.

## Encryption and the recovery key (ADR-023)

The database and every backup are encrypted. The key is in this computer's keychain, under the
Windows account that runs Sale OS.

- **At install, and again at go-live:** the owner opens Settings → Backups → Show recovery key, prints the sheet
  or writes the key down, keeps the paper away from the till (with the shop's other important papers), and types two
  groups back from it. Do not photograph it or email it. Receipt paper fades: copy the groups by hand as well, or print
  the sheet again each year.
- **Which paper is which:** the four characters after "Key" stand on the sheet, beside the key in the settings, and
  where a backup asks for its key.
- **The paper was lost, or someone may have seen it:** Settings → Backups → New key…, with the owner's PIN. Sale OS
  restarts; print the new sheet then. Copies on sticks and drives from before still open with the old key: keep the old
  paper until newer copies took their place, or delete those copies if someone has seen it.
- The Windows account that runs the till must have a password. Without one, the keychain (and
  so the data) is protected only by physical access to the PC.
- **A new PC, a reinstalled Windows, or a backup brought from another till:** Sale OS opens on
  "This till's data is locked". Type the recovery key of the till the data came from. It is
  checked against the data, kept in the new keychain, and the app restarts.
- **No recovery key** means the backups cannot be opened anywhere. A linked till still has its
  sales in the cloud: install fresh and link to the business again. An unlinked one has no
  other copy.

## If the app does not start

If not even its window comes up, install Sale OS again over the old one: the data is not touched. If it still
does not, keep the folder `<app data>` (copy it to a stick) and bring the till back on another device from the
backups in it.

## The drill

Automated, run on every CI build:

- `crates/pos-local-db/tests/backup.rs`
  - Back up after 2 sales, sell 2 more, restore: 2 sales remain and the database passes
    `integrity_check`.
  - The replaced database is kept as a pre-restore backup with all 4; restoring it brings
    them back.
  - A damaged backup and one from a newer app are refused without touching the live
    database.
  - Retention keeps 24 hourly backups; copying to a second folder gives a whole, checkable
    copy.
- `crates/pos-runtime/tests/operations.rs`
  (`a_restore_puts_the_till_back_to_the_backup_and_records_it`): the same over the app's
  commands, as the owner. It is refused until the loss is confirmed; afterwards the product
  made after the backup is gone, `backup.restored` is recorded and the replaced database is
  kept.
- `crates/sync-e2e/tests/restore.rs`: a linked till sells 3, backs up, sells 2 and makes a
  product, all synced; the restore brings back 3; until the replay is done a sale is refused
  with `SYNC_REPLAY_PENDING`; then the 5 sales are back with their receipt numbers, the product
  with the bootstrap, stock counts all 5, nothing is waiting, the next sale is number 6 and the
  cloud holds 6 sales, each once.
- `crates/sync-e2e/tests/cloud_backups.rs`: a till sends a backup, sells one more and is lost; a
  new device restores it and has all 3 sales, goes on with number 4, and the cloud holds each sale
  once. A wrong key changes nothing. A cut-off upload sends only what was missing. Bytes changed in
  the store are refused.
- `crates/pos-local-db/tests/recovery.rs`: a till sells, changes a price, takes a photo and parks an order after
  its backup, then one page of its database after another is damaged. It comes back each time, never with a sale
  that was not made, and mostly with everything.
- `crates/pos-runtime/tests/recover.rs`: a new device takes a till from a stick and from a renamed file; a
  damaged one is repaired with the owner's PIN; a database that is gone comes back from the backups beside it.
- `crates/pos-runtime/tests/shop.rs`: three tills sell over a network that fails, and each sale counts once; the main
  till is lost, comes back on another device from a backup of the morning, and has what the others did since; a joined
  till comes back with a code; tills are killed on their way into the shop.
- `crates/pos-runtime/tests/places.rs`: sticks and a drive side by side, one that is out, one whose copy went bad,
  and the reminder after a week.
- `apps/pos/tests` (the settings' backups page): "Back up now", Check and the
  confirmation, on the real screens.

By hand, on the pilot machine before go-live (record the date and the result below):

1. Make three sales. **Back up now**. Make two more sales.
2. Add a folder on a USB stick as a place; check a backup appears there. Pull the stick out, sell something, put it
   back: within ten minutes the newest backup is on it.
3. Restore the manual backup. After the restart, sales history shows three sales.
4. Restore the "Before a restore" backup. Five sales again.
5. On another PC, bring the till back from the USB stick ("On a new device"): the same sales, and the next
   receipt number follows. Then remove Sale OS there again.

| Date | Machine | Who | Result |
|---|---|---|---|
| 2026-11-18 | Linux CI container (automated steps) | CI | Passed |
| — | Pilot Windows machine | — | Not yet run |
