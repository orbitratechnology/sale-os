//! Sale OS on phones and tablets: every screen fits, the camera scans, and the system's back
//! button goes back.
#![allow(clippy::disallowed_types)] // Layout is measured in floating point.
mod support;

use nsh_core::platform::{Languages, Locale, Os};
use nsh_core::prelude::{Bounds, Points, Size, px};
use nsh_core::{JsonValue, ViewKind};
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use support::{At, TestTill};

const TEA: &str = "4791234567891";
const OPENS: &str = "role:button[/camera|කැමරා|கேமரா/] >> nth=0";

/// A till on a phone, and the process's only camera, which tests side by side take turns with.
struct Phone {
    till: TestTill,
    _camera: MutexGuard<'static, ()>,
}

impl Deref for Phone {
    type Target = TestTill;
    fn deref(&self) -> &TestTill {
        &self.till
    }
}

impl DerefMut for Phone {
    fn deref_mut(&mut self) -> &mut TestTill {
        &mut self.till
    }
}

impl Phone {
    /// Has the scanner's stand-in camera do something.
    fn camera(&mut self, method: &str, args: &[JsonValue]) -> JsonValue {
        let answer = self.app.call_fake("nsh-scanner/camera", method, args);
        let answer = answer.unwrap_or_else(|e| panic!("{method}: {e}"));
        self.settle();
        answer
    }

    /// Holds codes before the camera, then takes them away.
    fn show(&mut self, codes: &[(&str, &str)]) {
        let codes = codes.iter().map(|(format, text)| {
            JsonValue::from_iter([
                ("format", JsonValue::from(*format)),
                ("rawValue", JsonValue::from(*text)),
            ])
        });
        self.camera("show", &[codes.collect()]);
        self.camera("show", &[JsonValue::Array(Vec::new())]);
    }

    fn open_camera(&mut self) {
        self.press(OPENS);
        self.settle();
        assert_eq!(self.views(), 1, "one camera view is open");
    }

    fn views(&mut self) -> usize {
        self.camera("views", &[]).as_array().unwrap().len()
    }

    /// What the open view asked of the camera.
    fn view(&mut self, what: &str) -> JsonValue {
        let views = self.camera("views", &[]);
        views.as_array().unwrap()[0].get(what).unwrap().clone()
    }
}

fn device(width: f32, height: f32, language: &str) -> Phone {
    // There is one camera in the process, whatever a test that failed left of it.
    static CAMERA: Mutex<()> = Mutex::new(());
    let camera = CAMERA.lock().unwrap_or_else(PoisonError::into_inner);
    let language = Locale::parse(language).unwrap();
    let till = TestTill::stocked_with(At::Till, move |config| {
        config.ui_sets.push(nsh_scanner::registry());
        config.environment.os = Os::Android;
        config.environment.locale = language;
        config.environment.locale_settings.languages = Languages::parse([language.as_str()]).unwrap();
        config.environment.safe_area.top = px(TOP);
        config.environment.safe_area.bottom = px(BOTTOM);
        config.viewport = Size {
            width: px(width),
            height: px(height),
        };
    });
    Phone {
        till,
        _camera: camera,
    }
}

/// The status bar and the home indicator.
const TOP: f32 = 28.0;
const BOTTOM: f32 = 24.0;

fn within(a: Bounds<Points>, b: Bounds<Points>) -> Bounds<Points> {
    a.intersect(&b)
}

