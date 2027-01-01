//! Sale OS on Native Shell.

// The platform measures in floating point: sizes, times and animation, never money (money is
// integer minor units in `pos-domain`, which keeps the workspace's ban).
#![allow(clippy::disallowed_types)]

pub mod brand;
mod chart;
pub mod clock;
pub mod look;
mod marks;
pub mod money;
pub mod notices;
pub mod office;
// The web has nobody to ask for a country.
#[cfg(not(target_arch = "wasm32"))]
mod places;
pub mod scan;
pub mod text;
#[cfg(not(target_arch = "wasm32"))]
pub mod till;
pub mod ui;
mod words;

use nsh_core::prelude::*;

#[native_module("sale-os/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>().assets(assets!());
}

#[cfg(not(target_arch = "wasm32"))]
#[component]
pub fn App() -> impl IntoElement {
    till::till_window()
}

/// A browser has no database, printers or scanners for a till; it gets the owner's back office.
#[cfg(target_arch = "wasm32")]
#[component]
pub fn App() -> impl IntoElement {
    office::office()
}

/// The root with what the build needs beside the code: the theme, the fonts and the languages.
/// `nsh` adds them from `nsh.json`; a plain `cargo run` and the tests get them here.
pub fn dress(root: nsh_core::element::Root) -> nsh_core::element::Root {
    let root = root
        .font(&include_bytes!("../assets/fonts/Figtree-Regular.ttf")[..])
        .font(&include_bytes!("../assets/fonts/Figtree-Medium.ttf")[..])
        .font(&include_bytes!("../assets/fonts/Figtree-SemiBold.ttf")[..])
        .font(&include_bytes!("../assets/fonts/Figtree-Bold.ttf")[..])
        .font(&include_bytes!("../assets/fonts/NotoSansSinhala-Regular.ttf")[..])
        .font(&include_bytes!("../assets/fonts/NotoSansTamil-Regular.ttf")[..])
        .translations(text::translations());
    match nsh_base::tokens_of(Some(include_str!("../theme.json"))) {
        Ok(tokens) => root.tokens(tokens),
        Err(e) => {
            let _ = e;
            log::error!("the colours could not be read");
            root
        }
    }
}
