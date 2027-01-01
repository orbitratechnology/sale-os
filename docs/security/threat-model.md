# Sale OS threat model and security review (E19-T05)

- **Date:** 2026-11-18; the app's part reviewed again on 2026-12-27 for the native app (ADR-025)
  and the back office (ADR-026); the cloud on 2026-12-28, for Cloudflare (ADR-028)
- **Scope:** the till (one native Rust program on each system), its local SQLite database and
  backups, sync, the cloud API (Axum on Cloudflare Workers, a database for each business) and the back office it
  serves to browsers.
- **Method:** STRIDE per component, then the audits the task lists: the content policy,
  updater signing, offline PIN attack cost, dependency advisories, log redaction, card data.
- **Not done here:** an external penetration test of the cloud API (it needs a third party; see
  F-10). Everything below was checked against the code and its tests on this date.

## 1. System and trust boundaries

```text
 Cashier / owner ──▶ screens ──call──▶ pos-runtime ──▶ SQLite (pos.db, WAL, backups/)
                     (one process)     session, role,   │
                                       card guard       ├─▶ second backup folder (USB)
                                          ▲             └─▶ HTTPS ──▶ cloud API ──▶ the business's own database
                                          │                              ▲
                system keychain: database key, device refresh token      │ same origin, content policy
                                                     Owner's browser ────┘ (back office, wasm)
```

| Boundary | What crosses it | Control |
|---|---|---|
| Screens → `pos-runtime` | Calls with what a person typed | The actor comes from the session, never from an argument; each operation checks its permission first; the card-data guard checks every text. This is a line inside one process: it stops mistakes in a screen, not code already running in the till |
| Browser → cloud API | The owner's calls | Same origin only (no CORS); a content policy of the site's own files and API; the 15-minute token stays in memory |
| Rust → disk | SQLite, backups, exports, logs | Files in the user's app-data folder; network paths refused for the database; exports and backups only where the owner picks, in the system dialog or from the drives found on the computer; Android keeps the app out of cloud backups |
| Till → a stick, a network folder, a drive on the web | Encrypted backups and a small note beside each: when, why, how large, how many sales (not on the web), which version | The key never goes along. The note names no shop. A backup from there is opened only as a private copy (F-11) |
| Till → cloud | Events, pulls, reports, sign-in | HTTPS only (plain HTTP refused except to this computer); short-lived access tokens in memory; a rotating refresh token in the OS keychain, stored hashed in the cloud; no redirects followed |
| Till → the cloud's backups | The encrypted database, a piece at a time | A till reads and sends only its own register's; the owner reads their business's; the key stays on the till and on the owner's paper; SHA-256 of every piece, and of the whole before it is opened |
| Cloud API → a business | The whole request | The token's signature chooses the business, and nothing in the request does; the business checks the token again against its own records; each database holds one business; isolation tests (AT-12) on every secured route |
| Cloudflare's account → the cloud | Deployments, secrets, every business's data | The account's own sign-in and API tokens. Whoever holds it holds the cloud: two-factor sign-in, and tokens for one project |

## 2. Assets

| Asset | Where | Why it matters |
|---|---|---|
| Sales, returns, cash, stock, prices | Till database, backups, exports, cloud | Business records; tax evidence; fraud if altered |
| Staff PIN hashes (Argon2id) | Till database (`staff_users`), outbox payloads, cloud | A cracked PIN lets someone act as that person at a till |
| Owner cloud password | Never stored on the till; Argon2id hash in the cloud | Owns the business in the cloud |
| Device refresh token | OS keychain on the till; SHA-256 hash in the cloud | Lets a till sync as that register |
| Audit log | Till database and cloud | Accountability for voids, refunds, overrides |
| Card data | **Nowhere**, by design (PRD §13) | PCI scope |

## 3. STRIDE