/// Texts and icons that are cut at a side, stand under the system's bars, or were given no room.
fn misplaced(till: &TestTill, width: f32, height: f32) -> Vec<String> {
    let nodes = till.app.screen().layout_nodes();
    let mut all = Bounds::default();
    all.size.width = px(width);
    all.size.height = px(height);
    let mut clips: HashMap<_, (Bounds<Points>, bool)> = HashMap::new();
    let mut wrong = Vec::new();
    for n in &nodes {
        let (clip, sideways) = clips.get(&n.parent).copied().unwrap_or((all, false));
        let clips_here = n.clips || n.scroll.is_some();
        let mine = if clips_here { within(n.bounds, clip) } else { clip };
        let sideways = sideways || n.scroll.as_ref().is_some_and(|s| s.horizontal);
        clips.insert(n.id, (mine, sideways));
        let says = n.text.as_ref().map(|t| t.text.text.to_string());
        if n.hidden || !(says.as_ref().is_some_and(|s| !s.is_empty()) || n.kind == ViewKind::Image) {
            continue;
        }
        let shown = within(n.bounds, clip);
        let (seen, whole) = (shown.size.width.0, n.bounds.size.width.0);
        let above = n.bounds.origin.y.0 < TOP - 0.5 && shown.size.height.0 > 0.5;
        let below =
            shown.size.height.0 > 0.5 && shown.origin.y.0 + shown.size.height.0 > height - BOTTOM + 0.5;
        // Out of sight up or down is a matter of scrolling.
        let there = shown.size.height.0 > 0.5 || seen < 0.5;
        if (there && !sideways && seen + 0.5 < whole) || whole < 1.0 || above || below {
            let (at, size) = (n.bounds.origin, n.bounds.size);
            wrong.push(format!(
                "{} at {},{} {}×{}, {seen} seen",
                says.unwrap_or_else(|| "an icon".into()),
                at.x.0,
                at.y.0,
                size.width.0,
                size.height.0
            ));
        }
    }
    wrong
}

/// Buttons a finger misses.
fn small(till: &TestTill) -> Vec<String> {
    let screen = till.app.screen();
    (0..screen.count("role:button").unwrap())
        .filter_map(|i| {
            let which = format!("role:button >> nth={i}");
            let place = screen.layout(&which).unwrap()?;
            let size = place.bounds.size;
            (!place.hidden && size.height.0 > 0.0 && (size.height.0 < 43.5 || size.width.0 < 43.5)).then(
                || {
                    let says = screen.match_texts(&which).unwrap_or_default();
                    format!("{says:?} {}×{}", size.width.0, size.height.0)
                },
            )
        })
        .collect()
}

#[test]
fn every_screen_fits_the_device_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (430.0, 932.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            let mut look = |till: &TestTill, what: &str| {
                let place = format!("{width}×{height} {language} {what}");
                for p in misplaced(till, width, height) {
                    problems.push(format!("{place}: {p}"));
                }
                for p in small(till) {
                    problems.push(format!("{place}: small: {p}"));
                }
            };
            till.settle();
            look(&till, "till");
            till.open_camera();
            look(&till, "the camera");
            till.show(&[("ean_13", TEA)]);
            look(&till, "an item from the camera");
            till.camera("fail", &["EBUSY".into()]);
            look(&till, "no camera");
            till.keys(&["escape"]);
            till.settle();
            look(&till, "a cart");
            till.keys(&["f9"]);
            till.settle();
            look(&till, "payment");
            till.keys(&["enter"]);
            till.settle();
            till.settle();
            look(&till, "a completed sale");
            till.keys(&["escape"]);
            for (key, what) in [
                ("f6", "products"),
                ("f7", "returns"),
                ("f8", "sales"),
                ("f10", "drawer"),
                ("shift+f6", "stock"),
                ("ctrl+,", "settings"),
            ] {
                till.keys(&[key]);
                till.settle();
                till.settle();
                look(&till, what);
            }
            if language != "en-LK" {
                continue;
            }
            // Those without a key.
            for (name, title) in [("Reports", "Reports"), ("Audit log", "Audit log")] {
                if width < 760.0 {
                    till.press("More");
                }
                till.press(&format!("role:button[{name}]"));
                till.see(&format!("role:header[{title}]"));
                till.settle();
                look(&till, name);
            }
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

#[test]
fn the_checkout_scans_one_item_after_another() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.see("Scan the first item");
    till.open_camera();
    till.see("Point the camera at a barcode.");
    till.show(&[("ean_13", TEA)]);
    till.see("× 1");
    till.show(&[("ean_13", TEA)]);
    till.see("× 2");
    // An advertisement's code beside the product's is not the product.
    till.show(&[("qr_code", "https://example.com/win"), ("ean_13", TEA)]);
    till.see("× 3");

    // Something the shop does not sell is said there, and the next item goes on.
    till.show(&[("ean_13", "4006381333931")]);
    till.see("No product with code 4006381333931.");
    till.show(&[("ean_13", TEA)]);
    till.see("× 4");
    assert_eq!(till.views(), 1, "it stays open until it is closed");
    let cart = till.cart();
    assert_eq!(cart.lines.len(), 1);
    assert_eq!(
        cart.lines[0].quantity,
        pos_domain::Quantity::from_whole(4).unwrap()
    );

    till.press("role:button[Done]");
    till.settle();
    assert_eq!(till.views(), 0);
    till.show(&[("ean_13", TEA)]);
    assert_eq!(till.cart().lines[0].quantity, cart.lines[0].quantity);
}

