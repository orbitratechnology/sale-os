# ADR-040: Backups go to the owner's Google Drive or OneDrive, with a code on their phone

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-037, ADR-038

## Context

A drive on the web is the place for a copy that most shops have already. Through the folder that its own program keeps
(ADR-038) it works on a computer where that program runs. Phones and tablets have no such folder, many tills have no
such program, and after a loss the owner wants to sign in and go on.

## Decision

- **A code instead of a password** (RFC 8628). The till shows a page's address, also as a QR code, and a short code. The
  owner types it on their own phone, where they are signed in already. No password is typed on a till that others use, and
  no browser has to run on it.
- **As little access as there is:** `drive.file` at Google, `Files.ReadWrite.AppFolder` at Microsoft. Sale OS sees the
  files it made and no others, and Google asks for no review of the app.
- **Only encrypted backups go up.** A till without a key offers no drive.
- **A drive is a place like the others** (ADR-038): one copy a day, seven kept, read back once a week, a word when
  something is wrong. The layout in it is that of a phone's folder, in one module for both (`far_folder`).
- **On its own thread of work.** A long upload holds up neither selling nor the backups made on the till.
- **In pieces.** The address an upload goes to is remembered in `drive-uploads.json`, so one that was cut off goes on
  where it stopped, also after a restart. It lets nobody read anything. A file that was written anew under the same name
  (after a new recovery key) starts anew.
- **The permission** (a refresh token) is in the keychain, one for each place. `backup-config.json` holds the company and
  a shortened address (`nu…@example.com`), as that file is not encrypted.
- **What went wrong is told apart:** no line (tried again, no word to anyone), full, the permission taken back (*Sign in
  again*), and the rest.
- **A lost till** comes back the same way: sign in, choose, give the recovery key. The drive stays its place for copies.
- **The ids of the app** come from the build. Without them the buttons are not there ([docs/drives.md](../drives.md)).

## Consequences

- Whoever publishes Sale OS has to register it with both companies once.
- The companies learn that a shop uses Sale OS, when it copies and how large its backups are.
- Google shows the app's name to its users only after a check of its website.
- Deleting is final at Google and goes to the bin at Microsoft. Only the till's own files over the seven are deleted.
- The tests run against stand-ins that keep to the published rules (`crates/drive-stand-in`). A real backup to each
  company can be tried only once Sale OS is registered there.