| Component | Threat | Mitigation in place | Residual |
|---|---|---|---|
| **Operations** | *Spoofing* another user | Actor taken from the unlocked session; PIN sign-in with lockout (5 failures → 30 s, doubling) | — |
| | *Elevation*: a screen offers or calls what a role may not do | Each operation authorizes against the session's role before anything else; the permission matrix test covers every operation (E05-T03) | — |
| | *Tampering*: arguments shaped to bypass checks | Types; validation in the domain; a refused argument never reaches the service | — |
| | *Information disclosure*: card numbers typed into text fields | **F-01, fixed:** card-data guard | — |
| **Back office** | Script injection (XSS) | NSH draws text as text, never as HTML; content policy: `script-src 'self' 'wasm-unsafe-eval'`, `default-src 'none'`, no inline code or styles, `frame-ancestors 'none'` | A stolen token lasts 15 minutes at most |
| | A borrowed or shared browser | Nothing is stored; a reload asks for the password | — |
| **Till's process** | Another program of the same person reads its memory or types into its window | None: the system's account is the boundary, as for any desktop app | Lock the PC; F12 locks the till |
| **Local database** | *Information disclosure*: stolen PC, disk or backup stick | Windows profile ACLs; no card data; PINs hashed (Argon2id, 64 MiB) | Encrypted with a key in the system's keychain (F-05, ADR-023) |
| | *Information disclosure*: the paper with the recovery key is lost or seen | A new key with the owner's PIN; the till's own backups get it too ([ADR-039](../adr/0039-the-owners-key-on-paper.md)) | Copies elsewhere from before open with the old key until they are replaced or deleted; the page says so |
| | *Information disclosure*: an export of all data goes astray | Locked with a password unless the owner turns it off (AES-256) | A weak password of the owner's own can be guessed: 12 characters at least, and a random one is suggested |
| | *Elevation*: someone who is not signed in puts another till's data in place, or an old backup | Only where no shop is set up, with the recovery key; or where the data is damaged, with the PIN of an owner in the backup, held up after five wrong ones ([ADR-037](../adr/0037-a-till-comes-back-without-a-cloud.md)) | Whoever can damage `pos.db` has the system's account anyway |
| | *Tampering*: someone edits `pos.db` directly | Outbox events are immutable once acknowledged, and the cloud keeps its own copy; stock verify/rebuild finds ledger drift; audit rows | A local admin can still alter unsynced data |
| | *Denial of service*: disk full, corruption | Disk-full handling, crash-safe transactions, integrity-checked backups, restore (E19-T03) | — |
| **Sync** | *Spoofing* a register | Device credentials issued at linking; refresh tokens rotate and are revocable; revoked devices stop syncing and forget them | — |
| | *Tampering* in transit | TLS (rustls, OS roots); **F-02, fixed:** HTTPS enforced; **F-03, fixed:** no redirects | — |
| | *Repudiation* | Every event carries register, actor and sequence; inbox is idempotent | — |
| | Replay of old events | Idempotent by event id; per-register sequence; restore replay re-creates only this register's own events | — |
| **Main till** (several tills without a cloud, [ADR-041](../adr/0041-one-till-is-the-main-till.md)) | *Spoofing* a till: a stranger in the shop's network joins | A code from the owner's screen, 60 random bits, good once and for ten minutes; five wrong ones take it back | Whoever photographs the code within ten minutes and is in the network can use it; the owner sees the new till in the list and removes it |
| | *Spoofing* the main till | Both sides prove the code over the certificate, without sending it; then only that certificate is accepted, wherever it is | — |
| | *Information disclosure*: someone listens in the shop's network | TLS; the test listens to everything between three tills and finds no name, amount or token | That Sale OS runs there, and when it is busy, can be seen |
| | *Tampering* with the shared data on its disk | Encrypted with the till's key; the calls a till may make are a short list, checked for each till | A local admin on the main till has all of it, as on any till |
| | *Denial of service*: many connections | 64 at a time, ten seconds to say who they are; selling on the main till does not wait for them | Someone in the network can keep the others from syncing; they sell on |
| | *Elevation*: a till that was removed goes on asking | Its token ends within 15 minutes, its pass at once | — |
| **Cloud API** | *Elevation* across tenants | A database for each business, chosen by the signed token; AT-12 isolation tests per route; made-up requests against the contract | **F-10**: no external pen test yet |
| | *Tampering*: a stolen till or account deletes the backups | No call deletes one; only newer ones push it out, and the bucket holds every file for a week | The holder of Cloudflare's account can lift the lock |
| | *Information disclosure*: the stored backups are read | Encrypted on the till (ADR-023); the cloud has no key | A recovery key and the owner's password together open them |
| | *Denial of service*: uploads fill the store | 1 GB for each backup, seven for each till, 9 GB for all | One business can use up the room of all; the owner is told, and backups on the tills go on |
| | Credential stuffing on sign-in | Per-email and per-IP rate limits; the same answer and timing for a wrong password and an unknown email | — |
| | *Information disclosure* in errors | Problem+JSON with codes; another business's records answer as not found | — |
| **The owner's drive** | *Information disclosure*: the company, or whoever gets into the account, reads the backups | Encrypted on the till; the key never goes there. The till sees only its own files ([ADR-040](../adr/0040-the-owners-drive-with-a-code.md)) | They see when a shop makes copies and how large they are |
| | *Spoofing*: someone else's drive is signed in to at an open till | Only an owner can; the place shows whose it is, and the copies there open with the recovery key only | — |
| | *Elevation*: the permission is stolen from the till | In the system's keychain; it opens nothing but Sale OS's own files | The owner takes it back in their Google or Microsoft account |
| **Supply chain** | Vulnerable dependencies | `cargo deny` (advisories, licenses, sources) in CI. No JavaScript package ships with, builds or tests the app (F-04) | — |
| | Malicious update | Updates are off until there is a key. When on: a manifest signed with it, HTTPS, size and SHA-256, never an older version (NSH updater; docs/releasing.md) | **F-09**: packages are not code-signed yet |

