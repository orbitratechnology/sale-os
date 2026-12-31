# Audit of private data and backups

On 2026-12-31 the owner sent a third document: how a point-of-sale system keeps a shop's data private and backed up.
After the [first](audit-best-practices.md) and the [second](audit-common-problems.md) audit, this is what applies to
Sale OS.

## Already right

| Point | Sale OS | How it is known |
|---|---|---|
| Local first | Every sale is written to the till; no cloud and no account is needed | [Crash runs](perf/crash-harness.md) |
| Data locked on the device | The database and every backup with AES-256; the key is in the system's keychain ([ADR-023](adr/0023-local-database-encryption.md)) | `encryption.rs` |
| Snapshots without asking | Hourly, daily, on closing and before updates | `backup.rs` |
| Backups that their keeper cannot read | Locked on the till; the key never leaves it | `cloud_backups.rs`, `drives.rs` |
| No sale lost or doubled | A permanent record of events with ids of their own | `faults.rs`, crash runs |
| Card data | Never stored; card numbers are refused in every field | `operations.rs` |

## Changed

| Point | What was done | How it is known |
|---|---|---|
| A new computer without a cloud | "Bring a till back from a backup" on the first page: from a stick, a folder, a file or a drive, on computers, phones and tablets ([ADR-037](adr/0037-a-till-comes-back-without-a-cloud.md)) | `recover.rs`, `start.rs` |
| A damaged database said "contact support" | The till offers its newest good backup, does again what can be read of the damaged file, and says what may be missing | `recovery.rs`: one page after another damaged |
| A power cut could make the till forget its folder for copies | **A fault found on the way**, fixed | `places.rs` |
| One place for copies | Up to five: sticks, network folders and drives, each with its last copy, its last check and its trouble ([ADR-038](adr/0038-copies-go-to-several-places.md)) | `places.rs` |
| Nobody notices that copies are old | A word to owners and managers when none left the till for a week | `places.rs` |
| Backups nobody ever tested | The newest in each place is read back once a week | `places.rs` |
| Up to 78 backups were kept, whatever their size: after a year of busy days they could have filled a small disk, and a full disk stops selling | **A fault found on the way**, fixed: they take 6 GB at most, the daily ones stay longest, and what a power cut left half written is cleared away | `backup.rs` |
| 64 characters to copy by hand | Eight short groups that say which one is wrong, a sheet with a QR code from the receipt printer, and two groups typed back ([ADR-039](adr/0039-the-owners-key-on-paper.md)) | `keys.rs`, `settings.rs` |
| A key that was seen stayed the key | The owner makes a new one; older copies keep the old key, and say so | `keys.rs`: 100 kills while it changes |
| The export of all data was open to anyone | Locked with a password unless the owner decides otherwise | `full_export.rs`, opened with other programs |
| "Where is my data?" | One page: what is here, where copies are, what goes out and who can read it, as it is on that till | `settings.rs` |
| Google Drive and OneDrive only through their programs | Signing in with a code on the owner's phone; Sale OS sees its own files only ([ADR-040](adr/0040-the-owners-drive-with-a-code.md)) | `drives.rs`, against stand-ins |
| Several tills only through a cloud | One computer is the main till; the others join with a code and share goods, prices, staff and stock over the shop's own network ([ADR-041](adr/0041-one-till-is-the-main-till.md)) | `shop.rs`: three tills, a failing network, a lost main till, kills while joining |
| A till that joined a shop had no stock, and one restored from a backup could miss what others sold meanwhile | **Faults found on the way**, fixed, for the cloud too: the stock is handed over at one exact moment | `sync_pull.rs`, `shop.rs` |
| A power cut in the first moments of a locked file, or of the shared files, looked like a wrong key, or left a till that could not become the main till | **Two faults found by the crash runs on Windows**, fixed: the write that was cut off is taken back, an unwritten file is made anew | `encryption.rs`: cut off in the middle of a write; `shop.rs`: never written |
| On Windows a main till that was put back to an older backup could not set its shared data aside, as a file in it was still open, and did not work as the main till | **A fault found by the tests on Windows**, fixed: it stops and closes its files first | `pos-sync-http/tests/shop.rs`: once it has stopped its files are closed |
| Two tills that spoke to a shared database at the same moment could meet in the middle of a change | **A fault found on the way** in the program that stands in for the cloud, fixed: each has its turn | `local.rs`: eight at once; `shop.rs`: tills join while the main till is busy |
| A till that joined a shop which sells for real was in practice mode | **A fault found on the way**, fixed | `shop.rs` |
| A receipt from another till: "no sale with that number" | It says at which till it was sold | `returns.rs` |
| Step names broke apart on small phones in Sinhala and Tamil | **A fault found on the way**, fixed | `phone.rs` |

## Does not apply, or waits

- **What a cloud may read:** left as it is by the owner's choice. The cloud's reports read the sales. This has to be
  decided before one is hosted; afterwards it would be hard to change.
- **The shop's own S3 storage:** left out by the owner's choice.
- **Keys held in Amazon's, Azure's or Google's key services:** for large companies with staff for it.
- **Backups sent by email:** they soon get too large. One can be shared by hand.
- **A password in place of the recovery key:** people choose weak ones, and a copy that was taken could be guessed open.
- **Registering Sale OS with Google and Microsoft:** only its owner can ([steps](drives.md)). Until then the buttons are not
  there.
- **Shared between the tills of a shop, not yet:** photos of products, open tables and parked sales, and returns at
  another till than the one that sold.
- **A phone or tablet as the main till:** its system stops an app that nobody looks at.
