# Pilot runbook (E19-T11)

For whoever installs and supports Sale OS in a pilot shop. Restoring backups has its own runbook:
[`restore-drill.md`](restore-drill.md). What data is kept, and for how long:
[`../policies/data-retention.md`](../policies/data-retention.md).

`<app data>` holds the database (`pos.db`), `backups`, `logs` and `backup-config.json`:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\dev.saleos.pos` |
| macOS | `~/Library/Application Support/dev.saleos.pos` |
| Linux | `~/.local/share/dev.saleos.pos` |

The steps below are for Windows, where the pilot is; the others are the same but for the installer.

## 1. Install

1. **The PC.**
   - Windows 10/11, 64-bit, with the local disk for `<app data>`. A network drive is refused.
   - The Windows account that runs the till **has a password**: it protects the database key
     (ADR-023).
   - BitLocker or device encryption is recommended on top.
2. **Install.**
   - The installers come from the GitHub Actions workflow "Release packages": the artefact
     `sale-os-windows-<commit>` holds `Sale OS-setup.exe` (per user, no administrator needed),
     `SHA256SUMS.txt` (compare it with `Get-FileHash` before installing), and in `pilot-tools/` the
     two performance checks of §11.
   - Nothing else is needed and no internet.
   - **Over an earlier version:** close Sale OS and let it back up, then install the new one. The
     data stays in `<app data>` and is opened with the same key. Settings → Backups should show the
     old backups; check it before selling.
   - Installers are signed once E19-T06 is done. Until then, Windows SmartScreen warns about
     an unknown publisher: check the file came from us, then choose "Run anyway".
   - Mac: move Sale OS to Applications. Linux: `sudo apt install ./sale-os_<version>_amd64.deb`
     (Ubuntu 24.04 or newer). Tablets: the `.apk`, or the store once it is there.
3. **Hardware.**
   - Plug in the receipt printer and the barcode scanner (keyboard mode, Enter after each code).
   - In Settings → Scanner, check the suffix matches the scanner's.
4. **Start Sale OS.** It creates the encrypted database and stores its key in the Windows
   Credential Manager. If Settings → Backups says the data is not encrypted, the keychain
   could not be used: find out why before going live.

## 2. First run

1. The setup wizard asks for:
   - the business (name, country, time zone, currency, whether prices include tax);
   - the first location and till;
   - the owner's name and PIN;
   - the tax rates.

   It works offline and takes a few minutes. The till starts in **SANDBOX** mode (practice
   sales, excluded from reports), and **Getting started** lists what is left, each with a
   button (also on the SANDBOX banner until Live).
2. **Products.** Products (**F6**): add them one by one, or import a CSV file there.
3. **Staff.** Settings → Staff: add cashiers and managers with their own PINs. Nobody shares
   the owner's PIN.
4. **Recovery key.**
   - The owner opens Settings → Backups → Show recovery key and prints the sheet (receipt paper fades: copy the 8
     groups by hand too), or writes the key down. Then "I have it on paper", and type the two groups it asks for from
     the paper. The paper is kept away from the till, and not beside a backup stick.
   - **Without it, backups cannot be opened on another computer.**
5. **Logo.** Settings → Business → Choose a logo… (PNG or JPEG). It is printed on receipts
   saved as PDF.
6. **Where copies go.** Settings → Backups → Add a place: a USB stick, and the shop's own OneDrive, Google Drive or
   Dropbox if it is on this computer. On any device, *Google Drive…* and *OneDrive…* sign in with a code on the owner's
   phone (where the build has them: [drives](../drives.md)). Two places are better than one. Phones and tablets have it too: make a folder on
   the stick first.
7. **Practise** a few sales, a return, and a drawer open and close. Then **Go live** (the
   SANDBOX banner → Go live…). Sandbox sales stay excluded from reports.

## 3. Linking to the cloud

Only when the shop uses the cloud (several tills, or reports away from the shop).

- **The first till** (Settings → Cloud → Link this till → Create the cloud business from this
  till):
  - the owner signs in with the cloud account;
  - this till's business, products and staff become the cloud business, and nothing on the
    till changes;
  - then its sales are sent (the status bar shows "Waiting to be sent (n)", then "All sent").
- **Another till** (Link this till → Join a business): it downloads the business, then numbers
  its own receipts with its own till code.
- **"Linking was interrupted":** sign in again; it resumes where it stopped.
- **Linking needs the internet.** Afterwards the till sells offline as before and sends when it
  can.

### Several tills without a cloud

For one shop on one network ([ADR-041](../adr/0041-one-till-is-the-main-till.md)).

1. Choose the computer that is on whenever the shop is open, and that has the products. Turn its sleep off in Windows'
   power settings. Settings → **Several tills** →
   **Make it the main till**. Windows asks whether Sale OS may use the network: tick private networks, **Allow**. If the
   question did not come, or was answered no: Windows Security → Firewall → Allow an app → Sale OS, private networks.
2. **Show a code**. On the other till choose **Join another till of your shop** on its first page (or Settings → Several
   tills → Join), and scan or type it. It is good once and for ten minutes.
3. The new till starts again; sign in with a PIN of the shop. Sell one thing there and see it under Reports → All tills on
   the main till, and the stock go down on both.
4. Give the **main till** a place for copies first of all (Settings → Backups): its backups hold what all tills share.

- **"Main till: Offline (n pending)"** in the status: the main till is off, or on another network (a guest Wi-Fi, a
  second router). The till sells on and sends later. After ten minutes with both on: is the network of the main till
  still "private" in Windows? A new router makes it "public", where the firewall closes the door.
- **Updates:** the main till first, then the others.
- **Goods come back** at the till that sold them; the receipt number begins with its code. Photos of products, parked
  sales and printers stay on each till.

## 4. The daily close

1. **F10** (Cash drawer) → **Count the drawer** → **Close the drawer**.
   - Cashiers count blind.
   - A manager sees the expected cash, the variance and the Z summary.
2. If the variance is not zero, count again before closing. The Z summary is kept: "Last Z
   summary" shows it again.
3. Check the status bar.
   - "All sent" is good.
   - "Offline (n waiting)" is fine overnight: it sends when the internet is back.
   - "Attention needed": see §7.
4. Backups happen on their own: daily, hourly when something changed, and when the app closes.
   A linked till also sends one a day to the cloud. When no copy has left the till for a week, it says so to
   owners and managers. Put the stick in, or see Settings → Backups.

## 5. A replaced or broken PC

**Linked till.** With the recovery key, bring the till back as it was, from its backup in the cloud
([restore drill](restore-drill.md#a-new-device-from-the-cloud)). Without it:
1. Install Sale OS on the new PC (§1).
2. Settings → Cloud → Link this till → Join a business. It downloads the business.
3. The owner opens the back office in a browser (the cloud's address), **Registers**, and
   disconnects the old till, so the old PC can never sync again.

Sales the old PC had sent are in the cloud. Sales it had not sent are lost unless its disk can
be read: then bring the till back from its `pos.db` as one file ([restore drill](restore-drill.md#on-a-new-device)).

**Unlinked till.** On the new PC choose **Bring a till back from a backup** and take the newest one from the
second folder ([restore drill](restore-drill.md#on-a-new-device)). It asks for the old till's **recovery key**.

## 6. A revoked device

The status bar says "Device revoked · saved on this computer".
- **What happened:** the owner disconnected this till in the cloud (or a business deletion
  revoked it).
- **What still works:** it keeps selling and keeps everything locally, but sends nothing.
- **Fix:**
  1. Find out why it was revoked.
  2. If it should sync again, link it again (Settings → Cloud → Link this till → Join a
     business). The owner signs in.
  3. Anything it sold while revoked is sent after linking.

## 7. "Attention needed"

The status bar says "Attention needed (n changed in two places, m not taken)".

1. **Changed in two places.** The same thing was changed here and in the cloud at the same time.
   - A manager opens "Choose what to keep" (status bar) or Settings → Cloud → Changed in two places.
   - For each field they choose what to keep. Nothing is overwritten until they do.
2. **Refused by the cloud** (Settings → Cloud).
   - An event the cloud would not accept, for example a duplicate barcode or SKU. "View what
     was sent" shows it.
   - Usually fixed by changing the product on the till; the change is sent as a new event.
   - If it is not clear, save a diagnostics file (§9) and escalate (§10).
3. **"Update required · saved on this computer".**
   - The cloud needs a newer Sale OS (E19-T09). Selling goes on.
   - Install the update. Everything queued is then sent; nothing is lost.
4. **"This computer's clock is more than 10 minutes off":** correct the Windows date and time.
5. **"Offline" for more than a day:** check the shop's internet, then save diagnostics.

## 8. A locked database

The till opens on **"This till's data is locked"**. The data is encrypted, and this Windows
account does not have the key: a new account, a reinstalled Windows, or a backup brought from
another till.
1. Type the **recovery key** from the owner's paper, or scan its square code. The screen says which group is wrong. It is
   checked, kept, and the app restarts.
2. No recovery key: do not delete anything. Escalate (§10).

## 9. Diagnostics

Anyone signed in clicks **Save diagnostics…** in the status bar and saves the ZIP. Send it to
support with the time and what happened.

It holds:
- the till's state: versions, schema, the integrity check, stock drift, sync counts, print
  jobs, settings;
- the last 100 audit actions, as identifiers only;
- the last 7 days of logs, already redacted.

It holds no business records, PINs, tokens or card numbers.

## 10. Support and escalation

See [`support-process.md`](support-process.md).

## 11. Performance check (optional)

Not required before going live: the owner decided to skip the reference-PC run (D-12 in
`docs/backlog/03-decisions.md`). Run it when a shop PC is available, or when a till feels
slow. Run both checks on that PC, with the shop's own catalogue, while the till is still in
**SANDBOX** mode. Keep the files they write: they go into `docs/perf/` with the date.

**1. The database:** `pilot-tools\pos-bench.exe --scale full` (E19-T01). It writes its own
report.

**2. The screens:** `pilot-tools\screen-timings.exe --ignored --nocapture` in PowerShell. It
sells in a shop of its own in a temporary folder and touches nothing of the till's. It prints the
median time of a scan, of opening and closing payment, and of going to Products and back.
Keep the output with the PC's name and date.

| Line | Expect (median) | If not |
|---|---|---|
| Scan, its line and total on screen | under 50 ms (`NFR-add-to-cart` allows 100 ms with the drawing) | Escalate with both files |
| Payment open and closed | under 100 ms (two steps) | Escalate with both files |
| Products and back | under 150 ms (two steps) | Note it; escalate if over 300 ms |

Also write down, with a watch, how long Sale OS takes to start after the PC restarted (escalate if
over 5 s), and its memory in the Task Manager after an hour of selling.
