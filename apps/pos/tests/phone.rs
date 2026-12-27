//! Sale OS on phones and tablets: every screen fits, the camera scans, and the system's back
//! button goes back.
#![allow(clippy::disallowed_types)] // Layout is measured in floating point.
mod support;

use nsh_core::picker::PickedFile;
use nsh_core::platform::{Languages, Locale, Os};
use nsh_core::prelude::{Bounds, Points, Size, px};
use nsh_core::{EventKind, EventPayload, ROOT_ID, ViewKind};
use nsh_extra::camera::{self, CameraBackend, PhotoFuture, PhotoRequest};
use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once};
use support::{At, TestTill};

/// The next photo the device's camera takes; without one, taking it is cancelled.
static PHOTO: Mutex<Option<Vec<u8>>> = Mutex::new(None);

struct Camera;

impl CameraBackend for Camera {
    fn available(&self) -> bool {
        true
    }
    fn take_photo(&self, _: PhotoRequest) -> PhotoFuture {
        let photo = PHOTO.lock().unwrap().take();
        Box::pin(async move {
            Ok(photo.map(|bytes| {
                let mut file = PickedFile::default();
                file.data = bytes.into();
                file
            }))
        })
    }
}

fn photo_of(code: &str) -> Vec<u8> {
    let label = MultiFormatWriter
        .encode(code, &BarcodeFormat::EAN_13, 380, 200)
        .unwrap();
    let shot = image::GrayImage::from_fn(900, 600, |x, y| {
        let ink = x >= 260 && y >= 200 && x < 640 && y < 400 && label.get(x - 260, y - 200);
        image::Luma([if ink { 30 } else { 220 }])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    shot.write_to(&mut bytes, image::ImageFormat::Jpeg).unwrap();
    bytes.into_inner()
}

fn device(width: f32, height: f32, language: &str) -> TestTill {
    static CAMERA: Once = Once::new();
    CAMERA.call_once(|| camera::set_backend(Some(Arc::new(Camera))));
    let language = Locale::parse(language).unwrap();
    TestTill::stocked_with(At::Till, move |config| {
        config.environment.os = Os::Android;
        config.environment.locale = language;
        config.environment.locale_settings.languages = Languages::parse([language.as_str()]).unwrap();
        config.environment.safe_area.top = px(TOP);
        config.environment.safe_area.bottom = px(BOTTOM);
        config.viewport = Size {
            width: px(width),
            height: px(height),
        };
    })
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
            till.scan_from(photo_of("4791234567891"));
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
fn the_camera_scans_like_a_scanner() {
    let mut till = device(390.0, 844.0, "en-LK");
    till.see("Scan the first item");
    till.scan_from(photo_of("4791234567891"));
    till.see("Ceylon tea 100 g");
    assert_eq!(till.cart().lines.len(), 1);

    // Cancelled: nothing happens. No code in it: it says so.
    till.scan_from(None);
    assert_eq!(till.cart().lines.len(), 1);
    let mut blank = std::io::Cursor::new(Vec::new());
    image::GrayImage::new(300, 200)
        .write_to(&mut blank, image::ImageFormat::Png)
        .unwrap();
    till.scan_from(blank.into_inner());
    till.see("No barcode in that photo. Hold the camera closer, with the whole code in view.");

    // On another screen the code goes where that screen takes codes.
    till.press("Sales");
    till.see("role:header[Sales]");
    till.scan_from(photo_of("4791234567891"));
    till.settle();
    assert_eq!(
        till.app.screen().input_text("Receipt number").unwrap(),
        Some("4791234567891")
    );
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
    till.scan_from(photo_of("4791234567891"));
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
    till.app
        .engine()
        .control()
        .dispatch_event(ROOT_ID, EventKind::BackPress, EventPayload::None);
    till.settle();
}

impl TestTill {
    fn scan_from(&mut self, photo: impl Into<Option<Vec<u8>>>) {
        // There is one camera, and the tests run side by side.
        static HELD: Mutex<()> = Mutex::new(());
        let _held = HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *PHOTO.lock().unwrap() = photo.into();
        let button = "role:button[/camera|කැමරා|கேமரா/] >> nth=0";
        self.press(button);
        self.app.wait(std::time::Duration::from_millis(600)).unwrap();
    }
}
