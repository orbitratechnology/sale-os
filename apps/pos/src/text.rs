//! The app's languages (English, Sinhala, Tamil): `locales/<language>.json`.

use nsh_core::i18n::{Translations, set_locale};
use nsh_core::platform::Locale;
use nsh_core::prelude::{locale, locale_settings};
use nsh_core::storage::Storage;
use std::collections::HashMap;

/// Tag and own name of each language, in the order they are offered.
pub const LANGUAGES: [(&str, &str); 3] = [("en", "English"), ("si", "සිංහල"), ("ta", "தமிழ்")];

const FILES: [(&str, &str); 3] = [
    ("en", include_str!("../locales/en.json")),
    ("si", include_str!("../locales/si.json")),
    ("ta", include_str!("../locales/ta.json")),
];

/// Every language's text, by key (`area.what_it_says`).
///
/// # Panics
/// A locale file is not valid; the files are compiled in, and a test reads them.
pub fn catalogue() -> HashMap<String, HashMap<String, String>> {
    FILES
        .iter()
        .map(|(tag, json)| {
            let areas: HashMap<String, HashMap<String, String>> =
                serde_json::from_str(json).unwrap_or_else(|e| panic!("locales/{tag}.json: {e}"));
            let flat = areas
                .into_iter()
                .flat_map(|(area, texts)| texts.into_iter().map(move |(k, v)| (format!("{area}.{k}"), v)))
                .collect();
            ((*tag).to_owned(), flat)
        })
        .collect()
}

pub fn translations() -> Translations {
    Translations::from_map(catalogue())
}

/// Where this device keeps its language: a way of showing things, not shop data.
const KEPT: &str = "language";

/// The language shown now, one of [`LANGUAGES`].
pub fn current() -> &'static str {
    // As `t!` chooses: the first of the system's languages that there are texts in.
    let wanted = locale_settings().languages;
    wanted
        .iter()
        .find_map(|l| LANGUAGES.iter().map(|(t, _)| *t).find(|t| *t == l.language()))
        .unwrap_or_else(|| known(locale().language()))
}

fn known(tag: &str) -> &'static str {
    LANGUAGES
        .iter()
        .map(|(t, _)| *t)
        .find(|t| *t == tag)
        .unwrap_or("en")
}

/// Shows `tag` from now on, on this device.
pub fn choose(tag: &'static str) {
    set_locale(Locale::parse(tag));
    if let Err(e) = Storage::set_item(KEPT, tag) {
        log::warn!("the language was not kept: {e}");
    }
}

/// Shows the language someone chose here before; without one, the system's.
pub fn restore() {
    if let Some(tag) = Storage::get_item(KEPT) {
        set_locale(Locale::parse(known(&tag)));
    }
}
