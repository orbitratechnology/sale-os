//! Tells a scan from typing in a text field that has the keyboard. The field has already taken
//! the characters by then, so what it held before them is remembered and put back.

use super::detector::{Config, Detector, Key, Scan, Suffix};
use std::time::Instant;

/// The shortest code told apart in a field: "10" and Enter are what a person types quickly.
const SHORTEST: usize = 6;

/// A code that was typed into a field, and what the field held before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caught {
    pub scan: Scan,
    pub before: String,
}

/// The keys one field has taken since a person last paused.
#[derive(Debug)]
pub struct Burst {
    detector: Detector,
    began: Instant,
    before: String,
}

impl Default for Burst {
    fn default() -> Self {
        Self {
            detector: Detector::default(),
            began: Instant::now(),
            before: String::new(),
        }
    }
}

impl Burst {
    /// How the scanner is set up. A slow scanner's steady rhythm is also that of a person on the
    /// number pad, so in a field only speed counts.
    pub fn set_up(&mut self, config: Config) {
        let config = Config {
            slow_max_inter_key_ms: 0,
            min_length: config.min_length.max(SHORTEST),
            min_length_with_suffix: SHORTEST,
            ..config
        };
        if *self.detector.config() != config {
            self.detector = Detector::new(config);
        }
    }

    pub fn clear(&mut self) {
        self.detector.clear();
    }

    /// A key the field is about to take; `held` is what it holds.
    pub fn typed(&mut self, key: &str, held: impl FnOnce() -> String) {
        let at = self.now();
        let mut chars = key.chars();
        // A word an on-screen keyboard puts in at once, Backspace: a person.
        let (Some(c), None) = (chars.next(), chars.next()) else {
            if !matches!(key, "Enter" | "Tab") {
                self.detector.clear();
            }
            return;
        };
        self.detector.key(Key::Char(c), at);
        // The first of a burst, also where a pause ended the one before it.
        if self.detector.pending_len() == 1 {
            self.before = held();
        }
    }

    /// The field was left with Enter (`tab: false`) or Tab: the end of a scan where the scanner
    /// is set up to send it.
    pub fn ended(&mut self, tab: bool) -> Option<Caught> {
        let at = self.now();
        let wanted = if tab { Suffix::Tab } else { Suffix::Enter };
        if self.detector.config().suffix != wanted {
            // On some systems a field is left before it says that Enter was pressed.
            if !tab {
                self.detector.clear();
            }
            return None;
        }
        let key = if tab { Key::Tab } else { Key::Enter };
        self.found(|d| d.key(key, at).1.scan)
    }

    /// Nothing was typed for a while: the end of a scan where the scanner sends no key after it.
    pub fn silence(&mut self) -> Option<Caught> {
        let at = self.now();
        self.found(|d| d.idle(at).scan)
    }

    pub fn idle_ms(&self) -> i64 {
        self.detector.config().idle_timeout_ms
    }

    pub fn ends_by_silence(&self) -> bool {
        self.detector.config().suffix == Suffix::None
    }

    fn found(&mut self, end: impl FnOnce(&mut Detector) -> Option<Scan>) -> Option<Caught> {
        let scan = end(&mut self.detector)?;
        Some(Caught {
            scan,
            before: std::mem::take(&mut self.before),
        })
    }

    fn now(&self) -> i64 {
        i64::try_from(self.began.elapsed().as_millis()).unwrap_or(i64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn type_in(b: &mut Burst, held: &mut String, text: &str) {
        for c in text.chars() {
            let now = held.clone();
            b.typed(&c.to_string(), || now);
            held.push(c);
        }
    }

    #[test]
    fn a_code_is_told_from_what_was_there() {
        let mut b = Burst::default();
        b.set_up(Config::default());
        let mut held = "12".to_owned();
        type_in(&mut b, &mut held, "4791234567891");
        let caught = b.ended(false).unwrap();
        assert_eq!(
            (caught.scan.raw.as_str(), caught.before.as_str()),
            ("4791234567891", "12")
        );
        assert_eq!(b.ended(false), None, "once");
    }

    #[test]
    fn what_a_person_typed_first_is_kept() {
        let mut b = Burst::default();
        b.set_up(Config::default());
        let mut held = String::new();
        type_in(&mut b, &mut held, "4");
        std::thread::sleep(Duration::from_millis(400));
        type_in(&mut b, &mut held, "4791234567891");
        assert_eq!(b.ended(false).unwrap().before, "4");
    }

    #[test]
    fn short_amounts_words_and_slow_typing_are_a_persons() {
        let mut b = Burst::default();
        b.set_up(Config::default());
        let mut held = String::new();
        type_in(&mut b, &mut held, "1000");
        assert_eq!(b.ended(false), None);
        b.typed("Broken", String::new);
        assert_eq!(b.ended(false), None);
        for c in "123456".chars() {
            b.typed(&c.to_string(), String::new);
            std::thread::sleep(Duration::from_millis(60));
        }
        assert_eq!(b.ended(false), None);
    }

    #[test]
    fn the_scanners_own_ending_counts() {
        let mut b = Burst::default();
        let mut held = String::new();
        b.set_up(Config {
            suffix: Suffix::Tab,
            ..Config::default()
        });
        type_in(&mut b, &mut held, "4791234567891");
        assert_eq!(b.ended(false), None, "a person pressed Enter");
        type_in(&mut b, &mut held, "4791234567891");
        assert!(b.ended(true).is_some());
        b.set_up(Config {
            suffix: Suffix::None,
            ..Config::default()
        });
        type_in(&mut b, &mut held, "4791234567891");
        std::thread::sleep(Duration::from_millis(220));
        assert_eq!(b.silence().unwrap().scan.raw, "4791234567891");
    }
}
