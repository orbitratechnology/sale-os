//! `pos-dev`: reset or seed a till database (E00-T04), read a full data export (E19-T04). Run it
//! through xtask:
//!
//! ```text
//! cargo xtask db-reset [--dir DIR] --yes
//! cargo xtask seed --profile demo20|month|shop5k|bench50k [--seed N] [--dir DIR] [--yes]
//! cargo run -p pos-devtools --bin pos-dev -- sales [--dir DIR]   how many there are
//! cargo xtask export check|sqlite|rows EXPORT.zip [OUT.db|TABLE]   (POS_EXPORT_PASSWORD: of a locked one)
//! ```
//!
//! `DIR` defaults to the desktop app's own data folder on this computer. Close the app first.
//! Deleting an existing database always needs `--yes`.

use anyhow::{Result, bail};
use pos_devtools::export::Export;
use pos_devtools::{Profile, STAFF, app_data_dir, count_sales, database_exists, delete, reset, seed};
use std::path::{Path, PathBuf};

struct Args {
    command: String,
    dir: Option<PathBuf>,
    profile: Option<String>,
    seed: u64,
    yes: bool,
}

fn args() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let mut a = Args {
        command: it.next().unwrap_or_default(),
        dir: None,
        profile: None,
        seed: 1,
        yes: false,
    };
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| anyhow::anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "--dir" => a.dir = Some(PathBuf::from(value()?)),
            "--profile" => a.profile = Some(value()?),
            "--seed" => a.seed = value()?.parse()?,
            "--yes" => a.yes = true,
            other => bail!("unknown argument {other}"),
        }
    }
    Ok(a)
}

#[tokio::main]
async fn main() -> Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words.first().is_some_and(|w| w == "export") {
        return export(&words[1..]).await;
    }
    let a = args()?;
    let dir = match a.dir {
        Some(d) => d,
        None => app_data_dir()?,
    };
    if a.command == "sales" {
        println!("{}", count_sales(&dir).await?);
        return Ok(());
    }
    let exists = database_exists(&dir);
    if exists && !a.yes {
        bail!(
            "{} already has a till database. Close the app, then run again with --yes to delete it \
             (its backups folder is kept).",
            dir.display()
        );
    }
    match a.command.as_str() {
        "reset" => {
            let path = reset(&dir).await?;
            println!(
                "empty database at {} (the app opens the setup wizard)",
                path.display()
            );
        }
        "seed" => {
            let Some(profile) = a.profile else {
                bail!("seed needs --profile demo20|month|shop5k|bench50k");
            };
            let profile = Profile::parse(&profile)?;
            if exists {
                delete(&dir)?;
            }
            let s = seed(&dir, profile, a.seed).await?;
            println!(
                "seeded {} ({profile:?}, seed {}): {} products, {} variants, {} barcodes, {} sales in {:.1} s",
                dir.display(),
                a.seed,
                s.products,
                s.variants,
                s.barcodes,
                s.sales,
                s.elapsed.as_secs_f64()
            );
            println!("sign in as:");
            for (name, role, pin) in STAFF {
                println!("  {name:<8} {role:?}, PIN {pin}");
            }
        }
        other => {
            bail!("usage: pos-dev reset|seed [--dir DIR] [--profile P] [--seed N] [--yes] (got {other:?})")
        }
    }
    Ok(())
}

async fn export(args: &[String]) -> Result<()> {
    let password = std::env::var("POS_EXPORT_PASSWORD").ok();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["check", zip] => {
            let e = Export::open(Path::new(zip), password.as_deref())?;
            println!(
                "whole: {} tables, {} rows, schema {}, app {}",
                e.manifest.tables.len(),
                e.row_count(),
                e.manifest.schema_version,
                e.manifest.app_version
            );
        }
        ["sqlite", zip, out] => {
            let e = Export::open(Path::new(zip), password.as_deref())?;
            e.to_sqlite(Path::new(out)).await?;
            println!("wrote {out}: {} tables", e.manifest.tables.len());
        }
        ["rows", zip, table] => {
            for line in Export::open(Path::new(zip), password.as_deref())?.json_lines(table)? {
                println!("{line}");
            }
        }
        _ => bail!("usage: cargo xtask export check|sqlite|rows EXPORT.zip [OUT.db|TABLE]"),
    }
    Ok(())
}
