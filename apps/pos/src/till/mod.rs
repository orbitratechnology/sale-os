//! The till: everything on a desktop, a tablet and a phone. (The web has the back office.)

#[cfg(target_os = "android")]
mod android;
pub mod approval;
mod audit;
mod bridge;
mod camera;
mod cash;
mod catalog;
pub mod checkout;
mod conflicts;
mod drives;
pub mod errors;
mod finder;
#[cfg(target_os = "ios")]
mod ios;
mod join;
mod marks;
pub mod native;
mod photos;
mod qr;
pub mod receipts;
mod record;
mod records;
mod reports;
mod returns;
mod sales;
pub mod screens;
mod settings;
pub mod shell;
pub mod start;
pub mod state;
mod stock;
pub mod sync_text;
mod words;

use crate::{money, notices};
use bridge::Bridge;
use nsh_core::element::desktop::on_app_quit;
use nsh_core::prelude::*;
use pos_observability::{LogConfig, LogGuard};
use pos_runtime::AppServices;
use state::Services;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Starts the runtime beside the window, so the window is there at once.
#[component]
pub fn TillWindow() -> impl IntoElement {
    let services = signal(None::<Services>);
    crate::text::restore();
    crate::look::restore();

    let (bridge, requests) = Bridge::new();
    let dir = data_dir().unwrap_or_else(|| PathBuf::from("."));
    let begin = move || {
        // Everything on screen, and what it holds of the services, goes first.
        services.set(None);
        let (dir, bridge, desktop) = (dir.clone(), bridge.clone(), os().is_desktop());
        spawn(async move {
            match background(start(dir, bridge, desktop)).await {
                Ok(s) => services.set(Some(Services(Arc::new(s)))),
                Err(e) => tracing::error!("Sale OS could not start: {e}"),
            }
        });
    };
    begin();
    spawn(bridge::serve(requests, begin));
    // E19-T03: a backup each time the app closes normally. The shop writes it before it quits; this
    // is for ways of closing that do not ask it first, and does nothing when it is there.
    on_app_quit(move || {
        let running = services.get_untracked();
        async move {
            if let Some(Services(s)) = running {
                let _ = background(async move { s.shutdown_backup().await }).await;
            }
        }
    });

    let content = move || {
        view().flex_1().child(dynamic(move || {
            Some(match services.get() {
                Some(s) => untracked(|| shell::shop(s)),
                None => crate::ui::loading(),
            })
        }))
    };
    // A desktop app declares its window; elsewhere its view is the screen.
    if os().is_desktop() {
        nsh_core::element::desktop::window()
            .id("main")
            .title("Sale OS")
            .content(content)
            .into_element()
    } else {
        content().into_element()
    }
}

async fn start(dir: PathBuf, bridge: Bridge, desktop: bool) -> AppServices {
    let log = if desktop { logs(&dir) } else { None };
    if !desktop {
        // The till can start again inside the app there, and the log opens once.
        static LOG: std::sync::OnceLock<Option<LogGuard>> = std::sync::OnceLock::new();
        LOG.get_or_init(|| logs(&dir));
    }
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Sale OS starting");
    let restart = bridge.clone();
    let services = AppServices::start(&dir, log)
        .await
        .with_ui_version(Some("nsh 0.11".to_owned()))
        .with_file_dialog(Arc::new(bridge))
        .with_restart(Arc::new(move || restart.restart()));
    #[cfg(target_os = "android")]
    {
        services.set_usb(Arc::new(android::usb::AndroidUsb::default()));
        services.set_phone_folder(Arc::new(android::folder::AndroidFolder));
    }
    #[cfg(target_os = "ios")]
    services.set_phone_folder(Arc::new(ios::IosFolder));
    services
}

fn logs(dir: &Path) -> Option<LogGuard> {
    // JSON lines without secrets, 7 daily files in <app data>/logs (E01-T04).
    pos_observability::init(&LogConfig {
        dir: Some(dir.join("logs")),
        file_prefix: "sale-os".into(),
        retention_days: 7,
        stderr: cfg!(debug_assertions),
        default_filter: "info".into(),
    })
    .map_err(|e| tracing::error!("no log file: {e}"))
    .ok()
}
