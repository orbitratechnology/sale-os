//! EAN-13 (a UPC-A code is an EAN-13 that begins with 0) and EAN-8 barcodes as bars, for labels.
//! Encoding from the GS1 General Specifications, section 5.2: seven modules for each digit, set A
//! or B on the left (which of the two says the first digit of an EAN-13), set C on the right, with
//! guard bars at both ends and in the middle.

use pos_domain::catalog::gtin_check_digit;

/// Set A, by digit, seven modules, the first at the highest bit. Set C is its inverse, and set B is
/// set C read backwards.
const SET_A: [u8; 10] = [
    0b000_1101, 0b001_1001, 0b001_0011, 0b011_1101, 0b010_0011, 0b011_0001, 0b010_1111, 0b011_1011,
    0b011_0111, 0b000_1011,
];

/// Which left digits of an EAN-13 come from set B, by its first digit; the second digit at the
/// highest of six bits.
const FROM_B: [u8; 10] = [
    0b00_0000, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101, 0b01_0110,
    0b01_1010,
];

/// Quiet zone in modules: 11 left and 7 right for EAN-13, 7 and 7 for EAN-8.
pub const fn quiet(digits: usize) -> (usize, usize) {
    if digits == 13 { (11, 7) } else { (7, 7) }
}

/// The symbol of a barcode of 13 or 8 digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Left to right, `true` for a bar, without the quiet zones: 95 or 67.
    pub modules: Vec<bool>,
}

impl Symbol {
    /// `None` unless `code` is 13 or 8 digits with the right check digit.
    pub fn of(code: &str) -> Option<Self> {
        let d: Vec<u8> = code
            .bytes()
            .map(|b| b.is_ascii_digit().then(|| b - b'0'))
            .collect::<Option<_>>()?;
        let (body, check) = (d.get(..d.len().checked_sub(1)?)?, d.last()?);
        if !matches!(d.len(), 8 | 13) || gtin_check_digit(body) != *check {
            return None;
        }
        let (sets, digits) = if d.len() == 13 {
            (FROM_B[usize::from(d[0])], &d[1..])
        } else {
            (0, &d[..])
        };
        let half = digits.len() / 2;
        let mut modules = vec![true, false, true];
        let mut put = |pattern: u8| modules.extend((0..7).rev().map(|bit| pattern >> bit & 1 == 1));
        for (i, digit) in digits[..half].iter().enumerate() {
            let a = SET_A[usize::from(*digit)];
            let from_b = sets >> (half - 1 - i) & 1 == 1;
            // Set B: set C (the inverse of A) backwards, in seven bits.
            put(if from_b {
                (!a & 0x7F).reverse_bits() >> 1
            } else {
                a
            });
        }
        modules.extend([false, true, false, true, false]);
        let mut put = |pattern: u8| modules.extend((0..7).rev().map(|bit| pattern >> bit & 1 == 1));
        for digit in &digits[half..] {
            put(!SET_A[usize::from(*digit)] & 0x7F);
        }
        modules.extend([true, false, true]);
        Some(Self { modules })
    }

    /// The bars as (first module, width in modules, whether it is a guard, which stands lower).
    pub fn bars(&self) -> Vec<(usize, usize, bool)> {
        let n = self.modules.len();
        let guard = |at: usize| at < 3 || at >= n - 3 || (n / 2 - 2..=n / 2 + 2).contains(&at);
        let mut out: Vec<(usize, usize, bool)> = Vec::new();
        for (at, _) in self.modules.iter().enumerate().filter(|(_, bar)| **bar) {
            match out.last_mut() {
                Some((start, w, _)) if *start + *w == at => *w += 1,
                _ => out.push((at, 1, guard(at))),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(code: &str) -> String {
        Symbol::of(code)
            .unwrap()
            .modules
            .iter()
            .map(|b| if *b { '1' } else { '0' })
            .collect()
    }

    #[test]
    fn the_modules_are_those_of_the_standard() {
        // 4 006381 333931, worked by hand with the tables: the left half is A B A A B B.
        let by_hand = [
            "101", "0001101", "0100111", "0101111", "0111101", "0001001", "0110011", "01010", "1000010",
            "1000010", "1000010", "1110100", "1000010", "1100110", "101",
        ];
        assert_eq!(drawn("4006381333931"), by_hand.concat());
        assert_eq!(drawn("4006381333931").len(), 95);
        assert_eq!(drawn("96385074").len(), 67);
    }

    #[test]
    fn guards_stand_at_the_ends_and_in_the_middle() {
        for (code, guards) in [
            ("4006381333931", vec![0, 2, 46, 48, 92, 94]),
            ("96385074", vec![0, 2, 32, 34, 64, 66]),
        ] {
            let bars = Symbol::of(code).unwrap().bars();
            let at: Vec<usize> = bars.iter().filter(|b| b.2).map(|b| b.0).collect();
            assert_eq!(at, guards, "{code}");
        }
    }

    #[test]
    fn only_sound_codes_have_a_symbol() {
        for code in [
            "",
            "4006381333930",
            "400638133393",
            "ABCDEFGH",
            "96385075",
            "40063813339311",
        ] {
            assert!(Symbol::of(code).is_none(), "{code}");
        }
    }
}