## 4. Findings

| ID | Severity | Finding | Status |
|---|---|---|---|
| F-01 | High | A card number typed into any free-text field (product name, note, address…) would have been stored, synced and possibly logged. Only tender and refund references were checked. | **Fixed.** Every argument with text is checked before the operation runs (`card_guard.rs`); refused with `CARD_DATA_REJECTED`. Test: 195 text argument positions, then the database, WAL, backups and logs are scanned clean. |
| F-02 | Medium | The cloud client accepted an `http://` base URL, which would send tokens and passwords in clear text if `POS_CLOUD_URL` were mistyped. | **Fixed.** HTTPS required; plain HTTP only to loopback (development and tests). |
| F-03 | Low | The cloud client followed redirects. | **Fixed.** Redirects are not followed (the API never redirects). |
| F-04 | Low (dev tools only) | Known weaknesses in two JavaScript packages behind the linters. Neither shipped in the app. | **Gone (2026-12-28).** The repository and its CI use no JavaScript package. |
| F-05 | High | The till database, its backups and the second-folder (USB) copies were plain SQLite. A stolen PC, disk or stick exposed the business's records and the staff PIN hashes, and a 4–6 digit PIN falls to an offline attack in seconds to hours (§6). | **Fixed (2026-11-19), ADR-023.** SQLCipher 4 with a 256-bit key in the OS keychain; backups encrypted with the same key; plain databases and backups converted on first start; an owner recovery key (shown in Settings → Backups, audited); a locked-data screen to type it. Residual: the keychain is only as strong as the Windows account, the owner must keep the recovery key, and the full data export is plain by design. |
| F-06 | Medium | PIN hashes sync to the cloud and to every register (so any staff member can sign in on any till offline), so one stolen till exposes every PIN hash. | **Accepted in ADR-013.** A PIN only works physically at a till; cloud owner actions need the owner's password. Re-assessed here: unchanged, given F-05's controls. |
| F-07 | Low | `dev_money_add`, a Stage 0 demo command, was still registered in release builds. It was a pure calculation with no data access. | **Fixed (2026-11-21).** Deleted. The cloud's `/_debug/money-add` stays behind `debug_routes`, off in production. |
| F-08 | Low | The content policy allowed inline styles. | **Gone (2026-12-27).** The till shows no web page, and the back office has a stricter policy (§5). |
| F-09 | — | The packages are not code-signed, and updates are built but off, until the owner has certificates and an update key. | Tracked in E19-T06 (release blocker); steps in docs/releasing.md. |
| F-11 | Medium | RUSTSEC-2026-0459: the bundled SQLite (before 3.54) can return stale process memory when a database is opened beside a crafted `-wal`. No `sqlx` release takes the fixed `libsqlite3-sys` yet, and the backup check and restore opened backups in place, which could be on a stick someone else wrote. | **Mitigated (2026-11-19).** Backups from elsewhere are checked as a private copy of the single file; restore copies the file into the data folder first, then checks and describes that copy. Test: a stranger's `-wal` beside a backup is never read. Remove the `deny.toml` exception when `sqlx` moves to `libsqlite3-sys` 0.39. |
| F-12 | Medium | Text with a NUL character, which the first database could not store, gave a server error, and an event holding one was answered "try again later": the till would have sent it for ever and synced nothing after it. Found by the made-up requests. | **Fixed (2026-12-28).** Such a request is refused as invalid; such an event is recorded as rejected and the next one goes on. Test: `an_event_with_a_nul_character_is_settled_and_the_next_one_goes_on`. |
| F-10 | — | No external penetration test of the cloud API's tenancy and auth. In-house: a database for each business, AT-12 isolation on every route, contract fuzzing, auth tests. | **Open: needs a third party** before the cloud goes beyond the pilot. |

