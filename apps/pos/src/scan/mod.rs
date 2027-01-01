//! Barcode input: keyboard-wedge scanners here, serial and USB scanners through `pos-runtime`,
//! the camera on phones.

pub mod detector;
pub mod field;
#[cfg(not(target_arch = "wasm32"))]
pub mod wedge;

use nsh_core::element::ElementRef;
use nsh_core::time::{self, Instant};
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static TYPES: Cell<Option<Instant>> = const { Cell::new(None) };
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static CROSSED: Cell<Option<ElementRef>> = const { Cell::new(None) };
}

/// Longer than any system takes to hand the keyboard over, a busy one too.
const HAND_OVER: Duration = Duration::from_secs(3);

fn asked() -> bool {
    ASKED
        .get()
        .is_some_and(|at| time::now().saturating_duration_since(at) < HAND_OVER)
}

/// Gives the keyboard to `home`, which hears scans.
///
/// The system does it a moment later. Somebody who goes into a field in that moment would lose it again,
/// and what they type: on a slow computer that happens. [`field_has_it`] and [`home_has_it`] tell, and
/// the field gets it back.
pub fn take_keyboard(home: ElementRef) {
    ASKED.set(Some(time::now()));
    CROSSED.set(None);
    home.focus();
}

/// A field has got the keyboard.
pub fn field_has_it(field: ElementRef) {
    if asked() {
        CROSSED.set(Some(field));
    }
}

/// What hears scans has got the keyboard.
pub fn home_has_it() {
    let crossed = CROSSED.take().filter(|_| asked());
    ASKED.set(None);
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
