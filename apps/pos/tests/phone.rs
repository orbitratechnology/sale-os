//! Sale OS on phones and tablets: every screen fits, the camera scans, and the system's back
//! button goes back.
#![allow(clippy::disallowed_types)] // Layout is measured in floating point.
mod support;

use nsh_core::platform::{Languages, Locale, Os};
use nsh_core::prelude::{Bounds, Points, Size, px};
use nsh_core::{JsonValue, ViewKind};
use pos_domain::Money;
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::{Chosen, FolderFile, PhoneFolder, Place, api, usb};
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use support::{At, Behind, Drive, Keychain, OWNER_PIN, TestTill};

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

/// There is one camera in the process.
static CAMERA: Mutex<()> = Mutex::new(());

fn device(width: f32, height: f32, language: &str) -> Phone {
    // Whatever a test that failed left of it.
    let camera = CAMERA.lock().unwrap_or_else(PoisonError::into_inner);
    let till = TestTill::stocked_with(At::Till, configured(width, height, language));
    Phone {
        till,
        _camera: camera,
    }
}

fn configured(width: f32, height: f32, language: &str) -> impl FnOnce(&mut nsh_engine::EngineConfig) + use<> {
    let language = Locale::parse(language).unwrap();
    move |config| {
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
        // A dialog stands over everything, wherever it was opened from.
        let (clip, sideways) = if n.kind == ViewKind::Modal {
            (all, false)
        } else {
            (clip, sideways)
        };
        let clips_here = n.clips || n.scroll.is_some();
        let mine = if clips_here { within(n.bounds, clip) } else { clip };
        let sideways = sideways || n.scroll.as_ref().is_some_and(|s| s.horizontal);
        clips.insert(n.id, (mine, sideways));
        let says = n.text.as_ref().map(|t| t.text.text.to_string());
        if n.hidden || !(says.as_ref().is_some_and(|s| !s.is_empty()) || n.kind == ViewKind::Image) {
            continue;
        }
        if let Some(word) = n.text.as_ref().and_then(broken) {
            let size = n.bounds.size;
            wrong.push(format!(
                "a word is broken: {word:?} in {}×{}",
                size.width.0, size.height.0
            ));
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

/// A text on more lines than it has places to break: "Overvie w".
fn broken(t: &nsh_testing::LayoutText) -> Option<String> {
    let line = t.text.spans.first()?.style.line_height.0;
    let says = &t.text.text;
    let breaks = |c: char| c.is_whitespace() || "-/–—·,.:…".contains(c);
    let pieces = says.split(breaks).filter(|p| !p.is_empty()).count();
    let lines = t.content.size.height.0 / line;
    (line > 0.0 && lines > pieces.max(1) as f32 + 0.6).then(|| says.to_string())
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
            every_charge(&till);
            // Back from another screen the till knows the shop's settings.
            till.keys(&["ctrl+,"]);
            till.settle();
            till.keys(&["escape"]);
            till.settle();
            till.open_camera();
            look(&till, "the camera");
            till.show(&[("ean_13", TEA)]);
            look(&till, "an item from the camera");
            till.camera("fail", &["EBUSY".into()]);
            look(&till, "no camera");
            till.keys(&["escape"]);
            till.settle();
            look(&till, "a cart");
            till.keys(&["shift+f7"]);
            till.settle();
            assert!(till.cart().wholesale);
            look(&till, "a wholesale cart");
            till.keys(&["f9"]);
            till.settle();
            look(&till, "payment");
            till.keys(&["f5"]);
            till.settle();
            look(&till, "a payment by QR");
            till.keys(&["f2"]);
            till.settle();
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
                if what == "products" {
                    till.press(&format!("role:button[{}]", says(language, "common", "deals")));
                    till.settle();
                    till.press(&format!("role:button[{}]", says(language, "deals", "new_deal")));
                    till.settle();
                    till.settle();
                    look(&till, "a new deal");
                    till.press(&format!("role:button[{}]", says(language, "common", "cancel")));
                    till.settle();
                }
            }
            if language != "en-LK" {
                continue;
            }
            // Those without a key.
            for (name, title) in [("Reports", "Reports"), ("Activity log", "Activity log")] {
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

/// The dialogs that open when something went wrong, or may have.
#[test]
fn what_is_asked_after_a_slip_fits_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            till.run(api::cash::cash_session_open(
                &till.services,
                Money::from_minor(100_000),
            ))
            .unwrap();
            till.settle();
            till.open_camera();
            till.show(&[("ean_13", TEA)]);
            till.keys(&["escape"]);
            till.settle();
            till.keys(&["f3"]);
            till.settle();
            till.typed("1000");
            till.keys(&["enter"]);
            till.see(&says(language, "checkout", "is_that_right"));
            till.settle();
            look(&till, "a great many");
            till.keys(&["escape"]);
            till.settle();
            till.keys(&["f9"]);
            till.settle();
            let cash = says(language, "checkout", "cash_received_currency").replace("%{currency}", "LKR");
            till.app.type_text(&format!("label:{cash}"), "20000").unwrap();
            till.keys(&["enter"]);
            till.see(&says(language, "checkout", "is_that_right"));
            till.settle();
            look(&till, "odd cash");
            till.keys(&["escape"]);
            till.settle();
            // By card, so that the drawer has something to check.
            till.keys(&["f3"]);
            till.settle();
            till.press(&says(language, "checkout", "complete_sale"));
            till.see(&says(language, "checkout", "sale_completed"));
            till.settle();
            till.keys(&["escape", "f8"]);
            till.see("text:/^R01-000001/");
            till.settle();
            till.press("text:/^R01-000001/");
            till.see(&says(language, "sales", "change_how_it_was_paid"));
            till.settle();
            look(&till, "a sale");
            till.press(&says(language, "sales", "change_how_it_was_paid"));
            till.settle();
            till.press(&format!("role:button[{}]", says(language, "checkout", "qr")));
            till.settle();
            look(&till, "another way to pay");
            till.keys(&["escape", "escape", "escape", "f10"]);
            till.see(&says(language, "cash", "total_of_the_card_machine"));
            till.settle();
            look(&till, "closing the drawer");
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// What to do when a device does not work is read in a hurry, on whatever is at hand.
#[test]
fn help_with_a_device_fits_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            till.settle();
            // A phone has it under More, the others behind the pill.
            if width < 760.0 {
                till.press(&format!("role:button[{}]", says(language, "shell", "more")));
            } else {
                till.press(&says(language, "checkout", "scanner_ready"));
            }
            till.settle();
            till.press(&says(language, "trouble", "something_does_not_work"));
            till.settle();
            for what in [
                "the_receipt_does_not_print",
                "the_drawer_does_not_open",
                "a_code_does_not_scan",
                "the_scale_does_not_weigh",
                "the_card_machine_does_not_take",
            ] {
                till.press(&says(language, "trouble", what));
                till.settle();
                for p in misplaced(&till, width, height).into_iter().chain(small(&till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
                till.press(&says(language, "trouble", "something_else"));
                till.settle();
            }
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The first screen with a setup file.
#[test]
fn the_setup_file_fits_in_every_language() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("setup.zip");
    {
        let till = TestTill::stocked(At::Till);
        till.files.choose(file.clone());
        till.run(api::setup_file::shop_setup_save(&till.services, false))
            .unwrap();
    }
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            let mut new = TestTill::keyed_with(
                tempfile::tempdir().unwrap(),
                Arc::new(MemoryDbKey::default()),
                configured(width, height, language),
            );
            new.settle();
            look(&new, "the first screen");
            new.files.choose(file.clone());
            new.press(&says(language, "setup_file", "start_from_it"));
            new.see(&says(language, "setup_file", "from_the_file"));
            new.settle();
            look(&new, "what the file brings");
            drop(new);

            let mut till = device(width, height, language);
            till.keys(&["ctrl+,"]);
            till.settle();
            let business = says(language, "common", "business");
            till.press(&format!("text:{business} >> nth=0"));
            till.settle();
            look(&till, "the shop");
            let save = says(language, "setup_file", "save_this_setup");
            till.press(&format!("role:button[{save}]"));
            till.settle();
            look(&till, "the setup to save");
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// Bringing a till back, and repairing a damaged one: seldom seen, and never at a good moment.
#[test]
fn bringing_a_till_back_fits_in_every_language() {
    let keys = Arc::new(MemoryDbKey::default());
    let old = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    old.set_up();
    let stick = tempfile::tempdir().unwrap();
    old.files.choose(stick.path().join("Sale OS"));
    let key = old.run(async {
        api::backup::backup_add_folder(&old.services).await.unwrap();
        api::backup::backup_now(&old.services).await.unwrap();
        api::backup::security_recovery_key(&old.services)
            .await
            .unwrap()
            .text
    });
    let old = old.gone();
    let mut damaged = std::fs::read(old.path().join("pos.db")).unwrap();
    damaged[16..2048].fill(0x5a);

    let mut problems = Vec::new();
    let mut look = |till: &TestTill, width, height, language: &str, what: &str| {
        for p in misplaced(till, width, height).into_iter().chain(small(till)) {
            problems.push(format!("{width}×{height} {language} {what}: {p}"));
        }
    };
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = TestTill::keyed_with(
                tempfile::tempdir().unwrap(),
                Arc::new(MemoryDbKey::default()),
                configured(width, height, language),
            );
            till.press(&says(language, "recover", "bring_a_till_back"));
            till.settle();
            look(&till, width, height, language, "the ways");
            till.files.choose(stick.path().into());
            till.press(&format!(
                "role:button[{}]",
                says(language, "recover", "a_stick_or_folder")
            ));
            till.settle();
            look(&till, width, height, language, "the backups");
            till.press(&format!("text:{} >> nth=0", says(language, "setup", "choose")));
            till.settle();
            look(&till, width, height, language, "the key");
            till.fill(
                &format!("label:{}", says(language, "shell", "recovery_key")),
                &key,
            );
            till.press(&says(language, "common", "next"));
            till.see(&says(language, "recover", "is_this_the_till"));
            till.settle();
            look(&till, width, height, language, "whose till");
            // The stand-in camera is one till's at a time.
            drop(till);

            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join("backups")).unwrap();
            for f in std::fs::read_dir(old.path().join("backups")).unwrap() {
                let f = f.unwrap();
                std::fs::copy(f.path(), dir.path().join("backups").join(f.file_name())).unwrap();
            }
            std::fs::write(dir.path().join("pos.db"), &damaged).unwrap();
            let mut till = TestTill::keyed_with(dir, keys.clone(), configured(width, height, language));
            till.see(&says(language, "recover", "a_good_backup_was_found"));
            till.settle();
            look(&till, width, height, language, "the repair");
            till.press(&says(language, "recover", "another_backup"));
            till.settle();
            look(&till, width, height, language, "another backup");
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// Where the copies of the backups go, with everything that can be wrong with them, and the
/// reminder over the till.
#[test]
fn the_places_of_backups_fit_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            let stick = tempfile::tempdir().unwrap();
            let copied = |days: i64| serde_json::json!({ "backup": "x", "madeAt": 1_798_000_000_000_i64 - days * 86_400_000, "at": 1, "sequence": 0 });
            let place = |id: &str, path: &str, online: bool, more: serde_json::Value| {
                let mut place = serde_json::json!({ "id": id, "online": online, "last": copied(3),
                    "to": { "kind": "folder", "path": path } });
                place
                    .as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                place
            };
            let places = [
                place(
                    "a",
                    &stick.path().display().to_string(),
                    false,
                    serde_json::json!({}),
                ),
                place(
                    "b",
                    "/media/nuwan/KINGSTON",
                    false,
                    serde_json::json!({ "trouble": { "kind": "away" } }),
                ),
                place(
                    "c",
                    "/home/nuwan/Google Drive/Sale OS",
                    true,
                    serde_json::json!({
                    "checked": { "at": 1_797_900_000_000_i64, "good": true }, "trouble": { "kind": "damaged" } }),
                ),
                place(
                    "d",
                    "/mnt/office/backups",
                    false,
                    serde_json::json!({
                    "trouble": { "kind": "failed", "says": "No space left on device (os error 28)", "at": 1 } }),
                ),
            ];
            let kept = serde_json::json!({ "places": places, "since": 1 }).to_string();
            std::fs::write(till.dir.path().join("backup-config.json"), kept).unwrap();
            till.keys(&["ctrl+,"]);
            till.settle();
            till.press(&format!(
                "text:{} >> nth=0",
                says(language, "settings", "backups")
            ));
            till.see("/home/nuwan/Google Drive/Sale OS");
            till.settle();
            for p in misplaced(&till, width, height).into_iter().chain(small(&till)) {
                problems.push(format!("{width}×{height} {language}: {p}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The recovery key, the two groups typed back, a new key, the export and where the data is.
#[test]
fn the_owners_key_and_data_fit_in_every_language() {
    let keys = Arc::new(MemoryDbKey::default());
    let first = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    first.set_up();
    let mut dir = first.gone();
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = TestTill::keyed_owner(dir, keys.clone(), configured(width, height, language));
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            let button = |group: &str, key: &str| format!("role:button[{}]", says(language, group, key));
            till.keys(&["ctrl+,"]);
            till.settle();
            till.press(&format!("text:{} >> nth=0", says(language, "data", "your_data")));
            till.see(&says(language, "data", "it_stays_with_you"));
            till.settle();
            look(&till, "where the data is");
            // In the list beside it; on a phone the page's own button leads there.
            till.press(&format!(
                "text:{} >> nth=0",
                says(language, "settings", "backups")
            ));
            till.settle();
            look(&till, "the backups");
            till.press(&button("settings", "show_recovery_key"));
            till.settle();
            look(&till, "the key");
            till.press(&button("keys", "i_have_it_on_paper"));
            till.settle();
            look(&till, "two groups typed back");
            till.keys(&["escape"]);
            till.settle();
            till.press(&button("keys", "new_key"));
            till.settle();
            look(&till, "a new key");
            till.keys(&["escape"]);
            till.settle();
            till.press(&button("settings", "export_all_data_2"));
            till.settle();
            look(&till, "the export");
            dir = till.gone();
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The main till with its code and the others, a till that joined it, one that was removed, and the
/// first page's way into the shop.
#[test]
fn several_tills_fit_in_every_language() {
    let (one, two) = (Keychain::default(), Keychain::default());
    let of = |dir, chain: &Keychain, at, look: (f32, f32, &str)| {
        TestTill::of_a_shop(dir, chain, at, configured(look.0, look.1, look.2))
    };
    let new = of(
        tempfile::tempdir().unwrap(),
        &one,
        At::SignIn,
        (360.0, 740.0, "en-LK"),
    );
    new.set_up();
    let mut main_dir = new.gone();
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let size = (width, height, language);
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            let button = |group: &str, key: &str| format!("role:button[{}]", says(language, group, key));
            let page = |till: &mut TestTill| {
                till.keys(&["ctrl+,"]);
                till.settle();
                let name = says(language, "tills", "several_tills");
                till.press(&format!("text:{name} >> nth=0"));
                till.settle();
            };
            let mut main = of(main_dir, &one, At::Till, size);
            page(&mut main);
            main.see(&says(language, "tills", "sell_at_several_tills"));
            look(&main, "on its own");
            main.press(&button("tills", "make_it"));
            main.settle();
            look(&main, "before it is the main till");
            main.run(api::shop::shop_make_main(&main.services)).unwrap();

            let main = Behind::start(main.gone(), &one);
            let mut first = of(
                tempfile::tempdir().unwrap(),
                &Keychain::default(),
                At::SignIn,
                size,
            );
            look(&first, "the first page");
            first.press(&button("tills", "join_another_till_of_your_shop"));
            first.settle();
            look(&first, "joining");
            first.gone();
            let code = main.run(api::shop::shop_invite(&main.services)).unwrap();
            let second = of(tempfile::tempdir().unwrap(), &two, At::SignIn, size);
            second
                .run(api::shop::shop_join(&second.services, code.scan))
                .unwrap();
            let mut second = of(second.gone(), &two, At::Till, size);
            page(&mut second);
            look(&second, "joined");
            second.press(&button("tills", "leave_the_shop"));
            second.settle();
            look(&second, "leaving");
            // Its backup on another device: whose it was, and the code to be one of them again.
            let backup = second.run(api::backup::backup_now(&second.services)).unwrap();
            let key = second
                .run(api::backup::security_recovery_key(&second.services))
                .unwrap();
            let joined = second.gone();
            let file = joined.path().join("backups").join(&backup.id);
            let mut lost = of(
                tempfile::tempdir().unwrap(),
                &Keychain::default(),
                At::SignIn,
                size,
            );
            lost.press(&button("recover", "bring_a_till_back"));
            lost.settle();
            lost.files.choose(file);
            lost.press(&button("recover", "one_file"));
            lost.see(&says(language, "keys", "eight_groups_from_the_paper"));
            lost.fill(
                &format!("label:{}", says(language, "shell", "recovery_key")),
                &key.text,
            );
            lost.press(&button("common", "next"));
            lost.see(&says(language, "tills", "it_was_one_of_several"));
            lost.settle();
            look(&lost, "brought back");
            lost.gone();

            let mut main = of(main.gone(), &one, At::Till, size);
            main.run(api::shop::shop_invite(&main.services)).unwrap();
            page(&mut main);
            main.see(&says(language, "tills", "this_one"));
            main.settle();
            look(&main, "the main till");
            let away = main.run(api::shop::shop_status(&main.services)).unwrap().tills;
            let away = away.into_iter().find(|t| !t.itself).unwrap().device_id;
            main.run(api::shop::shop_send_away(&main.services, away)).unwrap();
            let main = Behind::start(main.gone(), &one);
            // The main till has another port each time here; on a shop's network it is looked for.
            let second = of(joined, &two, At::Till, size);
            second.moved_to(&main.services);
            let mut second = of(second.gone(), &two, At::Till, size);
            page(&mut second);
            second.see(&says(language, "tills", "it_was_removed"));
            second.settle();
            look(&second, "removed");
            second.gone();
            main.run(api::shop::shop_leave(&main.services)).unwrap();
            main_dir = main.gone();
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The code to sign in to a drive with, and a drive that wants its owner again, that is full, or that a
/// backup goes to.
#[test]
fn the_owners_drive_fits_in_every_language() {
    let keys = Arc::new(MemoryDbKey::default());
    let first = TestTill::keyed(tempfile::tempdir().unwrap(), keys.clone());
    first.set_up();
    first.run(api::backup::backup_now(&first.services)).unwrap();
    let drive = Drive::new(&first, drive_stand_in::Of::Microsoft);
    let dir = first.gone();
    let of = |id: &str, owner: &str, trouble: serde_json::Value| {
        serde_json::json!({ "id": id, "online": true, "trouble": trouble,
            "to": { "kind": "drive", "company": "microsoft", "owner": owner },
            "last": { "backup": "x", "madeAt": 1_798_000_000_000_i64, "at": 1_798_000_000_000_i64, "sequence": 0 } })
    };
    let places = [
        of(
            "a",
            "nu…@nuwanstores.example.com",
            serde_json::json!({ "kind": "signIn" }),
        ),
        of(
            "b",
            "ka…@example.com",
            serde_json::json!({ "kind": "full", "at": 4_000_000_000_000_i64 }),
        ),
        of("c", "Nuwan Perera", serde_json::json!({ "kind": "away" })),
    ];
    let kept = serde_json::json!({ "places": places, "since": 1 }).to_string();
    std::fs::write(dir.path().join("backup-config.json"), kept).unwrap();
    // Nothing there changes meanwhile.
    drive.there.offline(true);
    let mut dir = dir;
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let look = configured(width, height, language);
            let mut till = TestTill::keyed_beside(&drive, dir, keys.clone(), At::Till, look);
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            till.keys(&["ctrl+,"]);
            till.settle();
            till.press(&format!(
                "text:{} >> nth=0",
                says(language, "settings", "backups")
            ));
            till.see(&says(language, "drives", "no_room_there"));
            till.settle();
            look(&till, "the places");
            drive.there.offline(false);
            till.press("role:button[OneDrive…]");
            till.see("GQVQ-JKEC");
            drive.there.offline(true);
            look(&till, "the code");
            dir = till.gone();

            drive.there.offline(false);
            let empty = tempfile::tempdir().unwrap();
            let shape = configured(width, height, language);
            let mut new = TestTill::keyed_beside(&drive, empty, Arc::default(), At::SignIn, shape);
            new.press(&says(language, "recover", "bring_a_till_back"));
            new.settle();
            look(&new, "the ways back");
            new.press("role:button[OneDrive]");
            new.see("GQVQ-JKEC");
            drive.there.offline(true);
            look(&new, "the code on a new device");
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The code on the sheet, held before the camera of a new phone, is the whole key.
#[test]
fn the_sheet_is_scanned_where_the_key_is_asked_for() {
    let key = pos_local_db::crypto::DbKey::from_bytes([0x3f; 32]);
    let keys = Arc::new(MemoryDbKey::default());
    let runtime_dir = tempfile::tempdir().unwrap();
    let old = TestTill::keyed(runtime_dir, keys);
    old.set_up();
    let shown = old
        .run(api::backup::security_recovery_key(&old.services))
        .unwrap()
        .text;
    let own = pos_local_db::crypto::DbKey::from_recovery_key(&shown).unwrap();
    let dir = old.gone();

    let camera = CAMERA.lock().unwrap_or_else(PoisonError::into_inner);
    let till = TestTill::keyed_with(
        dir,
        Arc::new(MemoryDbKey::default()),
        configured(390.0, 844.0, "en-LK"),
    );
    let mut phone = Phone {
        till,
        _camera: camera,
    };
    phone.see("This till's data is locked");
    phone.open_camera();
    phone.see("Point the camera at the square code on the sheet.");
    phone.show(&[("qr_code", &key.recovery_code())]);
    // Another till's key is whole, but it does not open this one.
    phone.see("All of it is there.");
    phone.press("Unlock");
    phone.see("text:/.*(does not|not).*/s");
    phone.open_camera();
    phone.show(&[("qr_code", &own.recovery_code())]);
    phone.press("Unlock");
    phone.see("text:/^Unlocked/");
}

/// Labels, the order of the quick items, and a barcode nobody knows, on every device.
#[test]
fn finding_and_labelling_goods_fits_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            till.settle();
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            till.open_camera();
            till.show(&[("ean_13", "5000159407236")]);
            till.keys(&["escape"]);
            till.see(&says(language, "checkout", "it_belongs_to_a_product"));
            till.settle();
            look(&till, "an unknown barcode");
            till.press(&says(language, "checkout", "it_belongs_to_a_product"));
            till.settle();
            till.typed("mug");
            till.see("role:button[/Mug/]");
            till.settle();
            look(&till, "which product");
            till.press("role:button[/Mug/]");
            till.settle();
            look(&till, "how many are in it");
            till.press(&format!("role:button[{}]", says(language, "common", "cancel")));
            till.settle();
            assert!(!till.app.shows(&says(language, "checkout", "how_many_are_in_it")));
            // Something like it.
            let entry = says(language, "checkout", "find_or_scan");
            till.app.type_text(&format!("label:{entry}"), "ceylan").unwrap();
            till.see(&says(language, "checkout", "nothing_is_called_that"));
            till.settle();
            look(&till, "did you mean");
            till.keys(&["escape", "escape"]);
            till.settle();
            for (key, group, what) in [
                ("arrange", "checkout", "arrange_quick_items"),
                ("stickers", "labels", "price_labels"),
            ] {
                till.keys(&["ctrl+k"]);
                till.settle();
                till.typed(key);
                till.settle();
                till.keys(&["enter"]);
                till.see(&says(language, group, what));
                till.settle();
                if what == "price_labels" {
                    look(&till, "no labels yet");
                    till.press(&says(language, "labels", "add_everything_without_a_barcode"));
                    till.see(&says(language, "labels", "gets_a_barcode"));
                    till.settle();
                }
                look(&till, what);
                till.keys(&["escape"]);
                till.settle();
            }
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// A restaurant with a table that has a name, extras, and a kitchen printer nobody switched on.
fn restaurant(till: &TestTill) {
    till.run(async {
        let s = &till.services;
        let extras = api::config::category_save(s, None, "Extras".into(), None, None, None, None)
            .await
            .unwrap();
        let hit = api::sale::catalog_search(s, "rice cake".into(), 1).await.unwrap();
        let p = api::sale::product_get(s, hit[0].product_id).await.unwrap();
        let mut input = support::edited(&p);
        input.category_id = Some(extras.category_id);
        api::sale::product_update(s, p.product_id, p.version, input)
            .await
            .unwrap();
        let all = api::app::settings_get(s).await.unwrap();
        for (key, value) in [
            ("business.kind", serde_json::json!("restaurant")),
            (
                "orders.tables",
                serde_json::json!(["1", "2", "3", "Garden by the pool"]),
            ),
            ("orders.extras_category", serde_json::json!(extras.category_id)),
            ("charges.service_ppm", serde_json::json!(100_000)),
        ] {
            let now = all.iter().find(|s| s.key == key).unwrap().version;
            api::app::settings_update(s, key.into(), value, now)
                .await
                .unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let printer = api::device::DeviceInputDto {
            device_id: None,
            kind: "receipt_printer".into(),
            role: Some("kitchen".into()),
            name: "Kitchen".into(),
            config: serde_json::json!({
                "connection": { "kind": "network", "host": "127.0.0.1", "port": port },
                "profileId": "generic-escpos-80mm-48",
                "kitchen": { "everythingElse": true, "categories": [extras.category_id] },
            }),
            enabled: true,
            base_version: None,
        };
        api::device::device_save(s, printer).await.unwrap();
    });
}

/// Tables, notes and extras, a split bill, and a kitchen that is not reached, on every device.
#[test]
fn a_restaurant_fits_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            restaurant(&till);
            // The till reads its settings again when one comes back to it.
            till.keys(&["f8"]);
            till.settle();
            till.keys(&["escape"]);
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            let orders = |key: &str| says(language, "orders", key);
            till.see(&orders("takeaway"));
            till.settle();
            look(&till, "an empty order");
            till.keys(&["shift+f5"]);
            till.see(&orders("free"));
            till.settle();
            look(&till, "free tables");
            till.press("role:button[/Garden by the pool/]");
            till.settle();
            till.open_camera();
            for _ in 0..2 {
                till.show(&[("ean_13", TEA)]);
                till.app.wait(std::time::Duration::from_secs(2)).unwrap();
            }
            till.keys(&["escape"]);
            till.until("two teas", |t| {
                t.cart()
                    .lines
                    .first()
                    .is_some_and(|l| l.quantity.milli() == 2_000)
            });
            till.settle();
            till.keys(&["mod+e"]);
            till.see(&orders("extras"));
            till.settle();
            till.press("role:dialog >> role:button[/Rice cake/]");
            till.until("an extra", |t| t.cart().lines.len() == 2);
            till.press("role:dialog >> Less sugar");
            till.press("role:dialog >> No ice");
            till.until("both notes", |t| {
                t.cart().lines[0].note.as_deref() == Some("Less sugar, No ice")
            });
            till.settle();
            look(&till, "extras and a note");
            till.press(&format!("role:dialog >> {}", says(language, "common", "done")));
            till.settle();
            look(&till, "the order");
            till.press(&says(language, "checkout", "more_for_this_sale"));
            till.settle();
            look(&till, "the menu");
            till.press(&format!("role:menuitem[{}]", orders("split_the_bill")));
            till.settle();
            look(&till, "a split bill");
            till.keys(&["escape"]);
            till.settle();
            till.keys(&["shift+f9"]);
            till.until("the ticket waits", |t| {
                t.run(api::orders::kitchen_waiting(&t.services))
                    .unwrap()
                    .waiting
                    .iter()
                    .any(|w| w.status == "failed")
            });
            till.settle();
            look(&till, "a kitchen that is not reached");
            till.keys(&["shift+f5"]);
            till.see("role:button[/Garden by the pool, /]");
            till.settle();
            look(&till, "a table that is taken");
            till.keys(&["escape"]);
            till.settle();
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// A shop that uses all that can stand on a bill, and has a code for payments.
fn every_charge(till: &TestTill) {
    let code = "0002010102110216411111111111111126300012lk.lankaqr.0011000100200155204541153031445802LK5912NUWAN STORES6007COLOMBO6304CB8B";
    till.run(async {
        let all = api::app::settings_get(&till.services).await.unwrap();
        for (key, value) in [
            ("charges.service_ppm", serde_json::json!(100_000)),
            ("charges.levy_ppm", serde_json::json!(25_000)),
            ("cash.rounding_increment", serde_json::json!(100)),
            ("payments.qr_code", serde_json::json!(code)),
        ] {
            let now = all.iter().find(|s| s.key == key).unwrap().version;
            api::app::settings_update(&till.services, key.into(), value, now)
                .await
                .unwrap();
        }
    });
}

/// The words of a language, for finding a thing by its name.
fn says(language: &str, group: &str, key: &str) -> String {
    let file = format!("{}/locales/{}.json", env!("CARGO_MANIFEST_DIR"), &language[..2]);
    let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    all[group][key].as_str().unwrap().to_owned()
}

/// What to order, the VAT with a tax invoice, and a rate that changes on a day.
#[test]
fn the_owners_figures_fit_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            let mut look = |till: &TestTill, what: &str| {
                for p in misplaced(till, width, height).into_iter().chain(small(till)) {
                    problems.push(format!("{width}×{height} {language} {what}: {p}"));
                }
            };
            till.run(api::app::register_go_live(&till.services, OWNER_PIN.into()))
                .unwrap();
            till.run(api::cash::cash_session_open(&till.services, Money::from_minor(0)))
                .unwrap();
            till.settle();
            till.open_camera();
            till.show(&[("ean_13", TEA)]);
            till.keys(&["escape"]);
            till.settle();
            till.keys(&["f9"]);
            till.settle();
            till.keys(&["enter"]);
            till.see(&says(language, "checkout", "sale_completed"));
            till.keys(&["escape"]);
            till.settle();
            till.run(sold_to_a_business(&till.services));
            till.keys(&["shift+f6"]);
            till.settle();
            let order = says(language, "stock", "what_to_order");
            if width < 900.0 {
                till.press(&format!("role:combobox[{}]", says(language, "common", "stock")));
                till.settle();
                till.press(&format!("role:option[{order}]"));
            } else {
                till.press(&format!("role:tab[{order}]"));
            }
            till.see(&says(language, "stock", "take_the_list_along"));
            till.settle();
            look(&till, "what to order");
            if width < 760.0 {
                till.press(&format!("role:button[{}]", says(language, "shell", "more")));
            }
            till.press(&format!("role:button[{}]", says(language, "common", "reports")));
            till.see(&says(language, "reports", "payment_mix"));
            till.settle();
            if width < 900.0 {
                till.press(&format!("role:combobox[{}]", says(language, "common", "reports")));
                till.settle();
                till.press("role:option[VAT]");
            } else {
                till.press("role:tab[VAT]");
            }
            till.see(&says(language, "reports", "vat_on_what_you_sold"));
            till.settle();
            look(&till, "the VAT");
            till.keys(&["ctrl+,"]);
            till.settle();
            till.press(&says(language, "settings", "taxes"));
            till.see(&says(language, "server", "another_levy"));
            till.settle();
            look(&till, "a new rate");
        }
    }
    assert!(problems.is_empty(), "{}: {problems:#?}", problems.len());
}

/// The last sale gets a tax invoice; there is a supplier for the tea.
async fn sold_to_a_business(s: &pos_runtime::AppServices) {
    support::with_tax_number(s).await;
    let any = pos_runtime::dto::SalesFilterDto {
        from: None,
        to: None,
        receipt: None,
        cashier_user_id: None,
        tender: None,
    };
    let sales = api::sale::sales_list(s, any, None, None).await.unwrap();
    let buyer = "The Lanka Oriental Hotels and Resorts (Private) Limited";
    api::sale::tax_invoice_issue(
        s,
        sales.rows[0].sale_id,
        "114223344".into(),
        buyer.into(),
        vec!["1 Galle Face, Colombo 03".into()],
    )
    .await
    .unwrap();
    let tea = api::sale::catalog_search(s, "Ceylon tea".into(), 1)
        .await
        .unwrap();
    let draft = pos_runtime::dto::DocumentDraftDto {
        doc_type: pos_domain::stock_docs::DocumentType::Receipt,
        reason: None,
        supplier_name: Some("Uva Highlands Tea Distributors".into()),
        reference: None,
        note: None,
        lines: vec![pos_runtime::dto::DocumentLineInputDto {
            variant_id: tea[0].variant_id,
            quantity: pos_domain::Quantity::from_whole(1).unwrap(),
            unit_cost: Some(Money::from_minor(15_000)),
        }],
    };
    api::sale::inventory_post_document(s, draft).await.unwrap();
}

/// Its charts and cards have something to show only once real sales were made.
#[test]
fn a_day_at_a_glance_fits_the_device_in_every_language() {
    let mut problems = Vec::new();
    for (width, height) in [(360.0, 740.0), (820.0, 1180.0), (1180.0, 820.0)] {
        for language in ["en-LK", "si-LK", "ta-LK"] {
            let mut till = device(width, height, language);
            till.run(api::app::register_go_live(&till.services, OWNER_PIN.into()))
                .unwrap();
            till.run(api::cash::cash_session_open(&till.services, Money::from_minor(0)))
                .unwrap();
            till.settle();
            till.open_camera();
            till.show(&[("ean_13", TEA)]);
            till.keys(&["escape"]);
            till.settle();
            till.keys(&["f9"]);
            till.settle();
            till.keys(&["enter"]);
            till.see(&says(language, "checkout", "sale_completed"));
            till.keys(&["escape"]);
            till.settle();
            if width < 760.0 {
                till.press(&format!("role:button[{}]", says(language, "shell", "more")));
            }
            till.press(&format!("role:button[{}]", says(language, "common", "reports")));
            till.see(&says(language, "reports", "payment_mix"));
            till.settle();
            for p in misplaced(&till, width, height).into_iter().chain(small(&till)) {
                problems.push(format!("{width}×{height} {language}: {p}"));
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
    till.see("Ceylon tea 100\u{a0}g");
    till.press("Pay");
    till.see("Cash received (LKR)");
    back(&mut till);
    till.see("Ceylon tea 100\u{a0}g");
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

/// One receipt printer on a cable, which takes whatever is sent.
#[derive(Clone, Debug, Default)]
struct OnACable(std::sync::Arc<Mutex<Vec<u8>>>);

impl usb::UsbBus for OnACable {
    fn printers(&self) -> Result<Vec<usb::UsbPrinter>, usb::TransportError> {
        Ok(vec![usb::UsbPrinter {
            vendor_id: 0x04B8,
            product_id: 0x0E15,
            manufacturer: Some("EPSON".into()),
            product: Some("TM-T88V".into()),
            serial_number: None,
        }])
    }

    fn open(
        &self,
        _: &usb::UsbSettings,
        _: std::time::Duration,
    ) -> Result<Box<dyn usb::UsbPipe>, usb::TransportError> {
        Ok(Box::new(self.clone()))
    }
}

impl usb::UsbPipe for OnACable {
    fn answers(&self) -> bool {
        false
    }

    fn write(&mut self, bytes: &[u8], _: std::time::Duration) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn read(&mut self, _: usize, _: std::time::Duration) -> std::io::Result<Vec<u8>> {
        Ok(Vec::new())
    }
}

#[test]
fn a_usb_printer_is_found_set_up_and_printed_on() {
    let mut till = device(390.0, 844.0, "en-LK");
    let printer = OnACable::default();
    till.services.set_usb(std::sync::Arc::new(printer.clone()));
    till.keys(&["ctrl+,"]);
    till.settle();
    till.press("Devices");
    till.see("label:Set up Receipt printer");
    till.press("label:Set up Receipt printer");
    till.settle();
    // Looked for by itself.
    till.press("EPSON TM-T88V");
    till.settle();
    till.see("text:/Android asks whether Sale OS may use the printer.*/");
    till.press("Save printer");
    till.see("Saved. The next receipt prints here.");

    let kept = till.run(api::device::devices_list(&till.services)).unwrap();
    let config = &kept[0].config;
    assert_eq!(config["connection"]["kind"], "usb");
    assert_eq!(config["connection"]["vendorId"], 0x04B8);
    assert_eq!(config["profileId"], "TM-T88V");
    let printed = till.run(api::device::printer_test(&till.services));
    assert!(printed.is_ok(), "{printed:?}");
    assert!(!printer.0.lock().unwrap().is_empty());
}

#[test]
fn an_iphone_says_why_it_has_no_usb_printer() {
    let mut till = TestTill::stocked_with(At::Till, |config| {
        config.environment.os = Os::Ios;
        config.viewport = Size {
            width: px(390.0),
            height: px(844.0),
        };
    });
    till.keys(&["cmd+,"]);
    till.settle();
    till.press("Devices");
    till.see("label:Set up Receipt printer");
    till.press("label:Set up Receipt printer");
    till.see("text:/An iPhone or iPad prints on printers in the network only.*/");
}

/// A folder the system opens for the till, in memory.
#[derive(Clone, Debug, Default)]
struct Stick(std::sync::Arc<Mutex<std::collections::BTreeMap<String, Vec<u8>>>>);

impl PhoneFolder for Stick {
    fn choose(&self) -> Chosen {
        Box::pin(async {
            Ok(Some(Place {
                key: "stick".into(),
                name: "Kingston 32 GB".into(),
            }))
        })
    }

    fn files(&self, _: &Place) -> std::io::Result<Vec<FolderFile>> {
        let all = self.0.lock().unwrap();
        Ok(all
            .iter()
            .map(|(name, bytes)| FolderFile {
                name: name.clone(),
                size: bytes.len() as u64,
            })
            .collect())
    }

    fn put(&self, _: &Place, name: &str, from: &Path) -> std::io::Result<()> {
        let bytes = std::fs::read(from)?;
        self.0.lock().unwrap().insert(name.to_owned(), bytes);
        Ok(())
    }

    fn get(&self, _: &Place, name: &str, to: &Path) -> std::io::Result<()> {
        std::fs::write(to, &self.0.lock().unwrap()[name])
    }

    fn remove(&self, _: &Place, name: &str) -> std::io::Result<()> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

#[test]
fn a_phone_copies_its_backups_to_a_stick() {
    let mut till = device(390.0, 844.0, "en-LK");
    let stick = Stick::default();
    till.services.set_phone_folder(std::sync::Arc::new(stick.clone()));
    till.keys(&["ctrl+,"]);
    till.settle();
    till.press("Backups");
    till.see("No copy has left this till yet");
    till.see("text:/.*Android does not allow the Download folder.*/s");
    till.press("Choose a folder…");
    till.see("Kingston 32 GB");
    till.press("Back up now");
    till.until("a backup and its description", |_| {
        stick.0.lock().unwrap().len() == 2
    });
    let names: Vec<String> = stick.0.lock().unwrap().keys().cloned().collect();
    assert_eq!(names.len(), 2, "a backup and its description: {names:?}");
    till.see("text:/The last copy outside this till is from .*/");
    till.press("label:Actions for Kingston 32 GB");
    till.press("Read back and check");
    till.see("The copy was read back and is whole.");
    till.press("label:Actions for Kingston 32 GB");
    till.press("Stop copying");
    till.see("No copy has left this till yet");
}
