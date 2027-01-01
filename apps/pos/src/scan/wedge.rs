//! Catches keyboard-wedge scans while no text field has the keyboard (ADR-022).

use super::detector::{Config, Detector, Diagnostic, GS, Key, Scan, Suffix, Verdict};
use nsh_core::keymap::Keystroke;
use nsh_core::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// A view that hears a scanner's keys from anything inside it that has the keyboard.
///
/// A listener cannot veto a key in NSH, so what must not happen is decided beforehand: from a
/// scan's first character until it ends, Enter, Tab and Space belong to this view, and the
/// scanner's suffix can neither press a focused button nor move the focus. A scanner that is done
/// before that is in place presses the button; the button then asks [`super::is_typing`].
///
/// `in_field` is true while a text field has the keyboard: what is typed there is never a scan.
pub fn scan_area(
    config: impl Fn() -> Config + 'static,
    in_field: impl Fn() -> bool + 'static,
    on_scan: impl Fn(Scan) + 'static,
    on_diagnostic: impl Fn(Diagnostic) + 'static,
) -> View {
    let detector = stored(Detector::new(untracked(&config)));
    effect(move || {
        let next = config();
        detector.with(|d| {
            if *d.config() != next {
                *d = Detector::new(next);
            }
        });
    });
    // While a burst is running; ends by itself, or a person's stray letter would leave Enter
    // captured.
    let pending = signal(false);
    let on_scan = stored(Box::new(on_scan) as Box<dyn Fn(Scan)>);
    let silence = stored(None);

    view()
        .focusable(true)
        .on_focus(super::home_has_it)
        .capture_keys(move || {
            if pending.get() {
                terminators()
            } else {
                KeyCapture::None
            }
        })
        .on_key_down(move |e: &KeyEvent| {
            if untracked(&in_field) {
                detector.with(Detector::clear);
                pending.set(false);
                return;
            }
            let Some(key) = classify(e, detector.with(|d| d.pending())) else {
                return;
            };
            let at = millis(e.timestamp);
            let (verdict, found) = detector.with(|d| d.key(key, at));
            pending.set(verdict == Verdict::Buffered);
            if detector.with(|d| d.rushes()) || matches!(verdict, Verdict::Scan | Verdict::Dropped) {
                super::types_now();
            }
            if let Some(d) = found.diagnostic {
                on_diagnostic(d);
            }
            if let Some(s) = found.scan {
                on_scan.with(|f| f(s));
            }
            if verdict == Verdict::Buffered {
                let config = detector.with(|d| *d.config());
                let wait = config.idle_timeout_ms;
                silence.with(|s| {
                    *s = Some(set_timeout(
                        Duration::from_millis(wait.unsigned_abs()),
                        move || {
                            pending.set(false);
                            if config.suffix == Suffix::None {
                                let found = detector.with(|d| d.idle(at + wait));
                                if let Some(s) = found.scan {
                                    on_scan.with(|f| f(s));
                                }
                            }
                        },
                    ));
                });
            }
        })
}

/// Whether a pressed button takes the keyboard is up to the system: on some, the press leaves it
/// with nobody, and the next scan would be lost without a word. Then it comes back to `home`, a
/// [`scan_area`]. What is inside counts, menus and dialogs too; what opens meanwhile and takes the
/// keyboard, keeps it.
pub fn keep_keyboard(home: ElementRef, paused: impl Fn() -> bool + 'static) {
    let nobody = Rc::new(Cell::new(false));
    let held = nobody.clone();
    let paused = Rc::new(paused);
    home.on_focus_in(move || held.set(false));
    home.on_focus_out(move || {
        nobody.set(true);
        let (nobody, paused) = (nobody.clone(), paused.clone());
        spawn(async move {
            next_frame().await;
            // What comes in place of the one that had it takes it as it appears, and says so a frame
            // later.
            next_frame().await;
            if nobody.get() && !untracked(|| paused()) {
                super::take_keyboard(home);
            }
        });
    });
}

fn terminators() -> KeyCapture {
    KeyCapture::keys(
        ["enter", "tab", "space"]
            .iter()
            .filter_map(|k| Keystroke::parse_with(k, false).ok()),
    )
}

/// The platform's key time. Whole milliseconds are far finer than a scanner's rhythm.
#[allow(clippy::cast_possible_truncation)]
fn millis(timestamp: f64) -> i64 {
    timestamp as i64
}

/// `None`: a command, not input (a shortcut, or + and − on the number pad, which change the
/// quantity: wedge scanners send main-row keys).
fn classify(e: &KeyEvent, pending: bool) -> Option<Key> {
    if e.is_composing || e.repeat || matches!(e.code.as_ref(), "NumpadAdd" | "NumpadSubtract") {
        return None;
    }
    let m = &e.modifiers;
    if m.ctrl && !m.alt && !m.cmd && matches!(e.key.as_ref(), "]" | "\u{1d}") {
        // A separator only inside a burst: a lone Ctrl+] stays a shortcut.
        return pending.then_some(Key::Char(GS));
    }
    if m.cmd || (!m.alt_graph && (m.ctrl || m.alt)) {
        return None;
    }
    Some(match e.key.as_ref() {
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Shift" | "CapsLock" | "AltGraph" => Key::Modifier,
        k => {
            let mut chars = k.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Char(c),
                _ => Key::Other,
            }
        }
    })
}
