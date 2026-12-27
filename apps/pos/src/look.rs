//! Light, dark, or as the system: chosen per device, like the language.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;

/// Tag of each choice, in the order they are offered.
pub const LOOKS: [(&str, Appearance); 3] = [
    ("system", Appearance::System),
    ("light", Appearance::Light),
    ("dark", Appearance::Dark),
];

const KEPT: &str = "appearance";

fn known(tag: Option<&str>) -> (&'static str, Appearance) {
    LOOKS
        .into_iter()
        .find(|(t, _)| Some(*t) == tag)
        .unwrap_or(LOOKS[0])
}

/// The choice kept on this device.
pub fn kept() -> &'static str {
    known(Storage::get_item(KEPT).as_deref()).0
}

pub fn choose(tag: &'static str) {
    set_color_scheme(known(Some(tag)).1);
    if let Err(e) = Storage::set_item(KEPT, tag) {
        log::warn!("the appearance was not kept: {e}");
    }
}

/// Shows what was chosen here before; without a choice, the system's.
pub fn restore() {
    set_color_scheme(known(Storage::get_item(KEPT).as_deref()).1);
}
