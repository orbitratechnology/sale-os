# ADR-037: A till comes back without a cloud, with what it did since its backup

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-007, ADR-023

## Context

A till backed itself up every hour, encrypted, also to a stick. Getting it back needed someone who
can copy files: on a new PC the backup had to be named `pos.db` in a hidden folder, and a database
that did not open said "contact support". A shop without a cloud is where that matters most.

A backup is up to an hour old, or a day. But every sale is written twice in one transaction: in
its own tables, and as an event with all that is needed to make it again (ADR-009). A linked till
already got its later sales back from the cloud's copy of those events.

## Decision

**A new device.** The first screen offers "Bring a till back from a backup": from backups still on the
device, a folder, one file, or the cloud. The recovery key opens it; a device that has the key is not asked.
The whole file is checked and the person sees whose till it is before anything changes. It is brought up to
date in a folder of its own and takes its place as one file.

**A damaged database** is told from a locked one: when the till's own key opens its backups and not its
database, the database is damaged, and nobody is asked for a recovery key that would not help.
- The till finds its newest backup that is whole, here or in the second folder.
- It reads the events after that backup out of the damaged file, up to the first that cannot be read, and does
  each again: sales with their receipt numbers, returns, stock, cash, products, staff, settings, the audit log.
  Open orders, photos and live mode have no events and are copied, each as a whole or not at all.
- It says beforehand how many sales come back, and whether some may be missing.
- An **owner's PIN**, checked against the backup, puts it in place. Wrong ones are held up as at sign-in.
- The damaged files are kept as a "before a restore" backup.

A till that still runs on damaged data (the check at the start or a backup found it) says so over every
screen, with the same repair.

**The note of where copies go** (`backup-config.json`) is replaced as a whole, so a power cut leaves the old
or the new one. One that cannot be read is reported until the folder is chosen again.

## Consequences

- Losing a page of the file seldom loses a sale: a test damages one page after another and compares.
- Damage at the very beginning of an encrypted file loses all of it, because the key is mixed with bytes there.
  Then the backup alone comes back, and the till says that later sales may be missing.
- Two devices with one till's data would give the same receipt numbers. The screen says to use one only;
  without a cloud nothing can enforce it.
- A till that was linked to a cloud signs in there first and takes its old place (ADR-028).
