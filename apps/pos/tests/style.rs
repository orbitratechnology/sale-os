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
