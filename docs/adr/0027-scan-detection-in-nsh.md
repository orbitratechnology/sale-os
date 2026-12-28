# ADR-027: Keyboard-wedge scans in the native app

- **Status:** Accepted
- **Date:** 2026-12-27
- **Amends:** ADR-022, whose rules for telling a scan from typing stay as they are

## Context

ADR-022 swallowed a scanner's keys with a capture listener on the page. In NSH a listener cannot
stop a key: a scanner's Enter would press the focused button, and its Tab would move the focus.

## Decision

- The detector is the same state machine, ported with all its cases (`scan/detector.rs`,
  `scan/detector_tests.rs`).
- The till's screen is one focusable area around everything (`scan/wedge.rs`). It hears each key
  whatever inside it has the keyboard. From the first character of a possible scan until the scan
  ends, the area **captures** Enter, Tab and Space (`capture_keys`), so the suffix reaches it and
  nothing else.
- Times are the key events' own, not when the app got to them, so a busy moment does not split a
  scan.
- In a text field the field has the keys. The code field takes a scan as text and Enter, and the
  amount fields refuse what looks like a barcode.
- Serial and USB HID scanners report through `pos-device-hw` and need no focus.
- Phones and tablets also scan with the camera's live view (`till/camera.rs`). In the checkout it
  stays open and adds each item it reads; for a field it closes after one code. The codes go where
  a scanner's go. What is read stays on the device.
- The view is the community module `nsh-scanner`: Camera2 on Android and AVFoundation on iOS, with
  the decoder in Rust. Google's and Apple's own code scanners were not taken: they read different
  sets of codes, and Google's needs Play services. The module is new, so its source was read in
  full, its Java compared with the compiled library it ships, and the version is pinned to 0.3.0.
  A newer version is read the same way before it is taken.

## Consequences

- A person who types a letter with no field focused cannot press a button with Enter for the
  moment until the detector gives up. Nobody has a reason to.
- Real scanners on Windows, macOS and phones are still to be measured (E20-T02).
