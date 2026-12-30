# ADR-029: Scans are heard everywhere in the checkout

- **Status:** Accepted
- **Date:** 2026-12-30
- **Amends:** ADR-027, whose detector and scan area stay as they are

## Context

A scanner that types was heard only while no text field and no dialog had the keyboard. Elsewhere its
code went where a person's typing goes: into a quantity, or its Enter pressed the button of a dialog,
such as "Close drawer". A scanner on a port was ignored without a word while a dialog was open.

NSH leaves the keys of a text field to the field: nothing around it can take them away.

## Decision

- **In a field** the characters arrive. The field remembers what it held when a burst at a scanner's
  speed began (`scan/field.rs`); if the scanner's Enter or Tab ends it, the text goes back and the code
  goes where scans go. Only six characters or more count, and only speed: "10" and Enter, or a steady
  rhythm on the number pad, are a person's.
- A field for an amount or a quantity never holds a code, on any screen. Fields for words give it up
  in the checkout only; elsewhere a code may be meant for them.
- **Over a dialog** the scan area hears the keys as before. A button with the keyboard does nothing for
  a key that comes within 100 ms of a scanner's (`scan::is_typing`), because the system may press it
  before the till has captured the key.
- **Where a code goes** is decided in one place for every scanner (`shell::route_scan`): the screen that
  takes codes, else the bill. In the checkout an open dialog makes way, and so does payment while no
  money is recorded. Otherwise (weighing, an approval, a card payment that runs, money recorded) the
  till beeps and says why.
- A line holds at most a million of an item, less than any barcode of eight digits.

## Consequences

- What was typed into a dialog of the checkout is lost when an item is scanned over it.
- A slow scanner (40 ms a key and more) still types into a field, as before.
