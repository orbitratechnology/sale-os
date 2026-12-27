//! The window around the screens: its title bar, the sidebar and the palette.
#![allow(clippy::disallowed_types)] // Layout is measured in floating point.
mod support;

use nsh_core::desktop::WindowEvent;
use nsh_core::platform::Os;
use nsh_core::prelude::{Bounds, Edges, Points, Size, px};
use nsh_core::{EventKind, EventPayload, ViewKind};
use nsh_testing::MemoryStorage;
use std::collections::HashMap;
use std::time::Duration;
use support::{At, TestTill};

/// A window whose system buttons stand over its corner.
fn with_buttons(os: Os, buttons: Edges<Points>, width: f32) -> TestTill {
    let mut till = TestTill::stocked_with(At::Till, move |config| {
        config.environment.os = os;
        config.viewport = Size {
            width: px(width),
            height: px(768.0),
        };
    });
    // As the platform tells a window that draws its own title bar.
    let window = till.app.screen().layout_nodes()[0].id;
    let area = EventPayload::Window(Box::new(WindowEvent::TitleBar(buttons)));
    till.app
        .engine()
        .control()
        .dispatch_event(window, EventKind::Window, area);
    till.settle();
    till
}

fn overlap(a: Bounds<Points>, b: Bounds<Points>) -> Bounds<Points> {
    let left = a.origin.x.0.max(b.origin.x.0);
    let top = a.origin.y.0.max(b.origin.y.0);
    let right = (a.origin.x.0 + a.size.width.0).min(b.origin.x.0 + b.size.width.0);
    let bottom = (a.origin.y.0 + a.size.height.0).min(b.origin.y.0 + b.size.height.0);
    let mut c = Bounds::default();
    c.origin.x = px(left);
    c.origin.y = px(top);
    c.size.width = px((right - left).max(0.0));
    c.size.height = px((bottom - top).max(0.0));
    c
}

/// Texts and icons that the window's buttons cover.
fn covered(till: &TestTill, buttons: Bounds<Points>) -> Vec<String> {
    let nodes = till.app.screen().layout_nodes();
    let mut seen: HashMap<_, Bounds<Points>> = HashMap::new();
    let mut under = Vec::new();
    for n in &nodes {
        let clip = seen.get(&n.parent).copied();
        let shown = clip.map_or(n.bounds, |c| overlap(n.bounds, c));
        let clips = n.clips || n.scroll.is_some();
        seen.insert(n.id, if clips { shown } else { clip.unwrap_or(full()) });
        let mark = n.text.is_some() || n.kind == ViewKind::Image;
        let hit = overlap(shown, buttons);
        if mark && !n.hidden && hit.size.width.0 > 0.5 && hit.size.height.0 > 0.5 {
            let says = n.text.as_ref().map(|t| t.text.text.to_string());
            let (at, size) = (n.bounds.origin, n.bounds.size);
            under.push(format!(
                "{says:?} at {},{} {}×{}",
                at.x.0, at.y.0, size.width.0, size.height.0
            ));
        }
    }
    under
}

fn full() -> Bounds<Points> {
    let mut all = Bounds::default();
    all.size.width = px(1.0e6);
    all.size.height = px(1.0e6);
    all
}

