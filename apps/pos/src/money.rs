//! Amounts and quantities as text (ADR-001, ADR-002): whole-number arithmetic only. The runtime
//! computes every total; these functions show them and read what a person types.

use pos_domain::{Money, Quantity};

/// An amount with separators: 123456 minor units and two decimals are `1,234.56`.
pub fn amount(money: Money, exponent: u8) -> String {
    decimal(money.minor(), exponent)
}

/// `value` over 10^`scale`, with separators.
fn decimal(value: i64, scale: u8) -> String {
    let scale = usize::from(scale);
    let digits = format!("{:0>width$}", value.unsigned_abs(), width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let mut out = String::with_capacity(digits.len() * 2);
    if value < 0 {
        out.push('-');
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if scale > 0 {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// A typed non-negative decimal times 10^`scale`: `scaled("1.5", 3)` is 1500. Grouping commas
/// are fine (`1,250.00`), a lone comma is a decimal point (`12,5`). `None` for anything else.
fn scaled(input: &str, scale: usize) -> Option<i64> {
    let text: String = input.trim().chars().filter(|c| *c != ' ').collect();
    let text = if grouped(&text) {
        text.replace(',', "")
    } else {
        text.replacen(',', ".", 1)
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole)
        || !digits(fraction)
        || (whole.is_empty() && fraction.is_empty())
        || fraction.len() > scale
    {
        return None;
    }
    format!("{whole}{fraction:0<scale$}").parse().ok()
}

/// A typed amount, in a currency with `exponent` decimals.
pub fn typed_amount(input: &str, exponent: u8) -> Option<Money> {
    scaled(input, usize::from(exponent)).map(Money::from_minor)
}

/// A typed quantity, down to thousandths.
pub fn typed_quantity(input: &str) -> Option<Quantity> {
    scaled(input, 3).map(Quantity::from_milli)
}

/// Whether the commas separate thousands: groups of three before any point.
fn grouped(text: &str) -> bool {
    let whole = text.split('.').next().unwrap_or_default();
    let mut parts = whole.split(',');
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    !rest.is_empty()
        && (1..=3).contains(&first.len())
        && rest.iter().all(|p| p.len() == 3)
        && (rest.len() > 1 || text.contains('.') || first != "0")
}

/// A typed percentage in parts per million: `12.5` is 125,000. `None` above 100 %.
pub fn percent_to_ppm(input: &str) -> Option<u32> {
    let ppm = u32::try_from(scaled(input, 4)?).ok()?;
    (ppm <= 1_000_000).then_some(ppm)
}

/// `125000` parts per million is `12.5`.
pub fn ppm_to_percent(ppm: u32) -> String {
    trimmed(decimal(i64::from(ppm), 4)).replace(',', "")
}

/// `1.5`, `3` or `1,200`.
pub fn quantity(quantity: Quantity) -> String {
    trimmed(decimal(quantity.milli(), 3))
}

/// Nothing is left: zero, or sold below it.
pub fn none_left(quantity: Quantity) -> bool {
    !quantity.is_positive()
}

/// One whole unit more or fewer, never below one.
pub fn step(quantity: Quantity, delta: i64) -> Option<Quantity> {
    let next = quantity.milli().checked_add(delta.checked_mul(1000)?)?;
    Some(Quantity::from_milli(next.max(1000)))
}

fn trimmed(decimal: String) -> String {
    match decimal.contains('.') {
        true => decimal.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => decimal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn amounts_show_with_separators_and_stay_exact() {
        for (minor, exponent, shown) in [
            (123_456, 2, "1,234.56"),
            (0, 2, "0.00"),
            (5, 2, "0.05"),
            (-5, 2, "-0.05"),
            (0, 2, "0.00"),
            (123, 2, "1.23"),
            (1_234_567, 0, "1,234,567"),
            (123, 0, "123"),
            (1_234, 3, "1.234"),
            (900_719_925_474_099_300, 2, "9,007,199,254,740,993.00"),
        ] {
            assert_eq!(amount(Money::from_minor(minor), exponent), shown);
        }
    }

    #[test]
    fn typed_decimals_scale_without_rounding() {
        for (typed, scale, want) in [
            ("1.5", 3, Some(1500)),
            ("12,5", 3, Some(12500)),
            ("1,250.00", 2, Some(125000)),
            ("1,250", 2, Some(125000)),
            ("12,480,000", 2, Some(1248000000)),
            ("0,125", 3, Some(125)),
            (".5", 2, Some(50)),
            ("5.", 2, Some(500)),
            ("0", 2, Some(0)),
            ("1.234", 2, None),
            ("-1", 2, None),
            ("1e3", 2, None),
            ("99999999999999999999", 2, None),
            ("", 2, None),
            (".", 2, None),
            ("1.2.3", 3, None),
        ] {
            assert_eq!(scaled(typed, scale), want, "{typed}");
        }
    }

    #[test]
    fn percentages_and_quantities_round_trip() {
        assert_eq!(percent_to_ppm("12.5"), Some(125_000));
        assert_eq!(percent_to_ppm("100"), Some(1_000_000));
        assert_eq!(percent_to_ppm("100.1"), None);
        assert_eq!(ppm_to_percent(125_000), "12.5");
        assert_eq!(ppm_to_percent(1_000_000), "100");
        assert_eq!(quantity(Quantity::from_milli(1500)), "1.5");
        assert_eq!(quantity(Quantity::from_milli(3000)), "3");
        assert_eq!(quantity(Quantity::from_milli(-250)), "-0.25");
        assert_eq!(quantity(Quantity::from_milli(1200000)), "1,200");
    }

    #[test]
    fn stepping_never_goes_below_one() {
        let milli = Quantity::from_milli;
        assert_eq!(step(milli(2000), 1), Some(milli(3000)));
        assert_eq!(step(milli(1000), -1), Some(milli(1000)));
        assert_eq!(step(milli(1500), -1), Some(milli(1000)));
    }

    /// Rust computes every amount (`pos-domain` checks those); the screens only format them, and
    /// must print what the fixtures say.
    #[test]
    fn the_pricing_goldens_read_as_the_reference_prints_them() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pricing");
        let mut seen = 0;
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            for scenario in fixture["scenarios"].as_array().unwrap() {
                let Some(expected) = scenario["expect"].as_object() else {
                    continue;
                };
                let exponent = u8::try_from(scenario["currency"]["exponent"].as_u64().unwrap()).unwrap();
                let show = |minor: &Value| {
                    let minor = minor.as_str().unwrap().parse().unwrap();
                    Value::from(amount(Money::from_minor(minor), exponent))
                };
                for (name, shown) in expected["display"].as_object().unwrap() {
                    let list = |of: &str, part: &str| -> Value {
                        let all = expected[of].as_array().unwrap();
                        all.iter().map(|one| show(&one[part])).collect()
                    };
                    let actual = match name.as_str() {
                        "lineTotals" => list("lines", "total"),
                        "refunds" => list("returns", "refund"),
                        _ => show(
                            expected
                                .get(name)
                                .unwrap_or_else(|| &expected["settlement"][name]),
                        ),
                    };
                    assert_eq!(&actual, shown, "{} {name}", scenario["id"]);
                    seen += 1;
                }
            }
        }
        assert!(seen >= 200, "only {seen} amounts were found");
    }
}
