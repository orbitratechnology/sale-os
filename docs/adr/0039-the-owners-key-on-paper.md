# ADR-039: The owner's key is on paper, checked, and can be changed

- **Status:** Accepted
- **Date:** 2026-12-31
- **Extends:** ADR-023, ADR-037, ADR-038

## Context

The recovery key is all that opens a till's backups elsewhere. It was 64 characters to copy by hand, in one line.
A slip of the pen was noticed on the day the shop needed it, and only as "that key does not open this backup". The
owner pressed "I have written it down", whether it was so or not. If the paper was lost or seen, there was no other
key to be had. And "Export all data" gave everything the database locks away as an open file.

## Decision

- **Check characters.** Each of the 8 groups has a ninth character: Luhn's sum in base 16 over the group's number and
  its 8 characters. One wrong character, two that changed places, or two groups in the wrong order are found, and the
  screen says in which group while the key is typed. Keys written down before are read as they are. The keychain keeps
  the key in its old form, so that an earlier version of the app still opens the data.
- **A sheet from the receipt printer:** the 8 numbered groups, a QR code (`SALEOS:KEY:` and the 72 characters), the
  shop, the till, the day, and what to do with it. A phone's camera or a scanner at the till reads it wherever the key is
  asked for. It never becomes a file: without a real receipt printer nothing is printed, and the owner writes it down.
- **A number for each key:** four characters of its SHA-256. It stands on the sheet, beside every backup, and where the
  key is asked for, for who has more than one paper. It tells nothing of the key.
- **Proof instead of a promise.** The owner types two groups back from the paper, others each time.
- **A new key** with the owner's PIN. The database is written anew beside the old one with the new key, read back, and
  put in its place. The keychain holds *next*, *current* and *previous*, written in such an order that a till that is
  switched off at any moment opens again. After the restart the till's own backups get the new key too, and a new
  backup goes to every place. Copies elsewhere from before still need the old paper: they are marked, and the page asks
  for the old key when one is restored.
- **A lock on the export,** on unless the owner turns it off. The file is a ZIP with AES-256 (WinZip's AE-2), so 7-Zip
  and WinRAR open it on any computer. The password is suggested (80 random bits) or the owner's own, 12 characters or
  more. It is not kept and not recorded.
- **"Your data"** in the settings says where the data is, what goes over the internet and who can read it, from what is
  set up on that till at that moment.

## Consequences

- Receipt paper fades. The sheet says so, and to copy the groups by hand as well or print it again each year.
- An office printer cannot print the sheet: that would take a file on the way there.
- The names of the tables can be read in a locked export, and how large each is; what is in them cannot. Windows' own
  viewer does not open such a file.
- ZIP's lock stretches a password with only 1,000 rounds (the format fixes it). The suggested password is strong enough
  without any; a short or common one of the owner's own is not.
- Whoever has the old paper and an old copy can still read what was in it then. The page says to delete such copies.