## 5. Audits

**What the till's process may do.** It is a native program with its user's rights: files, network,
devices. Nothing in it runs code that it did not ship: no web view, no script engine, no plug-ins.
It opens no port, except on a computer that an owner made the shop's main till: there it listens on 47811 (or one of
the next three) for the other tills, over TLS, for as long as that is switched on. It talks to the cloud address it was built for (or `POS_CLOUD_URL`), to Google or
Microsoft once an owner signed in to a drive there, all over HTTPS, to the main till it joined, and to the printers and devices that an owner chose.

**Content policy of the back office** (`apps/cloud-api/src/web.rs`). `default-src 'none'`;
`script-src 'self' 'wasm-unsafe-eval'` (WebAssembly may be compiled; `eval` may not);
`style-src 'self'`; `img-src 'self' blob: data:`; `connect-src`, `font-src` and `manifest-src
'self'`; `base-uri`, `form-action` and `frame-ancestors 'none'`; with `nosniff`, `no-referrer` and
HSTS. `apps/cloud-api/tests/back_office.rs` walks every page in Chromium and fails on any violation.

**Updater signing.** Built, not turned on (F-09).

**Log redaction** (`crates/pos-observability`):
- Fields whose names contain `pin`, `password`, `token`, `secret`, `authorization`, `cookie`,
  `api_key`, `cvv`, `pan` or `card_number` are written as `[REDACTED]`.
- Luhn-valid 14–19 digit runs in any logged text are masked to `[CARD …1234]`.
- No request bodies or arguments are logged, on the till or in the cloud.
- A shop's log is plain (ADR-043): only what Sale OS itself says, as a fixed sentence with an error code.
  What libraries and the system say, paths, addresses and names stay out; the toolkit's own log is off.
- A failed operation logs its code, never its arguments. The card-data refusal logs the field name only.
- The sweep test confirms the logs hold no card number after 195 attempts.

**Dependencies:**
- `cargo deny check` (2026-12-27): bans, licenses and sources ok; advisories ok with the dated
  exceptions in `deny.toml` (SQLite's F-11, zbus 4 under the Linux keychain, three unmaintained
  crates).

## 6. Offline PIN attack cost

The PIN is 4–8 digits, hashed with Argon2id at m = 64 MiB, t = 3, p = 1 with a per-user salt
(ADR-013). One verification measured about 135 ms on one core. The per-user salt means each
PIN must be attacked on its own.

| Attacker | Rate (guesses/s, estimate) | 4 digits (10⁴) | 6 digits (10⁶) | 8 digits (10⁸) |
|---|---|---|---|---|
| One core | 7 | 24 min | 40 h | 160 days |
| 16-core desktop (memory-bound) | ~100 | 100 s | 2.8 h | 12 days |
| High-end GPU (64 MiB per lane) | ~1,000 | 10 s | 17 min | 28 h |

These are worst cases (the whole space); the average is half. Conclusion: **the hash slows an
attacker but does not stop one.** A stolen database means its PINs are known within hours.
Protecting the hashes means protecting the file (F-05, ADR-023). Online guessing at a till is
bounded by the lockout.

## 7. PCI scope statement

Sale OS does not store, process or transmit cardholder data:
- Card payments are taken on a separate, standalone terminal. Sale OS records only the tender
  type, the amount and an optional terminal reference (approval code), which is refused if it
  looks like a card number (PAY-005).
- No PAN, CVV, PIN block or track data is stored or logged:
  - The guard refuses card numbers and swipes in every argument.
  - The log layer masks Luhn-valid runs.
  - The sweep test scans the database, WAL, backups and logs after typing a test PAN
    everywhere.
- Staff "PINs" are Sale OS sign-in PINs, not payment PINs.

With a standalone terminal, the till is outside the cardholder data environment. That should
be confirmed with the acquirer when an integrated terminal is considered (it would change this
statement).

## 8. Re-review

Repeat when any of these changes:
- a new operation that takes free text (the sweep covers it automatically once it is in the
  permission table);
- the sync protocol or cloud authentication;
- an integrated payment terminal;
- the updater (E19-T06).
