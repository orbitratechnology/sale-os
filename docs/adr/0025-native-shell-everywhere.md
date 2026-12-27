# ADR-025: The app is one Rust program on Native Shell (NSH)

- **Status:** Accepted
- **Date:** 2026-12-27
- **Source:** Owner's request to port Sale OS completely to NSH, native first, for Windows, macOS,
  Linux, Android, iOS and the web
- **Supersedes:** ADR-012 (typed IPC), ADR-018 (frontend state), ADR-021 (WebView2 installer)

## Context

Sale OS was a Tauri shell around a React page: about 13,000 lines of Rust to carry calls between
the two, 30,000 lines of TypeScript, and a WebView that made each Windows installer about 300 MB.
It shipped for Windows only. The rules (money, tax, stock, sync) were already in tested Rust crates.

NSH draws with each system's own views and offers two ways to write an app: TSX, run by a small
JavaScript engine, or Rust, with none.

## Decision

- **All Rust.** `apps/pos` is an NSH app with a Rust root (`"rust": "."`, `"root": "App"`). The
  product's logic is Rust already; NSH recommends Rust for large, demanding apps; there is no
  bridge, no generated bindings and no second toolchain, and the compiler checks a screen against
  the operation it calls.
- **The rules did not move.** What the old shell did apart from showing pages became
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
  entry the Tauri app used, so an installed till goes on where it was.

## Consequences

- One code base for five systems and the browser. An unsigned download is a fraction of the old
  one, since nothing carries a browser.
- UI tests are `cargo test`: they press, type and scan in the real screens on a real database
  without a window, so they run on every system's runner.
- NSH is young (0.11). Its crates, `nsh.json` and the CLI in CI are pinned to one minor version;
  moving to the next is a task of its own, with the full suite as the check.
- Linux needs GTK 4.14 (Ubuntu 24.04 or newer) and macOS version 14.
- A listener cannot stop a key in NSH; ADR-027 says how scans work without that.
- What only a person can judge (feel, real hardware, screen readers) still has to be tried on each
  system; status.md lists what has not been.
