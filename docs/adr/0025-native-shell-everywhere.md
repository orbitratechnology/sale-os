# ADR-025: The app is one Rust program on Native Shell (NSH)

- **Status:** Accepted
- **Date:** 2026-12-27
- **Source:** Owner's request to port Sale OS completely to NSH, native first, for Windows, macOS,
  Linux, Android, iOS and the web
- **Supersedes:** ADR-012, ADR-018 and ADR-021 (retired)

## Context

The first Sale OS was a web page in a desktop shell: two languages with a bridge between them, a
browser inside every installer, and Windows only. The rules (money, tax, stock, sync) were already
in tested Rust crates.

NSH draws with each system's own views and offers two ways to write an app: TSX, run by a small
JavaScript engine, or Rust, with none.

## Decision

- **All Rust.** `apps/pos` is an NSH app with a Rust root (`"rust": "."`, `"root": "App"`). The
  product's logic is Rust already; NSH recommends Rust for large, demanding apps; there is no
  bridge, no generated bindings and no second toolchain, and the compiler checks a screen against
  the operation it calls.
- **The rules did not move.** What a till does apart from showing pages is
  `crates/pos-runtime`: the services, the session, workers, backups, keys, and one function per
  operation (`api::*`). It has no UI toolkit in it (`xtask check-deps` refuses one).
- **Rust stays the authority** for carts, prices, permissions and everything kept. A screen asks
  `pos-runtime` and shows the answer; it never adds amounts. Screens share state through signals
  owned by a few stores; there is no cache to invalidate beside them.
- **Every operation checks the session's role itself**, first. The screens hide what a person may
  not do, and nothing relies on that.
- **Every argument that a person types is checked for card numbers** before the operation runs.
- **A platform's missing feature is left out**, not imitated (README, "What runs where").
- **The same data.** The app keeps the id `dev.saleos.pos` and opens the folder and the keychain
  entry the first app used, so an installed till goes on where it was.

## Consequences

- One code base for five systems and the browser, and no browser inside a download.
- **The repository is Rust only:** tests, tools and checks too. CI needs no other language.
- UI tests are `cargo test`: they press, type and scan in the real screens on a real database
  without a window, so they run on every system's runner.
- `unsafe` stays forbidden in our code. Android's folders and USB ports are reached through the safe
  part of `jni` (`apps/pos/src/till/android`). The folder picker and its bookmark on iOS come from
  `frust-file-dialogs`, reviewed at 0.6.10 and pinned to it; it is built for iOS only.
- NSH is young (0.11). Its crates, `nsh.json` and the CLI in CI are pinned to one minor version;
  moving to the next is a task of its own, with the full suite as the check.
- Linux needs GTK 4.14 (Ubuntu 24.04 or newer) and macOS version 14.
- A listener cannot stop a key in NSH; ADR-027 says how scans work without that.
- What only a person can judge (feel, real hardware, screen readers) still has to be tried on each
  system; status.md lists what has not been.
