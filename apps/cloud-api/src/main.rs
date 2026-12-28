//! The cloud on this computer, for development: the same API as `apps/cloud-worker` serves,
//! on ordinary SQLite files. `cargo run -p cloud-api --features local`.

use anyhow::Context;
use cloud_api::local::Cloud;
use cloud_api::sync::Appliers;
use cloud_api::{Config, web};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

const USAGE: &str = "usage: cloud-api

A development server. The cloud itself runs on Cloudflare (docs/runbooks/cloud.md).

Environment: POS_JWT_SIGNING_KEY (required; 32 bytes, base64), POS_BIND_ADDR (127.0.0.1:8787),
POS_DATA_DIR (in memory without one), POS_WEB_DIR, POS_DEBUG_ROUTES, POS_MIN_APP_VERSION,
POS_LATEST_APP_VERSION, POS_UPDATE_URL, POS_DELETION_GRACE_DAYS, POS_BACKUP_LIMIT_MB,
POS_JWT_ISSUER, POS_ARGON2_MEMORY_KIB, POS_ARGON2_PASSES";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().len() > 1 {
        println!("{USAGE}");
        return Ok(());
    }
    // JSON lines on stderr with secret redaction.
    let _log = pos_observability::init(&pos_observability::LogConfig::stderr_only("info"))?;
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let config = Config::from_lookup(get)?;
    let addr: SocketAddr = get("POS_BIND_ADDR")
        .unwrap_or_else(|| "127.0.0.1:8787".to_owned())
        .parse()
        .context("POS_BIND_ADDR")?;
    let files = get("POS_DATA_DIR").map(PathBuf::from);
    if let Some(dir) = &files {
        std::fs::create_dir_all(dir).with_context(|| format!("POS_DATA_DIR: {}", dir.display()))?;
    }
    let mut cloud = Cloud::with(config, Appliers::standard(), files)?;
    if let Some(dir) = get("POS_WEB_DIR").map(PathBuf::from) {
        web::check(&dir)?;
        cloud = cloud.with_site(dir);
    }
    let waking = cloud.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(60));
        loop {
            every.tick().await;
            if let Err(e) = waking.wake_due().await {
                tracing::error!(error = %e, "a business could not be woken");
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, version = env!("CARGO_PKG_VERSION"), "cloud-api listening");
    axum::serve(
        listener,
        cloud.router().into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
