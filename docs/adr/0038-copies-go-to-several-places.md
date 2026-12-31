# ADR-038: Copies of the backups go to several places, and are read back

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-007, ADR-025, ADR-037

## Context

A backup beside the data it copies does not survive the disk. There was one second folder. When its
stick was out, every hour counted as a failure and called the owner, so people learned to ignore the
message; when a copy had not left the shop for a month, nothing said so. Nobody knew whether a copy could be
read until the day it was needed. Many shops already pay for, or have for free, a drive on the web.

## Decision

- **Up to five places.** Each is remembered in `backup-config.json` with its last copy, its last check and what
  went wrong. The one second folder of earlier versions becomes the first of them.
- **Every place on its own.** Copies run side by side, 15 minutes at most, and a place that has not answered is not
  asked again meanwhile. A folder that is not there is **away**, and not made anew: where a stick is out, that would be
  on the till's own disk. It gets the newest backup within minutes of coming back. A place that fails is tried
  again after an hour.
- **Drives on the web** are found by the folder they keep on the computer (OneDrive, Google Drive, Dropbox, iCloud Drive).
  They get **one backup a day and keep seven**: every hour's would use up a small line and a free account. The note
  beside a copy there leaves out how many sales it holds.
- **Read back.** Once a week, in a quiet moment, the newest copy of each place is fetched and all of it checked. One that
  is damaged is said, and replaced.
- **A reminder** to owners and managers after seven days (their choice, or never) without a copy outside the
  device's own disk. Only for a till that sells for real, and only if it did something since the last copy.
- **Several tills in one folder** keep apart by letters from the till's random id, and clear away only their own.
- **One copy to take away:** the owner saves it, or hands it to another app on a phone. The audit log has its name.

## Consequences

- A copy in a drive's folder is on the web only once that drive's own program has sent it. Sale OS cannot see that.
- Whether two letters on Windows are one disk is not told apart; on an iPhone or iPad, neither is a folder on the
  device itself.
- A copy that leaves is as private as the backup is: encrypted wherever the system has a keychain, and the page says so
  where it has none.