#[test]
fn nothing_stands_under_the_windows_own_buttons() {
    let windows = Edges {
        top: px(32.0),
        right: px(138.0),
        ..Edges::default()
    };
    let mac = Edges {
        top: px(28.0),
        left: px(78.0),
        ..Edges::default()
    };
    for (os, buttons) in [(Os::Windows, windows), (Os::MacOs, mac)] {
        for width in [1366.0, 900.0, 600.0] {
            let mut till = with_buttons(os, buttons, width);
            let mut place = Bounds::default();
            place.size.height = buttons.top;
            if buttons.left.0 > 0.0 {
                place.size.width = buttons.left;
            } else {
                place.size.width = buttons.right;
                place.origin.x = px(width - buttons.right.0);
            }
            let look = |till: &TestTill, what: &str| {
                let under = covered(till, place);
                assert!(under.is_empty(), "{os:?}, {width} wide, {what}: {under:#?}");
            };
            till.see("Scan the first item");
            look(&till, "till");
            // Not a scan: the headless platform gives a view its keys only on Linux.
            till.keys(&["f2"]);
            till.typed("tea");
            till.see("None in stock");
            till.settle();
            till.keys(&["enter"]);
            till.app
                .wait_for_gone("Scan the first item", Duration::from_secs(5))
                .unwrap();
            till.settle();
            look(&till, "a cart");
            till.keys(&["f9"]);
            till.see("Cash received (LKR)");
            till.settle();
            look(&till, "payment");
            till.keys(&["enter"]);
            till.see("Sale completed");
            till.settle();
            look(&till, "a completed sale");
            till.keys(&["escape"]);
            for (key, what) in [
                ("f6", "products"),
                ("f7", "returns"),
                ("f8", "sales"),
                ("f10", "drawer"),
                ("shift+f6", "stock"),
                (if os == Os::MacOs { "cmd+," } else { "ctrl+," }, "settings"),
            ] {
                till.keys(&[key]);
                till.settle();
                look(&till, what);
            }
        }
    }
}

#[test]
fn the_palette_finds_a_screen_a_setting_and_an_action() {
    let mut till = TestTill::stocked(At::Till);
    till.keys(&["ctrl+k"]);
    till.see("Quick items");
    till.typed("audit");
    till.settle();
    till.keys(&["enter"]);
    till.settle();
    assert!(!till.app.shows("Products and stock"), "the palette closed");
    till.see("role:header[Audit log]");

    // From another screen, an action of the sale goes to the till first.
    till.keys(&["ctrl+k"]);
    till.typed("drawer");
    till.settle();
    till.keys(&["enter"]);
    till.see("Why open the cash drawer without a sale?");
    till.keys(&["escape"]);
    till.see("Scan the first item");

    till.keys(&["ctrl+k"]);
    till.typed("taxes");
    till.settle();
    till.keys(&["enter"]);
    till.see("Registered for VAT");
    // The settings are open already: it turns the page.
    till.keys(&["ctrl+k"]);
    till.typed("backups");
    till.settle();
    till.keys(&["enter"]);
    till.see("Back up now");
}

#[test]
fn the_palette_offers_a_cashier_only_what_is_theirs() {
    let mut till = TestTill::start(At::SignIn);
    till.see("Kamala");
    till.sign_in("Kamala", support::CASHIER_PIN);
    till.keys(&["ctrl+k"]);
    till.see("Quick items");
    let texts = till.texts();
    for not in ["Back up now", "Taxes", "Reports in their own window"] {
        assert!(!texts.iter().any(|t| t == not), "{not}");
    }
}

#[test]
fn the_sidebar_folds_to_its_icons_and_stays_so() {
    let kept = MemoryStorage::new([]);
    let storage = kept.clone();
    let mut till = TestTill::stocked_with(At::Till, move |config| config.storage = Some(storage));
    till.see("Products");
    till.press("Show only the icons");
    till.settle();
    assert!(!till.app.shows("Products"));
    assert!(kept.entries().contains_key("sidebar-folded"));
    till.press("role:button[Products]");
    till.see("role:header[Products]");

    let mut till = TestTill::stocked_with(At::Till, move |config| config.storage = Some(kept));
    till.see("Scan the first item");
    assert!(!till.app.shows("Products"), "kept on this device");
    till.press("Show the names");
    till.see("Products");
}

#[test]
fn a_narrow_window_has_only_the_icons() {
    let mut till = with_buttons(Os::Linux, Edges::default(), 900.0);
    assert!(!till.app.shows("Products"));
    till.press("role:button[Products]");
    till.see("role:header[Products]");
    assert!(!till.app.shows("Show the names"), "there is no room for them");
}
