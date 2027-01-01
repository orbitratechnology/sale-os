//! What a field is for. It decides the keyboard a phone brings up, what can be typed at all, how
//! much of it, what the system may fill in, and what the field says when it is left half done. A
//! screen names what it asks for and sets none of this itself.

use crate::money;
use nsh_core::element::AutoFill;
use nsh_core::prelude::*;
use pos_domain::geo;
use std::cell::RefCell;

/// What a text field is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// What a thing is called: a product, a shop, a tax.
    Name(u32),
    /// A person's name.
    Person,
    Phone,
    Email,
    /// Lines of an address: so many, each at most this long.
    Lines(usize, usize),
    /// Words of any kind, such as a note.
    Words(u32),
    /// What is looked for in a list.
    Search,
    /// A number that is read out, not counted with: of a taxpayer, a card's last digits.
    Digits(u32),
    /// Letters and digits without spaces: a product's own code, a receipt's number.
    Code(u32),
    /// What a scanner reads, typed by hand.
    Barcode,
    /// The number on a staff card. It signs its owner in, so nobody reads it over a shoulder.
    Card,
    /// The code of a main till: twelve letters and digits, in threes of four.
    Groups(usize, usize),
    /// The owner's recovery key, group by group.
    Key,
    /// Only figures, four to eight, and never shown.
    Pin,
    /// A password there is, or one being chosen.
    Password {
        new: bool,
    },
    /// Where a printer is on the network.
    Host,
    /// Money, in a currency with so many decimals.
    Amount(u8),
    /// How much of something, down to thousandths.
    Quantity,
    /// The same, or what is taken away.
    Change,
    /// How many: a whole number, at most this.
    Count(u32),
    /// A share of a hundred.
    Percent,
}

/// The longest whole part of an amount or a quantity: nothing longer can be worked with.
const LONGEST_NUMBER: usize = 12;
/// How a picture code of ours begins.
const OURS: &str = "SALEOS:";
/// The longest code a barcode label holds.
const LONGEST_BARCODE: u32 = 64;

thread_local! {
    /// Where the shop is, for the example of a phone number.
    static HERE: RefCell<&'static str> = const { RefCell::new("") };
}

/// The shop's country, once it is known.
pub fn phones_of(country: &str) {
    if let Some(c) = geo::country(country) {
        HERE.with(|h| h.replace(c.phone));
    }
}

impl Holds {
    /// Whether it is a number that is worked with. It stands at the right, and no code is one.
    pub fn number(self) -> bool {
        matches!(
            self,
            Self::Amount(_) | Self::Quantity | Self::Change | Self::Count(_) | Self::Percent
        )
    }

