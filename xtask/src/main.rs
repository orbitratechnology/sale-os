//! Repository automation. Run as `cargo xtask <command>`.
//!
//! - `check-deps`            enforce the crate dependency rules (docs/backlog/02 §3)
//! - `gen-schemas [--check]`  regenerate (or verify) sync event JSON Schemas (E17-T01)
//! - `schema-compat`         fail on a breaking schema change without a new schemaVersion
//! - `schema-release`        record the current schemas as released (when an app version ships)
//! - `trace`                 verify every PRD P0 requirement is traced to a task
//! - `crash-harness [--kills N] [--report FILE]`  kill-and-verify durability campaign (E02-T04)
//! - `acceptance [--report DIR] [--only AT-01,..] [--kills N]`  the MVP acceptance suite (E19-T12)
//! - `db-reset [--dir DIR] [--yes]`  delete the till database and create an empty one (E00-T04)
//! - `seed --profile demo20|month|shop5k|bench50k [--seed N] [--dir DIR] [--yes]`  a new database with a
//!   deterministic catalogue, written through the application services (E00-T04)
//! - `window-smoke [SHOT.png]`  opens the till's real window on a virtual screen (Linux)
//! - `footprint [--sales N] [--report FILE]`  start time, memory and idle processor use of the real
//!   till over a day of sales (Linux; `cargo build --release -p pos-app` first)
//! - `export check|sqlite|rows EXPORT.zip [OUT.db|TABLE]`  read a full data export (E19-T04)

mod acceptance;
mod deps;
mod footprint;
mod trace;
mod window;

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    match args.first().map(String::as_str) {
        Some("check-deps") => deps::run(&root()),
        Some("gen-schemas") => gen_schemas(check),
        Some("schema-compat") => event_schemas("check").and_then(|()| event_schemas("compat")),
        Some("schema-release") => event_schemas("release"),
        Some("trace") => trace::run(&root()),
        Some("crash-harness") => crash_harness(&args[1..]),
        Some("acceptance") => acceptance::run(&root(), &args[1..]),
        Some("db-reset") => dev_tool("reset", &args[1..]),
        Some("seed") => dev_tool("seed", &args[1..]),
        Some("window-smoke") => window::run(&root(), args.get(1)),
        Some("footprint") => footprint::run(&root(), &args[1..]),
        Some("export") => dev_tool("export", &args[1..]),
        _ => {
            eprintln!(
                "usage: cargo xtask <check-deps | gen-schemas [--check] | schema-compat | schema-release | trace | crash-harness | acceptance | db-reset | seed | export | window-smoke | footprint>"
            );
            std::process::exit(2);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace root")
        .to_path_buf()
}

/// Runs `pos-dev` (crates/pos-devtools) in release mode: bench50k writes 50,000 variants.
fn dev_tool(command: &str, args: &[String]) -> Result<()> {
    let status = pos_dev(command).args(args).status().context("running pos-dev")?;
    if !status.success() {
        bail!("pos-dev {command} failed (see above)");
    }
    Ok(())
}

fn pos_dev(command: &str) -> Command {
    let mut tool = Command::new(env!("CARGO"));
    tool.args(["run", "--manifest-path"])
        // Files named on the command line are the caller's: stay in their folder.
        .arg(root().join("Cargo.toml"))
        .args([
            "--quiet",
            "--release",
            "-p",
            "pos-devtools",
            "--bin",
            "pos-dev",
            "--",
            command,
        ]);
    tool
}

/// Builds the harness in release mode (realistic timing) and runs it.
fn crash_harness(args: &[String]) -> Result<()> {
    let status = Command::new(env!("CARGO"))
        .current_dir(root())
        .args([
            "run",
            "--quiet",
            "--release",
            "-p",
            "pos-local-db",
            "--bin",
            "crash-harness",
            "--",
            "run",
        ])
        .args(if args.is_empty() {
            vec!["--kills".to_owned(), "100".to_owned()]
        } else {
            args.to_vec()
        })
        .status()
        .context("running crash-harness")?;
    if !status.success() {
        bail!("crash harness found a violation (see output above)");
    }
    Ok(())
}

fn gen_schemas(check: bool) -> Result<()> {
    event_schemas(if check { "check" } else { "write" })
}

/// Runs `pos-sync`'s `event-schemas` tool (write, check, compat or release).
fn event_schemas(cmd: &str) -> Result<()> {
    let status = Command::new(env!("CARGO"))
        .current_dir(root())
        .args([
            "run",
            "--quiet",
            "-p",
            "pos-sync",
            "--bin",
            "event-schemas",
            "--",
            cmd,
        ])
        .status()
        .context("running event-schemas")?;
    if !status.success() {
        bail!("event-schemas {cmd} failed");
    }
    Ok(())
}
