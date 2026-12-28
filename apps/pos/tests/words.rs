//! Every language has the same texts with the same blanks, and the code asks for none that is
//! missing.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn texts(tag: &str) -> BTreeMap<String, String> {
    fn walk(at: &str, value: &Value, into: &mut BTreeMap<String, String>) {
        match value {
            Value::Object(inside) => {
                for (k, v) in inside {
                    let key = if at.is_empty() {
                        k.clone()
                    } else {
                        format!("{at}.{k}")
                    };
                    walk(&key, v, into);
                }
            }
            Value::String(s) => {
                into.insert(at.to_owned(), s.clone());
            }
            other => panic!("{at} is not a text: {other}"),
        }
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("locales/{tag}.json"));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut found = BTreeMap::new();
    walk("", &file, &mut found);
    found
}

fn blanks(text: &str) -> BTreeSet<&str> {
    text.split("%{")
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn every_language_says_the_same_things() {
    let english = texts("en");
    for tag in ["si", "ta"] {
        let other = texts(tag);
        let missing: Vec<_> = english.keys().filter(|k| !other.contains_key(*k)).collect();
        let extra: Vec<_> = other.keys().filter(|k| !english.contains_key(*k)).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{tag}: missing {missing:?}, extra {extra:?}"
        );
        for (key, text) in &english {
            assert_eq!(blanks(text), blanks(&other[key]), "{tag}: {key}");
        }
    }
}

/// `t!("area.key", blank = ..)` calls in the sources, with where they are.
fn asked(dir: &Path, into: &mut Vec<(String, String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            asked(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            // Each call to the end of the file, as one may hold another.
            for (at, name) in source.match_indices("t!(") {
                // `format!(` and `assert!(` end the same way.
                if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let Some(rest) = source[at + name.len()..].trim_start().strip_prefix('"') else {
                    continue;
                };
                let Some((key, after)) = rest.split_once('"') else {
                    continue;
                };
                // The call's own arguments: up to the bracket that closes it.
                let mut depth = 0_i32;
                let end = after.find(|c| {
                    depth += i32::from(c == '(') - i32::from(c == ')');
                    depth < 0
                });
                into.push((
                    path.display().to_string(),
                    key.to_owned(),
                    after[..end.expect("the call is closed")].to_owned(),
                ));
            }
        }
    }
}

#[test]
fn every_text_the_code_asks_for_exists_with_its_blanks_filled() {
    let english = texts("en");
    let mut calls = Vec::new();
    asked(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut calls);
    assert!(calls.len() > 50, "the search found only {}", calls.len());
    for (file, key, given) in calls.iter().filter(|(_, k, _)| k.contains('.')) {
        let text = english
            .get(key)
            .unwrap_or_else(|| panic!("{file}: no text {key}"));
        for blank in blanks(text) {
            assert!(
                given.contains(&format!("{blank} =")),
                "{file}: {key} leaves %{{{blank}}} empty"
            );
        }
    }
}

/// A key is always written out in full, so a text whose key is nowhere is shown nowhere.
#[test]
fn no_text_is_left_over() {
    fn read(dir: &Path, into: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, into);
            } else {
                into.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = std::fs::read_to_string(app.join("nsh.json")).unwrap();
    read(&app.join("src"), &mut sources);
    let said: BTreeSet<&str> = sources.split('"').collect();
    let left: Vec<_> = texts("en")
        .into_keys()
        .filter(|k| !said.contains(k.as_str()))
        .collect();
    assert!(left.is_empty(), "nothing shows {left:?}");
}
