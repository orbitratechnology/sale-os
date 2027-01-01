# ADR-022: Keyboard-wedge scan detection

- **Status:** Accepted; amended by ADR-027 (how the native app hears the keys)
- **Date:** 2026-11-05, amended 2026-11-20
- **Source:** Task E07-T01 (keyboard-wedge capture spike), E21-T03; BAR-002, BAR-007

## Context

USB HID scanners in keyboard mode type the barcode as key events, normally a few milliseconds
apart, followed by a configurable suffix (Enter, Tab or none). The till has to tell these bursts
apart from human typing without dropping or merging rapid scans (AT-03).

## Decision

- Detection is a pure state machine over keys and their times (`apps/pos/src/scan/detector.rs`).
- A burst is a scan when:
  - it has at least 4 characters;
  - its **average** inter-key gap is at most 35 ms;
  - it ends with the configured suffix (or with silence when there is no suffix).
- **Stall tolerance:** up to 2 single delays of at most 150 ms are absorbed inside a burst
  whose characters so far arrived at scanner speed. This is required, not cosmetic: a busy
  computer once delivered one key 41 ms late, and a rule that split on any slow gap dropped the
  burst's beginning and delivered the rest as a *truncated barcode*, which can match a different
  product. A stall right after the first key is absorbed too.
- **Slow scanners are recognised by rhythm** (older cordless and Bluetooth ones). A burst of at
  least 6 characters that ends with the suffix, whose gaps sit close to their median (85% within
  0.5–1.8× the median) and average up to 120 ms, is a scan. Human typing is irregular and stays
  out.
- **Codes of 2 or 3 characters** count when the suffix ends them at scanner speed, unless a burst
  was discarded in the previous 300 ms: the tail of an interrupted scan is never delivered as a
  short code.
- **GS is kept:** Ctrl+] inside a burst becomes `\x1d` for GS1 decoding. A lone Ctrl+] is still a
  shortcut.
- **A fast burst without the configured suffix is reported**, and the till explains the setting
  instead of failing silently.
- **Focus:** with no text field focused, scan characters are swallowed. In the code field they
  appear as typed. Any other text field is never intercepted.
- **After a press the till takes the keyboard back**, so that the next scan is heard. The system hands
  it over a moment later. On a busy computer somebody can go into a field in that moment; the field then
  gets it back (`scan::take_keyboard`, and `take_keyboard_soon` once what has changed is on screen).
  Fields carry their reference with `known_as` for this.
- Each scan gets a `scanEventId`. Repeated *delivery* is de-duplicated by that ID (E07-T02).
  Identical scans are never de-duplicated by value or time.

## Consequences

- **No-suffix mode** ends a scan on silence (200 ms), so consecutive scans must be more than
  150 ms apart. This always holds physically, because presenting the next item takes at least
  about 250 ms, but rapid *automated* re-sends would merge. The setup guide recommends an Enter
  suffix.
- **Evidence:** `apps/pos/src/scan/detector_tests.rs` (stalls, slow scanners, short codes, GS, human
  rhythm) and the scans typed into the real checkout screen in `apps/pos/tests`.
- Real scanners are still to be measured (E20-T02).
