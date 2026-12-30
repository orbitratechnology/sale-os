//! `cargo xtask footprint [--sales N] [--report FILE]`: what the till asks of a small, old PC. It opens
//! the real window on a virtual screen, in a shop of 5,000 products, and sells all day by scanner and
//! keys: two scans, F9, Enter, Enter. It measures the start, the memory as the day goes on, and the
//! processor while nobody does anything, and fails above the limits below.
//!
//! A day of 500 sales takes about seven minutes; `--sales 60` is a quick look.
//!
//! Linux only, and drawn without a graphics card: a PC with one does less. Needs `cargo build
//! --release -p pos-app` first, and what `window-smoke` needs.

#![allow(clippy::disallowed_types)] // Seconds, megabytes and shares; no money.

use crate::pos_dev;
use crate::window::{Desk, close, text};
use anyhow::{Context, Result, bail, ensure};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// From the start of the program until its window is there.
const START: Duration = Duration::from_secs(5);
const MEMORY_MB: f64 = 300.0;
/// Over the whole day, once the first tenth of the sales has warmed everything up.
const GROWTH_MB: f64 = 30.0;
/// Of one processor core.
const IDLE_PERCENT: f64 = 1.0;
const SALES: u32 = 500;

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (mut sales, mut report) = (SALES, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = args.next().with_context(|| format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--sales" => sales = value.parse()?,
            "--report" => report = Some(PathBuf::from(value)),
            other => bail!("unknown argument {other}"),
        }
    }
    ensure!(sales >= 20, "at least 20 sales, or there is nothing to compare");
    let app = root.join("target/release/sale-os");
    ensure!(app.exists(), "run `cargo build --release -p pos-app` first");

    let desk = Desk::new()?;
    let data = desk.data();
    text(pos_dev("seed").args(["--profile", "shop5k", "--dir"]).arg(&data))?;
    let began = Instant::now();
    let mut till = desk.open(&app)?;
    let start = began.elapsed();
    let id = till.id();
    std::thread::sleep(Duration::from_secs(3));
    desk.focus()?;
    // The first of the staff, and their PIN.
    desk.act(&["mousemove", "860", "316", "click", "1", "sleep", "1"])?;
    desk.act(&["type", "--delay", "120", "1234"])?;
    desk.act(&["key", "Return", "sleep", "3"])?;

    let picture = root.join("target/footprint.png");
    let mut memory = Vec::new();
    let tenth = sales / 10;
    for n in 1..=sales {
        sell(&desk, u64::from(n))?;
        ensure!(!till.ended()?, "the till closed by itself after {n} sales");
        if n == 2 && made(&data)? == 0 {
            desk.picture(&picture)?;
            bail!("the first sales were not recorded: see {}", picture.display());
        }
        if n % tenth == 0 {
            std::thread::sleep(Duration::from_secs(1));
            memory.push((n, memory_mb(id)?));
        }
    }
    std::thread::sleep(Duration::from_secs(10));
    let idle = idle_percent(id, Duration::from_secs(20))?;
    desk.picture(&picture)?;
    close(&mut till)?;
    let recorded = made(&data)?;
    ensure!(
        recorded == sales,
        "{recorded} sales were recorded of {sales}: see {}",
        picture.display()
    );

    let first = memory.first().map_or(0.0, |m| m.1);
    let most = memory.iter().map(|m| m.1).fold(0.0, f64::max);
    let grown = memory.last().map_or(0.0, |m| m.1) - first;
    let mut out = String::from("| What | Measured | At most |\n|---|---|---|\n");
    let mut wrong = Vec::new();
    let mut row = |what: &str, measured: f64, unit: &str, limit: f64| {
        let _ = writeln!(out, "| {what} | {measured:.1} {unit} | {limit:.0} {unit} |");
        if measured > limit {
            wrong.push(format!("{what}: {measured:.1} {unit}"));
        }
    };
    row(
        "Start, until the window is there",
        start.as_secs_f64(),
        "s",
        START.as_secs_f64(),
    );
    row("Memory, the most", most, "MB", MEMORY_MB);
    row(
        &format!("Memory, more after {sales} sales than after {tenth}"),
        grown,
        "MB",
        GROWTH_MB,
    );
    row("Processor while nobody does anything", idle, "%", IDLE_PERCENT);
    let _ = writeln!(out, "\nMemory during the day:");
    for (n, mb) in &memory {
        let _ = writeln!(out, "- after {n} sales: {mb:.0} MB");
    }
    print!("{out}");
    if let Some(file) = report {
        std::fs::write(&file, &out).with_context(|| format!("writing {}", file.display()))?;
    }
    if !wrong.is_empty() {
        bail!("above the limit: {}", wrong.join("; "));
    }
    Ok(())
}

/// How many sales the till has recorded.
fn made(data: &Path) -> Result<u32> {
    Ok(text(pos_dev("sales").arg("--dir").arg(data))?.parse()?)
}

/// Two goods as a scanner types them, paid with the exact cash.
fn sell(desk: &Desk, n: u64) -> Result<()> {
    let (one, two) = (code(n), code(n + 2_000));
    // `type` takes everything after it for text unless it is told how many words are its own.
    let scan = ["type", "--delay", "3", "--args", "1"];
    let after = |seconds: &'static str| ["key", "Return", "sleep", seconds];
    desk.act(
        &[
            &scan[..],
            &[&one],
            &after("0.06"),
            &scan,
            &[&two],
            &after("0.12"),
            &["key", "F9", "sleep", "0.15"],
            &after("0.25"),
            &after("0.08"),
        ]
        .concat(),
    )
}

/// The barcode of the shop's product `n`, as `pos-dev` makes them.
fn code(n: u64) -> String {
    let body = format!("479{n:09}");
    let sum: u32 = body
        .bytes()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    format!("{body}{}", (10 - sum % 10) % 10)
}

/// What it holds in memory, with its share of what it has in common with others.
fn memory_mb(id: u32) -> Result<f64> {
    let all = std::fs::read_to_string(format!("/proc/{id}/smaps_rollup"))?;
    let line = all.lines().find(|l| l.starts_with("Pss:")).context("no Pss")?;
    let kb: f64 = line.split_whitespace().nth(1).context("no figure")?.parse()?;
    Ok(kb / 1024.0)
}

fn idle_percent(id: u32, over: Duration) -> Result<f64> {
    let ticks = || -> Result<f64> {
        let stat = std::fs::read_to_string(format!("/proc/{id}/stat"))?;
        // The name before it may hold anything, a bracket too.
        let after = stat.rsplit(')').next().context("no fields")?;
        let field =
            |n: usize| -> Result<f64> { Ok(after.split_whitespace().nth(n).context("short")?.parse()?) };
        Ok(field(11)? + field(12)?)
    };
    let a_second: f64 = text(Command::new("getconf").arg("CLK_TCK"))?.parse()?;
    let before = ticks()?;
    std::thread::sleep(over);
    Ok((ticks()? - before) / a_second / over.as_secs_f64() * 100.0)
}
