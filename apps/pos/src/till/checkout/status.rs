//! What the till depends on, always in sight and never in the way: the scanner, the drawer, the
//! printer and the cloud.

use super::cart::cart;
use crate::till::state::{Screen, Till};
use crate::till::sync_text;
use crate::ui::{self, Tone, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::api::device::PrinterStatusDto;
use pos_runtime::api::sync::SyncStatusDto;
use std::time::Duration;

const SYNC: Duration = Duration::from_secs(10);
/// A printer that reports by itself is only asked now and then.
const PRINTER: Duration = Duration::from_secs(15);
const PRINTER_THAT_TELLS: Duration = Duration::from_secs(60);

pub fn status() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    let typing = use_context::<ui::Typing>();
    let ready = computed(move || !typing.is_some_and(ui::Typing::any));
    let printer = signal(None::<PrinterStatusDto>);
    let sync = signal(None::<SyncStatusDto>);
    watch_printer(store, printer);
    spawn(async move {
        loop {
            if let Ok(now) = store
                .ask(|s| async move { api::sync::sync_status(&s).await })
                .await
            {
                sync.set(Some(now));
            }
            timer(SYNC).await;
        }
    });

    view().child(ui::rule()).child(
        ui::row()
            .flex_wrap()
            .gap_x(px(20.0))
            .px_4()
            .min_h(px(32.0))
            .role(AccessibilityRole::Group)
            .label(|| SharedString::from(t!("common.status")))
            .child(item(
                move || if ready.get() { Tone::Good } else { Tone::Neutral },
                move || {
                    if ready.get() {
                        t!("checkout.scanner_ready")
                    } else {
                        t!("checkout.typing_in_a_field")
                    }
                },
            ))
            .child(when(
                move || c.drawer().is_some(),
                move || {
                    let open = move || c.drawer().and_then(|d| d.session);
                    item(
                        move || match open() {
                            Some(_) => Tone::Good,
                            None if c.needs_drawer() => Tone::Warning,
                            None => Tone::Neutral,
                        },
                        move || match open() {
                            Some(s) => format!("{} · {}", t!("checkout.drawer_open"), s.number),
                            None => t!("common.drawer_closed"),
                        },
                    )
                },
            ))
            .child(when(
                move || printer.with(|p| p.as_ref().is_some_and(|p| p.configured)),
                move || {
                    item(
                        move || printer.with(|p| p.as_ref().map_or(Tone::Neutral, printer_tone)),
                        move || printer.with(|p| p.as_ref().map(printer_text).unwrap_or_default()),
                    )
                },
            ))
            .child(item(
                move || sync.with(|s| s.as_ref().map_or(Tone::Neutral, sync_text::tone)),
                move || {
                    sync.with(|s| match s {
                        Some(s) => sync_text::indicator(s),
                        None => t!("common.not_linked_saved_on_this_computer"),
                    })
                },
            ))
            .child(when(
                move || store.manages() && sync.with(|s| s.as_ref().is_some_and(|s| s.conflicts > 0)),
                move || {
                    ui::button(
                        ui::Kind::Ghost,
                        || t!("checkout.resolve_conflicts"),
                        move || store.go(Screen::Conflicts),
                    )
                    .min_h(px(28.0))
                },
            ))
            .child(ui::spacer())
            .child(
                ui::tool_button(
                    icons::LIFE_BUOY,
                    || t!("checkout.save_diagnostics"),
                    move || save_diagnostics(store),
                )
                .min_h(px(28.0)),
            ),
    )
}

/// A dot and a few words; the words carry the meaning, the dot repeats it.
fn item(tone: impl Fn() -> Tone + 'static, says: impl Fn() -> String + 'static) -> impl IntoElement {
    ui::row()
        .gap(px(6.0))
        .child(
            view()
                .size(px(7.0))
                .rounded_full()
                .bg(move || tone().ink())
                .accessibility_elements_hidden(true),
        )
        .child(ui::caption(says).number_of_lines(1))
}

fn printer_tone(p: &PrinterStatusDto) -> Tone {
    match p.state.as_str() {
        "ready" => Tone::Good,
        "warning" => Tone::Warning,
        "offline" => Tone::Danger,
        _ => Tone::Neutral,
    }
}

fn printer_text(p: &PrinterStatusDto) -> String {
    let or = |words: String| p.message.clone().unwrap_or(words);
    match p.state.as_str() {
        "ready" => t!("checkout.printer_ready"),
        "warning" => t!("checkout.printer_state", state = or(t!("checkout.check_it"))),
        "offline" => t!("checkout.printer_state", state = or(t!("common.offline"))),
        _ => t!("checkout.printer_set_up"),
    }
}

/// Asks how the printer is, and hears what it tells by itself.
fn watch_printer(store: Till, printer: Signal<Option<PrinterStatusDto>>) {
    spawn(async move {
        loop {
            if let Ok(now) = store
                .ask(|s| async move { api::device::printer_status(&s).await })
                .await
            {
                printer.set(Some(now));
            }
            let tells = printer.with_untracked(|p| p.as_ref().is_some_and(|p| p.push));
            timer(if tells { PRINTER_THAT_TELLS } else { PRINTER }).await;
        }
    });
    if let Some(mut events) = store.with_services(pos_runtime::AppServices::printer_events) {
        spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match events.recv().await {
                    Ok(now) => printer.set(Some(now)),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }
}

/// A file for support: the till's state and logs, without business records or secrets.
fn save_diagnostics(store: Till) {
    store.start(async move {
        match store
            .ask(|s| async move { api::diagnostics::diagnostics_export(&s).await })
            .await
        {
            Ok(Some(file)) => store
                .notices
                .done(t!("checkout.diagnostics_saved_to_path", path = file.path)),
            Ok(None) => {}
            Err(e) => store.report(&e),
        }
    });
}
