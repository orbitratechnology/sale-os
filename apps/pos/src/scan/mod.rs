//! Barcode input: keyboard-wedge scanners here, serial and USB scanners through `pos-runtime`,
//! the camera on phones.

pub mod detector;
pub mod field;
#[cfg(not(target_arch = "wasm32"))]
pub mod wedge;

use nsh_core::time::{self, Instant};
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static TYPES: Cell<Option<Instant>> = const { Cell::new(None) };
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
