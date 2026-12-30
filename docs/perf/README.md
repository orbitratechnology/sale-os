# Performance runs

PRD §14 targets, measured by `crates/pos-bench` (E19-T01) on a register database of 50,000
variants, 100,000 barcodes and 500,000 sale lines, through the services the app's commands
call. Each run writes `<date>.md` (the table) and `<date>.json` (the numbers).

```text
cargo run --release -p pos-bench -- --scale full --markdown docs/perf/<date>.md --json docs/perf/<date>.json
```

Without `--baseline`, a full run fails when a target is missed at p95. On Windows the same
binary is `pos-bench.exe`; the run that decides the pilot is on the D-05 reference machine
(Windows 11, 4-core i3-12100 class, 8 GB RAM, SSD).

A reduced suite (`--scale small`) runs weekly in CI (`.github/workflows/perf.yml`) and fails
when a median is more than 20% (and 0.5 ms) slower than the last good run on the same runner.

`crash-harness.md` is the AT-05 crash-consistency report (E02-T04).

`<date>-screens.md` is the screen side, measured by `apps/pos/tests/work.rs` on the real screens and
a real database, without a window:

- **How much work** a step makes (views changed, texts measured). The counts are the same on every
  machine, so CI compares them on every change: a scan must not cost more in a long cart.
- **How long** it takes on this machine: from the key press until the result is laid out and ready
  to draw. The system's own drawing comes on top (a frame at 60 Hz is 16.7 ms).
  It gives medians: the test engine adds pauses of its own to some steps, so its slowest times
  say nothing. The p95 of the work behind a scan is in the `pos-bench` report.

```text
cargo test --release -p pos-app --test work -- --ignored --nocapture
```

`<date>-footprint.md` is what the real till asks of a small, old PC, measured by `cargo xtask
footprint` on a virtual screen: from its start until its window is there, its memory over a day of 500
sales in a shop of 5,000 products, and the processor while nobody does anything. It fails above 5 s,
300 MB, 30 MB more at the end of the day than after its first tenth, or 1% of one core. It runs weekly
in CI. On Windows the system draws with the graphics card; look at the pilot's own PC too.

```text
cargo build --release -p pos-app && cargo xtask footprint
```

The Windows release carries the same program as `pilot-tools\screen-timings.exe` (pilot runbook
§11).
