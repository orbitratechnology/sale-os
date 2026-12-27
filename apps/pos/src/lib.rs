//! Sale OS on Native Shell.

// The platform measures in floating point: sizes, times and animation, never money (money is
// integer minor units in `pos-domain`, which keeps the workspace's ban).
#![allow(clippy::disallowed_types)]

pub mod scan;

use nsh_core::prelude::*;

#[native_module("sale-os/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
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
