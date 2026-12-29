//! What the till depends on: the scanner, the drawer, the printer and the cloud. One pill says how
//! they are together, and what is wrong as soon as something is; behind it each is told apart.

use super::cart::{Ask, Cart, cart};
use crate::till::native::native;
use crate::till::state::Screen;
use crate::till::sync_text;
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::api::device::PrinterStatusDto;

type Part = (ImageAsset, fn() -> String, Tone, String);

/// The scanner hears: nobody types in a field.
fn scanner() -> Part {
    let typing = use_context::<ui::Typing>().is_some_and(ui::Typing::any);
    let down = native().scanner_down.get();
    let (tone, says) = match (down, typing) {
        (Some(name), _) => (Tone::Danger, t!("checkout.scanner_is_not_answering", name = name)),
        (None, true) => (Tone::Neutral, t!("checkout.typing_in_a_field")),
        (None, false) => (Tone::Good, t!("checkout.scanner_ready")),
    };
    (icons::SCAN_BARCODE, || t!("settings.scanner"), tone, says)
}

/// Everything there is, the scanner first.
fn parts(c: Cart) -> Vec<Part> {
    let native = native();
    let mut all = vec![scanner()];
    if let Some(drawer) = c.drawer() {
        let (tone, says) = match drawer.session {
            Some(s) => (
                Tone::Good,
                format!("{} · {}", t!("checkout.drawer_open"), s.number),
            ),
            None if c.needs_drawer() => (Tone::Warning, t!("common.drawer_closed")),
            None => (Tone::Neutral, t!("common.drawer_closed")),
        };
        all.push((icons::INBOX, || t!("common.cash_drawer"), tone, says));
    }
    if let Some(p) = native.printer.get().filter(|p| p.configured) {
        all.push((
            icons::PRINTER,
            || t!("checkout.printer"),
            printer_tone(&p),
            printer_text(&p),
        ));
    }
    let (tone, says) = native.sync.with(|s| match s {
        Some(s) => (sync_text::tone(s), sync_text::indicator(s)),
        None => (Tone::Neutral, t!("common.not_linked_saved_on_this_computer")),
    });
    all.push((icons::CLOUD, || t!("common.cloud"), tone, says));
    if conflicts(c) {
        all.push((
            icons::ARROW_RIGHT_LEFT,
            || t!("sync.sync_conflicts"),
            Tone::Warning,
            t!("checkout.resolve_conflicts"),
        ));
    }
    all
}

/// Something was changed here and on another till, and someone here may settle it.
fn conflicts(c: Cart) -> bool {
    c.till.manages()
        && native()
            .sync
            .with(|s| s.as_ref().is_some_and(|s| s.conflicts > 0))
}

/// The worst of them; the scanner while all is well.
fn overall(c: Cart) -> (Tone, String) {
    let all = parts(c);
    let worst = [Tone::Danger, Tone::Warning]
        .into_iter()
        .find_map(|bad| all.iter().find(|(_, _, tone, _)| *tone == bad));
    worst
        .or(all.first())
        .map(|(_, _, tone, says)| (*tone, says.clone()))
        .unwrap_or_default()
}

pub fn pill() -> impl IntoElement {
    let c = cart();
    let now = computed(move || overall(c));
    ui::pill_button(
        move || now.with(|n| n.0),
        move || now.with(|n| n.1.clone()),
        move || c.ask(Ask::Status),
    )
}

/// Each of them, and what helps when one does not work.
pub fn dialog() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    ui::modal(
        || t!("common.status"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(
                ui::inset()
                    .px_4()
                    .py_2()
                    .role(AccessibilityRole::Group)
                    .label(|| SharedString::from(t!("common.status")))
                    .child(dynamic(move || {
                        Some(
                            view()
                                .children(parts(c).into_iter().map(|(src, name, tone, says)| {
                                    ui::row()
                                        .gap_3()
                                        .py_2()
                                        .min_h(ui::row_height)
                                        .child(ui::mark(src, Tint::Blue, ui::Slot::Small))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .child(ui::strong(name))
                                                .child(ui::toned(tone, says)),
                                        )
                                        .child(ui::dot(move || tone))
                                }))
                                .into_element(),
                        )
                    })),
            )
            .child(when(
                move || conflicts(c),
                move || {
                    ui::button(
                        Kind::Primary,
                        || t!("checkout.resolve_conflicts"),
                        move || {
                            c.close();
                            store.go(Screen::Conflicts);
                        },
                    )
                },
            ))
            .child(ui::icon_button(
                Kind::Secondary,
                icons::LIFE_BUOY,
                || t!("checkout.save_diagnostics"),
                move || store.save_diagnostics(),
            )),
    )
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
