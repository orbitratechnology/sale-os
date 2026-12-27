//! Sale OS on Native Shell.

// The platform measures in floating point: sizes, times and animation, never money (money is
// integer minor units in `pos-domain`, which keeps the workspace's ban).
#![allow(clippy::disallowed_types)]

pub mod scan;
pub mod text;
pub mod ui;

use nsh_core::prelude::*;

#[native_module("sale-os/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>().assets(assets!());
}

#[component]
pub fn App() -> impl IntoElement {
    let codes = signal(Vec::<String>::new());
    let presses = signal(0_u32);
    let root = element_ref();
    nsh_core::element::desktop::window().id("main").content(move || {
        effect(move || root.focus());
        scan::wedge::scan_area(
            Default::default,
            || false,
            move |s| codes.update(|c| c.push(s.raw)),
            |_| (),
        )
        .element_ref(&root)
        .flex_1()
        .bg(move || nsh_base::theme().background)
        .child(text(move || format!("Scans: {}", codes.get().join(" "))))
        .child(text(move || format!("Presses: {}", presses.get())))
        .child(
            nsh_base::button()
                .on_press(move || presses.update(|p| *p += 1))
                .child(text("Pay")),
        )
    })
}

/// The root with what the build needs beside the code: the theme, the fonts and the languages.
/// `nsh` adds them from `nsh.json`; a plain `cargo run` and the tests get them here.
pub fn dress(root: nsh_core::element::Root) -> nsh_core::element::Root {
    let root = root
        .font(&include_bytes!("../assets/fonts/NotoSansSinhala-Regular.ttf")[..])
        .font(&include_bytes!("../assets/fonts/NotoSansTamil-Regular.ttf")[..])
        .translations(text::translations());
    match nsh_base::tokens_of(Some(include_str!("../theme.json"))) {
        Ok(tokens) => root.tokens(tokens),
        Err(e) => {
            log::error!("theme.json: {e}");
            root
        }
    }
}
