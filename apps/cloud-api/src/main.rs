//! `cloud-api [serve|migrate]` — see `docs/backlog/tasks/stage-0-foundations.md` (E16-T01).

use anyhow::Context;
use cloud_api::{AppState, Config, router};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // JSON lines on stderr with secret redaction (E16-T08 adds metrics and error reporting).
    let _log = pos_observability::init(&pos_observability::LogConfig::stderr_only("info"))?;

    let config = Config::from_env()?;
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".to_owned());
    match command.as_str() {
        "serve" => serve(config).await,
        "migrate" => {
            let url = config
                .database_url
                .as_deref()
                .context("DATABASE_URL is required for migrate")?;
            let pool = pos_cloud_db::connect_lazy(url)?;
            pos_cloud_db::migrate(&pool)
                .await
                .context("applying migrations")?;
            tracing::info!("migrations applied");
            Ok(())
        }
        "--help" | "-h" | "help" => {
            println!(
                "usage: cloud-api [serve|migrate]\n\nEnvironment: POS_BIND_ADDR, DATABASE_URL, POS_DEBUG_ROUTES, POS_MIN_APP_VERSION, POS_LATEST_APP_VERSION, POS_UPDATE_URL, POS_DELETION_GRACE_DAYS, POS_JWT_SIGNING_KEY, POS_JWT_ISSUER, POS_ARGON2_MEMORY_KIB, POS_ARGON2_PASSES, POS_TRUST_PROXY, POS_WEB_DIR"
            );
            Ok(())
        }
        other => anyhow::bail!("unknown command {other:?}; expected serve or migrate"),
    }
}

async fn serve(config: Config) -> anyhow::Result<()> {
    let db = config
        .database_url
        .as_deref()
        .map(pos_cloud_db::connect_lazy)
        .transpose()?;
    if config.debug_routes {
        tracing::warn!("debug routes are enabled; never enable POS_DEBUG_ROUTES in production");
    }
    if config.jwt_signing_key.is_none() {
        anyhow::ensure!(
            config.debug_routes,
            "POS_JWT_SIGNING_KEY is required (32 bytes, base64, from the platform secret store)"
        );
        tracing::warn!("no POS_JWT_SIGNING_KEY: using a random key; tokens end at restart");
    }
    // E19-T10: remove businesses whose deletion grace period has ended, hourly.
    if let Some(pool) = db.clone() {
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                every.tick().await;
                match pos_cloud_db::retention::purge_due(&pool, chrono::Utc::now()).await {
                    Ok(ids) => {
                        for id in ids {
                            tracing::warn!(business_id = %id, "cloud business deleted: its grace period ended");
                        }
                    }
                    Err(e) => tracing::error!(error = %e, "deleting due businesses failed"),
                }
            }
        });
    }
    if let Some(dir) = &config.web_dir {
        anyhow::ensure!(
            dir.join("index.html").is_file(),
            "POS_WEB_DIR: no index.html in {}",
            dir.display()
        );
    }
    let addr = config.bind_addr;
    let app = router(AppState::new(config, db));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, version = env!("CARGO_PKG_VERSION"), "cloud-api listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("shutting down");
    })
    .await?;
    Ok(())
}