    /// As much of `typed` as can be meant; the field shows nothing else.
    pub fn keeps(self, typed: &str) -> String {
        match self {
            // Our own picture codes say more than the letters under them, such as where the one is who
            // shows it. They come from a scanner or a camera, and stay as they are.
            Self::Groups(..) | Self::Key if typed.trim_start().starts_with(OURS) => typed.trim().to_owned(),
            Self::Name(_) | Self::Person | Self::Words(_) | Self::Search => {
                // No line break gets in, and nothing that cannot be seen.
                let text: String = typed.chars().filter(|c| !c.is_control()).collect();
                text.trim_start().to_owned()
            }
            Self::Lines(most, long) => typed
                .split('\n')
                .take(most)
                .map(|l| {
                    l.chars()
                        .filter(|c| !c.is_control())
                        .take(long)
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Phone => phone(typed),
            Self::Email => typed.chars().filter(|c| !c.is_whitespace()).collect(),
            Self::Digits(most) => digits(typed, most),
            Self::Pin => digits(typed, 8),
            Self::Code(_) => typed
                .chars()
                .filter(|c| !c.is_control() && !c.is_whitespace())
                .collect(),
            Self::Barcode | Self::Card => typed
                .chars()
                // A scale's and a parcel's label can hold a separator.
                .filter(|c| c.is_ascii_graphic() || matches!(c, ' ' | '\u{1d}'))
                .collect::<String>()
                .trim_start()
                .to_owned(),
            Self::Groups(each, of) => groups(typed, each, of),
            Self::Key => typed
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
                .map(|c| c.to_ascii_uppercase())
                .collect(),
            Self::Password { .. } => typed.chars().filter(|c| !c.is_control()).collect(),
            Self::Host => typed
                .chars()
                // A comma is what a number pad has for a point in some countries.
                .map(|c| if c == ',' { '.' } else { c })
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
                .collect(),
            Self::Amount(exponent) => number(typed, usize::from(exponent), false),
            Self::Quantity => number(typed, 3, false),
            Self::Change => number(typed, 3, true),
            Self::Count(most) => at_most(digits(typed, 9), |t| t.parse().is_ok_and(|n: u32| n <= most)),
            Self::Percent => at_most(number(typed, 4, false), |t| {
                t.ends_with('.') || money::percent_to_ppm(t).is_some()
            }),
        }
    }

    /// How it reads once it was left: an amount with its separators and decimals. Nothing where
    /// it stays as it was typed.
    pub fn settles(self, typed: &str) -> Option<String> {
        let settled = match self {
            Self::Amount(exponent) => money::amount(money::typed_amount(typed, exponent)?, exponent),
            Self::Quantity => money::quantity(money::typed_quantity(typed)?),
            Self::Name(_) | Self::Person | Self::Words(_) | Self::Email | Self::Phone | Self::Code(_) => {
                typed.trim_end().to_owned()
            }
            _ => return None,
        };
        (settled != typed).then_some(settled)
    }

    /// What is wrong with it once it was left. What is missing is the form's to say.
    pub fn wrong(self, typed: &str) -> Option<String> {
        let text = typed.trim();
        if text.is_empty() {
            return None;
        }
        match self {
            Self::Phone => {
                let n = text.bytes().filter(u8::is_ascii_digit).count();
                (!(5..=15).contains(&n)).then(|| t!("fields.that_phone_number_is_not_whole"))
            }
            Self::Email => (!is_email(text)).then(|| t!("fields.that_email_address_is_not_whole")),
            Self::Pin => (text.len() < 4).then(|| t!("fields.a_pin_has_4_to_8_digits")),
            Self::Groups(each, of) => {
                let n = text.chars().filter(char::is_ascii_alphanumeric).count();
                (n != each * of).then(|| t!("fields.the_code_has_n_characters", n = each * of))
            }
            Self::Host => (!is_host(text)).then(|| t!("fields.that_is_no_printers_address")),
            Self::Amount(exponent) => money::typed_amount(text, exponent)
                .is_none()
                .then(|| t!("fields.that_is_not_an_amount")),
            Self::Quantity => money::typed_quantity(text)
                .is_none()
                .then(|| t!("fields.that_is_not_a_number")),
            _ => None,
        }
    }

    /// What shows while nothing is typed.
    fn example(self) -> String {
        match self {
            Self::Phone => HERE.with(|h| h.borrow().to_string()),
            Self::Email => "name@example.com".to_owned(),
            Self::Amount(exponent) => money::amount(pos_domain::Money::ZERO, exponent),
            Self::Quantity | Self::Change | Self::Count(_) | Self::Percent => "0".to_owned(),
            Self::Groups(each, of) => vec!["X".repeat(each); of].join("-"),
            Self::Host => "192.168.1.50".to_owned(),
            Self::Pin => "••••".to_owned(),
            _ => String::new(),
        }
    }

    fn longest(self) -> Option<u32> {
        Some(match self {
            Self::Name(most) | Self::Words(most) | Self::Digits(most) | Self::Code(most) => most,
            Self::Person => 40,
            Self::Phone => 24,
            Self::Email => 254,
            Self::Lines(most, long) => u32::try_from(most * (long + 1)).unwrap_or(u32::MAX),
            Self::Key => 200,
            Self::Barcode | Self::Card => LONGEST_BARCODE,
            Self::Password { .. } => 128,
            Self::Host => 253,
            Self::Search => 100,
            // A mask takes the rest off itself: a longer paste can hold what is meant.
            _ => return None,
        })
    }

    fn keyboard(self) -> KeyboardType {
        match self {
            Self::Phone => KeyboardType::Phone,
            Self::Email => KeyboardType::Email,
            Self::Digits(_) | Self::Pin | Self::Count(_) | Self::Amount(0) => KeyboardType::Number,
            Self::Amount(_) | Self::Quantity | Self::Percent => KeyboardType::Decimal,
            // A minus stands on no keyboard for numbers alone.
            Self::Change | Self::Host => KeyboardType::NumbersAndPunctuation,
            _ => KeyboardType::Default,
        }
    }

    fn capitals(self) -> AutoCapitalize {
        match self {
            Self::Name(_) | Self::Person | Self::Lines(..) => AutoCapitalize::Words,
            Self::Words(_) => AutoCapitalize::Sentences,
            Self::Code(_) | Self::Groups(..) | Self::Key => AutoCapitalize::Characters,
            _ => AutoCapitalize::None,
        }
    }

    fn fills(self) -> AutoFill {
        match self {
            Self::Person => AutoFill::Name,
            Self::Phone => AutoFill::Tel,
            Self::Email => AutoFill::Email,
            Self::Lines(..) => AutoFill::StreetAddress,
            Self::Password { new: true } => AutoFill::NewPassword,
            Self::Password { new: false } => AutoFill::Password,
            // Nothing a system has kept of its user belongs in the others.
            _ => AutoFill::Off,
        }
    }

    /// Gives `input` all of this.
    pub(super) fn dress(self, input: Input) -> Input {
        let input = input
            .keyboard_type(self.keyboard())
            .auto_capitalize(self.capitals())
            // A name, a code or a figure is none the better for a guess; a note is.
            .auto_correct(matches!(self, Self::Words(_)))
            .auto_fill(self.fills())
            .placeholder(move || self.example())
            .masked(matches!(self, Self::Pin | Self::Card | Self::Password { .. }));
        let input = match self.longest() {
            Some(most) => input.max_length(most),
            None => input,
        };
        match self {
            Self::Lines(..) => input.multiline(true),
            Self::Groups(..) => input.font_family("monospace"),
            Self::Key => input.font_family("monospace").multiline(true),
            _ if self.number() => input.text_right().tabular_nums().select_text_on_focus(true),
            _ => input,
        }
    }
}

fn digits(typed: &str, most: u32) -> String {
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    typed.chars().filter(char::is_ascii_digit).take(most).collect()
}

/// Digits, spaces and brackets, with a plus only in front.
fn phone(typed: &str) -> String {
    let mut kept = String::new();
    for c in typed.trim_start().chars() {
        let fits = c.is_ascii_digit()
            || matches!(c, ' ' | '-' | '(' | ')') && !kept.is_empty() && !kept.ends_with(c)
            || c == '(' && kept.is_empty()
            || c == '+' && kept.is_empty();
        if fits {
            kept.push(c);
        }
    }
    kept
}

/// Figures with at most `decimals` after the point. Commas stay where somebody put them: they part
/// thousands, and a lone one is a point.
fn number(typed: &str, decimals: usize, signed: bool) -> String {
    let mut kept = String::new();
    let (mut whole, mut after, mut point) = (0, 0, false);
    for c in typed.chars() {
        match c {
            '0'..='9' if point && after < decimals => {
                after += 1;
                kept.push(c);
            }
            '0'..='9' if !point && whole < LONGEST_NUMBER => {
                whole += 1;
                kept.push(c);
            }
            '.' if !point && decimals > 0 => {
                point = true;
                kept.push(c);
            }
            ',' if !point && !kept.is_empty() && !kept.ends_with([',', '-']) => kept.push(c),
            '-' | '−' if signed && kept.is_empty() => kept.push('-'),
            _ => {}
        }
    }
    kept
}

/// Letters and digits in capitals, `each` to a group of `of`, with a dash between: what is typed
/// with or without them comes out the same.
fn groups(typed: &str, each: usize, of: usize) -> String {
    let all: Vec<char> = typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .take(each * of)
        .collect();
    all.chunks(each)
        .map(|g| g.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// The longest beginning of `text` that `fits`.
fn at_most(mut text: String, fits: impl Fn(&str) -> bool) -> String {
    while !text.is_empty() && !fits(&text) {
        text.pop();
    }
    text
}

/// Somebody at some place with a name of at least two parts.
pub fn is_email(text: &str) -> bool {
    let Some((who, at)) = text.rsplit_once('@') else {
        return false;
    };
    let parts: Vec<&str> = at.split('.').collect();
    !who.is_empty()
        && !who.contains('@')
        && parts.len() > 1
        && parts.iter().all(|p| !p.is_empty())
        && parts.last().is_some_and(|last| last.chars().count() > 1)
}

/// Four numbers up to 255, or a name.
fn is_host(text: &str) -> bool {
    if text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return text.parse::<std::net::Ipv4Addr>().is_ok();
    }
    text.split('.')
        .all(|p| !p.is_empty() && !p.starts_with('-') && !p.ends_with('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keeps(holds: Holds, all: &[(&str, &str)]) {
        for (typed, kept) in all {
            assert_eq!(holds.keeps(typed), *kept, "{holds:?}: {typed}");
            assert_eq!(holds.keeps(kept), *kept, "{holds:?}: {kept}, a second time");
        }
    }

    #[test]
    fn our_own_picture_codes_stay_whole() {
        let join = "SALEOS:JOIN:ABCD-EFGH-JKLM:47811:192.168.1.10,10.0.0.4";
        let key = "SALEOS:KEY:3F2A90BC7D1E";
        keeps(
            Holds::Groups(4, 3),
            &[(join, join), ("abcd efgh/jklm9", "ABCD-EFGH-JKLM")],
        );
        keeps(Holds::Key, &[(key, key), ("3f2a-90bc", "3F2A90BC")]);
    }

    #[test]
    fn letters_do_not_get_into_numbers() {
        keeps(
            Holds::Amount(2),
            &[
                ("12a.5", "12.5"),
                ("1,250.00", "1,250.00"),
                ("12.345", "12.34"),
                ("1.2.3", "1.23"),
                ("-5", "5"),
                ("Rs 99", "99"),
                (",5", "5"),
                ("1234567890123456", "123456789012"),
            ],
        );
        keeps(Holds::Amount(0), &[("12.5", "125"), ("1,200", "1,200")]);
        keeps(Holds::Quantity, &[("1.2345", "1.234"), ("2kg", "2")]);
        keeps(Holds::Change, &[("-2.5", "-2.5"), ("−3", "-3"), ("2-5", "25")]);
        keeps(
            Holds::Count(50),
            &[("12", "12"), ("500", "50"), ("51", "5"), ("1.5", "15")],
        );
        keeps(
            Holds::Percent,
            &[
                ("12.5", "12.5"),
                ("150", "15"),
                ("100", "100"),
                ("100.5", "100."),
                ("7%", "7"),
            ],
        );
    }

    #[test]
    fn masks_take_what_people_type_for_what_they_mean() {
        keeps(
            Holds::Phone,
            &[
                ("+94 77-123 4567", "+94 77-123 4567"),
                ("077abc1234567", "0771234567"),
                ("07+7", "077"),
                ("(011) 2345678", "(011) 2345678"),
            ],
        );
        keeps(
            Holds::Groups(4, 3),
            &[
                ("abcd efgh 1234", "ABCD-EFGH-1234"),
                ("abcde", "ABCD-E"),
                ("ABCD-", "ABCD"),
                ("abcdefgh12345", "ABCD-EFGH-1234"),
            ],
        );
        keeps(
            Holds::Pin,
            &[("12 34", "1234"), ("123456789", "12345678"), ("12a", "12")],
        );
        keeps(Holds::Email, &[(" kamal@ shop.lk ", "kamal@shop.lk")]);
        keeps(
            Holds::Host,
            &[("192,168.1 .5", "192.168.1.5"), ("till-printer", "till-printer")],
        );
        keeps(Holds::Code(40), &[("TEA 01\n", "TEA01")]);
        keeps(Holds::Name(60), &[("  Tea\nleaves ", "Tealeaves ")]);
        keeps(
            Holds::Lines(2, 6),
            &[("12 Galle Road\nColombo\n03", "12 Gal\nColomb"), ("a\n", "a\n")],
        );
    }

    #[test]
    fn what_was_left_reads_as_it_is_printed() {
        assert_eq!(Holds::Amount(2).settles("1250").as_deref(), Some("1,250.00"));
        assert_eq!(Holds::Amount(2).settles("1,250.00"), None);
        assert_eq!(Holds::Amount(2).settles("."), None);
        assert_eq!(Holds::Quantity.settles("1.50").as_deref(), Some("1.5"));
        assert_eq!(Holds::Name(60).settles("Tea ").as_deref(), Some("Tea"));
        assert_eq!(Holds::Percent.settles("12."), None);
    }

    #[test]
    fn addresses_are_told_from_slips() {
        for ok in ["a@b.lk", "kamal.perera@shop.example.com"] {
            assert!(is_email(ok), "{ok}");
        }
        for bad in ["a@b", "a@.lk", "@shop.lk", "a.lk", "a@b.", "a@@b.lk", "a@b.c"] {
            assert!(!is_email(bad), "{bad}");
        }
        for ok in ["192.168.1.50", "till-printer", "printer.local"] {
            assert!(is_host(ok), "{ok}");
        }
        for bad in ["192.168.1.300", "192.168.1", "printer.", "-a"] {
            assert!(!is_host(bad), "{bad}");
        }
    }
}
