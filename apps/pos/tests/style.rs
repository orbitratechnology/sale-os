//! The rules of the design system that the compiler cannot check.
use std::path::Path;

fn sources(dir: &Path, into: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push((
                path.display().to_string(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
}

/// A bare `text(..)` has no colour of its own and stays black in the dark; `ui` has a text for
/// every use. Colours come from the theme's names.
#[test]
fn screens_use_the_set_for_texts_and_colours() {
    let mut files = Vec::new();
    for screens in ["src/till", "src/office"] {
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join(screens), &mut files);
    }
    assert!(!files.is_empty());
    for (file, source) in files {
        for (n, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            let bare = code.match_indices("text(").any(|(at, _)| {
                !code[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '.'))
            });
            assert!(!bare, "{file}:{}: a text of its own: {line}", n + 1);
            let raw = ["rgb(", "rgba(", "hsla(", "black()", "white()"];
            assert!(
                !raw.iter().any(|c| code.contains(c)),
                "{file}:{}: a raw colour: {line}",
                n + 1
            );
            assert!(
                !code.contains(".shadow_"),
                "{file}:{}: a shadow of its own, where `ui::Lift` has three: {line}",
                n + 1
            );
        }
    }
}

/// A screen says what a field is for (`ui::Holds`); the keyboard, what can be typed, how much of it
/// and what the system fills in follow from that. Nobody is left with a field that takes anything.
#[test]
fn fields_say_what_they_hold_and_set_none_of_it_themselves() {
    let mut files = Vec::new();
    for screens in ["src/till", "src/office"] {
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join(screens), &mut files);
    }
    for (file, source) in files {
        for (n, line) in source.lines().enumerate() {
            let own = [
                ".keyboard_type(",
                ".auto_capitalize(",
                ".max_length(",
                ".masked(",
                " input()",
            ];
            assert!(
                !own.iter().any(|c| line.contains(c)),
                "{file}:{}: a field of its own kind: {line}",
                n + 1
            );
        }
    }
}

/// What went wrong is told in the words of `locales`, and noted in fixed ones. What the system said
/// about it reaches neither: a log line never has anything filled in, only fields beside its words,
/// which a shop's computer leaves out.
#[test]
fn nothing_the_system_says_is_shown_or_filled_into_a_log_line() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for part in [
        "apps/pos/src",
        "crates/pos-application/src",
        "crates/pos-device-hw/src",
        "crates/pos-local-db/src",
        "crates/pos-runtime/src",
        "crates/pos-shop-server/src",
        "crates/pos-sync-http/src",
    ] {
        sources(&root.join(part), &mut files);
    }
    assert!(files.len() > 100);
    for (file, source) in files {
        for level in ["error!(", "warn!(", "info!(", "debug!("] {
            for (at, _) in source.match_indices(level) {
                let before = &source[..at];
                if !(before.ends_with("tracing::") || before.ends_with("log::")) {
                    continue;
                }
                let call = &source[at..];
                let call = &call[..call.find(");").map_or(call.len(), |end| end)];
                // The words are the last text of the call.
                let words = call.rsplit('"').nth(1).unwrap_or_default();
                assert!(
                    !words.contains('{'),
                    "{file}:{}: filled into a log line: {words}",
                    before.lines().count()
                );
            }
        }
        // `message` is an error's own text.
        if file.contains("apps/pos/src") || file.contains("apps\\pos\\src") {
            for (n, line) in source.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                let shown = ["e.message", "correlation_id.", "{e}"];
                assert!(
                    !shown.iter().any(|c| code.contains(c)) || code.contains("panic!"),
                    "{file}:{}: an error's own text: {line}",
                    n + 1
                );
            }
        }
    }
}

/// A browser has no `std` clock: asking for it stops the back office at its first page. What the
/// web shares with the till asks the engine (`nsh_core::time`).
#[test]
fn what_the_web_shares_asks_the_engine_for_the_time() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let till = Path::new("src").join("till").display().to_string();
    let shared: Vec<_> = files.iter().filter(|(file, _)| !file.contains(&till)).collect();
    assert!(shared.len() > 10 && shared.len() < files.len());
    for (file, source) in shared {
        for (n, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            let std_clock = ["Instant::now", "SystemTime", ".elapsed()"];
            assert!(
                !std_clock.iter().any(|c| code.contains(c))
                    && !(code.contains("std::time") && code.contains("Instant")),
                "{file}:{}: a clock browsers don't have: {line}",
                n + 1
            );
        }
    }
}