/// An item to weigh asks for its weight: the camera makes room, and does not read it again.
#[test]
fn a_question_closes_the_camera() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.run(async {
        let scale = pos_runtime::api::device::DeviceInputDto {
            device_id: None,
            kind: "scale".into(),
            role: None,
            name: "Counter scale".into(),
            config: serde_json::json!({"serial": {"port": "/dev/ttyNONE", "baud": 9600}}),
            enabled: true,
            base_version: None,
        };
        let saved = pos_runtime::api::device::device_save(&till.services, scale).await;
        saved.unwrap();
    });
    till.press("Sales");
    till.press("Till");
    till.settle();
    till.open_camera();
    till.show(&[("code_128", "RICE")]);
    till.see("Weigh Loose rice");
    assert_eq!(till.views(), 0);
    assert!(till.cart().lines.is_empty());
}

#[test]
fn a_field_takes_one_code_and_the_camera_closes() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.press("Sales");
    till.see("role:header[Sales]");
    till.open_camera();
    till.show(&[("code_128", TEA)]);
    assert_eq!(till.views(), 0);
    assert_eq!(till.app.screen().input_text("Receipt number").unwrap(), Some(TEA));
    assert!(till.cart().lines.is_empty(), "it is no item of the sale");
}

#[test]
fn the_light_is_there_when_the_camera_has_one() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.open_camera();
    assert_eq!(till.view("torch"), JsonValue::Bool(false));
    till.press("role:button[Turn the light on]");
    till.settle();
    assert_eq!(till.view("torch"), JsonValue::Bool(true));
    till.press("role:button[Turn the light off]");
    till.settle();
    assert_eq!(till.view("torch"), JsonValue::Bool(false));
    till.keys(&["escape"]);
    till.settle();

    till.camera(
        "device",
        &[JsonValue::from_iter([("torch", JsonValue::Bool(false))])],
    );
    till.open_camera();
    assert_eq!(
        till.app.screen().count("role:button[Turn the light on]").unwrap(),
        0
    );
}

#[test]
fn a_camera_that_does_not_start_says_what_helps() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.camera("access", &["denied".into()]);
    till.open_camera();
    till.see("Sale OS may not use the camera. Allow it in this device's settings.");
    till.see("role:button[Open the settings]");
    till.keys(&["escape"]);
    till.settle();

    till.camera("access", &["granted".into()]);
    till.open_camera();
    till.camera("fail", &["EBUSY".into()]);
    till.see("The camera did not start. Close other apps that use it, then try again.");
    till.press("role:button[Try again]");
    till.settle();
    assert_eq!(till.view("running"), JsonValue::Bool(true));
    till.show(&[("ean_13", TEA)]);
    till.see("× 1");
}

#[test]
fn the_back_button_steps_back_and_then_leaves() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.see("Scan the first item");
    till.press("More");
    till.press("Products");
    till.see("role:header[Products]");
    back(&mut till);
    till.see("Scan the first item");
    till.open_camera();
    till.show(&[("ean_13", TEA)]);
    back(&mut till);
    assert_eq!(till.views(), 0, "back closes the camera");
    till.see("Ceylon tea 100 g");
    till.press("Pay");
    till.see("Cash received (LKR)");
    back(&mut till);
    till.see("Ceylon tea 100 g");
    let leaves = |till: &TestTill| {
        let sent = till.app.screen().commands();
        sent.iter()
            .filter(|(_, c)| matches!(c, nsh_core::Command::Back))
            .count()
    };
    assert_eq!(leaves(&till), 0);
    back(&mut till);
    assert_eq!(leaves(&till), 1, "the system closes the app");
}

fn back(till: &mut TestTill) {
    till.app.back().unwrap();
    till.settle();
}
