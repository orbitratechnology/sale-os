//! Countries, currencies and time zones to choose from, in the language of the app. Nobody types a
//! code: they are kept in the codes of the standards, which only the lists know.

use crate::text;
use nsh_base::SelectItem;
use nsh_core::prelude::*;
use pos_domain::{Currency, geo};
use std::collections::HashMap;
use std::sync::OnceLock;

/// What there is a name for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Country,
    Currency,
    Zone,
}

/// English, Sinhala and Tamil, as [`text::LANGUAGES`] has them.
type Names = [&'static str; 3];

fn names() -> &'static HashMap<(Kind, &'static str), Names> {
    static NAMES: OnceLock<HashMap<(Kind, &'static str), Names>> = OnceLock::new();
    NAMES.get_or_init(|| {
        include_str!("places.tsv")
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\t');
                let kind = match parts.next()? {
                    "country" => Kind::Country,
                    "currency" => Kind::Currency,
                    "zone" => Kind::Zone,
                    _ => return None,
                };
                let code = parts.next()?;
                Some(((kind, code), [parts.next()?, parts.next()?, parts.next()?]))
            })
            .collect()
    })
}

fn all_names(kind: Kind, code: &str) -> Option<Names> {
    names().get(&(kind, code)).copied()
}

/// The name in the app's language; the code where there is none.
fn name(kind: Kind, code: &str) -> String {
    let at = text::LANGUAGES
        .iter()
        .position(|(tag, _)| *tag == text::current())
        .unwrap_or_default();
    all_names(kind, code).map_or_else(|| code.to_owned(), |n| n[at].to_owned())
}

pub fn country(code: &str) -> String {
    name(Kind::Country, code)
}

/// "Sri Lankan Rupee (LKR)".
pub fn currency(code: &str) -> String {
    format!("{} ({code})", name(Kind::Currency, code))
}

/// "Colombo (UTC+5:30)". Some countries have more than one clock, and the city says which.
pub fn zone(zone: &str) -> String {
    let city = name(Kind::Zone, geo::zone_today(zone));
    match crate::clock::offset_of(zone) {
        Some(offset) => format!("{city} ({offset})"),
        None => city,
    }
}

/// One thing in a list: it is found by its name in any language, and by its code.
fn item(kind: Kind, code: &'static str, title: String) -> SelectItem {
    let words = all_names(kind, code).into_iter().flatten().chain([code]);
    SelectItem::new(code, title).keywords(words.map(SharedString::from).collect::<Vec<_>>())
}

fn sorted(mut all: Vec<SelectItem>) -> Vec<SelectItem> {
    all.sort_by_key(|i| i.title.to_lowercase());
    all
}

pub fn countries() -> Vec<SelectItem> {
    sorted(
        geo::COUNTRIES
            .iter()
            .filter(|c| !c.zones.is_empty() && !c.currency.is_empty())
            .map(|c| item(Kind::Country, c.code, country(c.code)))
            .collect(),
    )
}

pub fn currencies() -> Vec<SelectItem> {
    sorted(
        Currency::all()
            .map(|code| item(Kind::Currency, code, currency(code)))
            .collect(),
    )
}

/// Those of `country` first, and then those of the whole world.
pub fn zones(country: &str) -> Vec<SelectItem> {
    let mine = geo::country(country).map_or(&[][..], |c| c.zones);
    let here = mine.iter().map(|z| item(Kind::Zone, z, zone(z)));
    let others = geo::COUNTRIES
        .iter()
        .flat_map(|c| c.zones)
        .filter(|z| !mine.contains(z))
        .map(|z| item(Kind::Zone, z, zone(z)))
        .collect();
    here.chain(sorted(others)).collect()
}

/// What can be told from where the device is: its country and its time zone.
pub fn of_this_device() -> (&'static str, String) {
    let zone = geo::zone_today(locale_settings().time_zone.as_str()).to_owned();
    // The clock is set by where the shop is; the language is often that of another country.
    let country = geo::country_of_zone(&zone)
        .or_else(|| geo::country(&locale().region()?.to_ascii_uppercase()))
        .map_or("", |c| c.code);
    (country, zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_that_can_be_chosen_has_a_name_in_every_language() {
        for c in geo::COUNTRIES.iter().filter(|c| !c.zones.is_empty()) {
            assert!(all_names(Kind::Country, c.code).is_some(), "{}", c.code);
            for z in c.zones {
                assert!(all_names(Kind::Zone, z).is_some(), "{z}");
            }
        }
        for code in Currency::all() {
            assert!(all_names(Kind::Currency, code).is_some(), "{code}");
        }
        for ((_, code), all) in names() {
            assert!(all.iter().all(|n| !n.trim().is_empty()), "{code}");
        }
        assert_eq!(
            all_names(Kind::Country, "LK"),
            Some(["Sri Lanka", "ශ්‍රී ලංකාව", "இலங்கை"])
        );
    }
}
