# ADR-043: Nothing technical reaches a person or a shop's log

- **Status:** Accepted
- **Date:** 2027-01-01
- **Extends:** ADR-025, ADR-029

## Context

A message such as "serial: Access is denied (os error 5)" helps nobody at a counter, and a log that repeats what
libraries say can tell a stranger how the shop's computer is set up.

## Decision

- **The runtime says what is wrong, not in words.** An error has a code; a device has a `Trouble` (not there, in use, no
  paper …). The app has one sentence for each, with what to do about it, in three languages. Text that a system or a
  library made is never passed on. A test forbids it in the screens.
- **A part that stops is not the end.** Each screen, dialog and window is guarded: it says that it stopped and that what
  was saved is safe, and opens again at a press. The customer's screen draws itself anew without a word.
- **The log of a shop is plain:** the time, one of our own sentences, and a code. No addresses, paths, names or texts
  of libraries, and the toolkit's own log is off. It is kept for 7 days on the till and goes nowhere by itself.
- **Support gets a report that the owner saves and sends** (*Settings → About*). It is the only place with versions and
  counts, and says what is in it before it is saved.

## Consequences

- A fault of a shop is found with the report and the codes, not by reading a screen over the phone.
- The cloud's own logs are for whoever runs the cloud and are not part of this.
