//! Barcode input: keyboard-wedge scanners here, serial and USB scanners through `pos-runtime`,
//! the camera on phones.

pub mod detector;
pub mod field;
#[cfg(not(target_arch = "wasm32"))]
pub mod wedge;

use nsh_core::NodeId;
use nsh_core::prelude::*;
use nsh_core::time::{self, Instant};
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static TYPES: Cell<Option<Instant>> = const { Cell::new(None) };
    /// When the till asked for the keyboard.
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The field that got the keyboard since.
    static CROSSED: Cell<Option<ElementRef>> = const { Cell::new(None) };
    /// The field that had it then, when it is to be taken from that one.
    static BEFORE: Cell<Option<NodeId>> = const { Cell::new(None) };
    /// The field that got it last, until the till has it.
    static LAST: Cell<Option<ElementRef>> = const { Cell::new(None) };
}

/// Longer than any system takes to hand the keyboard over, a busy one too.
const HAND_OVER: Duration = Duration::from_secs(3);

fn asked() -> bool {
    ASKED
        .get()
        .is_some_and(|at| time::now().saturating_duration_since(at) < HAND_OVER)
}

fn ask(before: Option<NodeId>) {
    ASKED.set(Some(time::now()));
    CROSSED.set(None);
    BEFORE.set(before);
}

/// Gives the keyboard to `home`, which hears scans.
///
/// The system does it a moment later. Somebody who goes into a field in that moment would lose it again,
/// and what they type: on a slow computer that happens. [`field_has_it`] and [`home_has_it`] tell, and
/// the field gets it back.
pub fn take_keyboard(home: ElementRef) {
    ask(None);
    home.focus();
}

/// As [`take_keyboard`], once what has just changed is on screen. The keyboard is taken from the field
/// that has it now; one that gets it meanwhile, such as in a dialog that opened, keeps it.
pub fn take_keyboard_soon(home: ElementRef) {
    ask(LAST.get().and_then(|field| field.node()));
    spawn(async move {
        next_frame().await;
        if CROSSED.take().is_some() {
            ASKED.set(None);
        } else {
            home.focus();
        }
    });
}

/// A field has got the keyboard.
pub fn field_has_it(field: ElementRef) {
    let node = field.node();
    if node.is_none() {
        return;
    }
    LAST.set(Some(field));
    if asked() && node != BEFORE.get() {
        CROSSED.set(Some(field));
    }
}

/// What hears scans has got the keyboard.
pub fn home_has_it() {
    let crossed = CROSSED.take().filter(|_| asked());
    ASKED.set(None);
    LAST.set(None);
    if let Some(field) = crossed {
        field.focus();
    }
}

/// No person presses a key this soon after a scanner's.
const HANDS_OFF: Duration = Duration::from_millis(100);

/// A scanner is typing: a burst too fast for a person has just come.
pub fn types_now() {
    TYPES.set(Some(time::now()));
}

/// A key pressed now is the scanner's, such as the Enter it ends a code with. A button that has
/// the keyboard is pressed by it before the till can say otherwise.
pub fn is_typing() -> bool {
    TYPES
        .get()
        .is_some_and(|at| time::now().saturating_duration_since(at) < HANDS_OFF)
}
