//! A shop's own payment QR code, such as LankaQR, with the amount of a sale put in it.
//!
//! Banks give a shop one printed code that says who is paid (EMVCo "merchant-presented" QR). The
//! customer's bank app reads it and asks for an amount, which is where the mistakes are made. The same
//! code with the amount in it leaves nothing to type.
//!
//! The code is a list of fields: two digits of name, two of length (in characters), then the value. The
//! last one, 63, checks the others.

use crate::{Currency, ErrorCode, HasErrorCode, Money};

/// The longest code taken: a QR code that a phone still reads from a till's screen.
pub const MAX_CODE_LEN: usize = 512;
/// The longest a bill's reference may be.
pub const MAX_REFERENCE_LEN: usize = 25;

const FORMAT: u8 = 0;
const USE: u8 = 1;
const CURRENCY: u8 = 53;
const AMOUNT: u8 = 54;
/// Asks the customer for a tip, or adds one: the amount would no longer be the sale's.
const TIPS: std::ops::RangeInclusive<u8> = 55..=57;
const NAME: u8 = 59;
const CITY: u8 = 60;
const COUNTRY: u8 = 58;
const MORE: u8 = 62;
const CHECK: u8 = 63;
/// Within [`MORE`].
const BILL: u8 = 1;

#[derive(Copy, Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum QrError {
    #[error("this is not a payment QR code of a shop")]
    NotAPaymentCode,
    #[error("the code was not read whole")]
    Damaged,
    #[error("this code is for one payment only: it has an amount in it")]
    ForOnePayment,
    #[error("this code is for another currency")]
    OtherCurrency,
    #[error("an amount to pay is above zero")]
    Amount,
}

impl HasErrorCode for QrError {
    fn error_code(&self) -> ErrorCode {
        ErrorCode::ValidationFailed
    }
}

/// The shop's code, read and checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopCode {
    /// Every field but the check.
    fields: Vec<(u8, String)>,
}

impl ShopCode {
    /// Reads what a scanner or a camera gave.
    ///
    /// # Errors
    /// It is no such code, was read badly, or is for one payment or another currency than the shop's.
    pub fn parse(text: &str, currency: Currency) -> Result<Self, QrError> {
        let text = text.trim();
        if !text.starts_with("000201") || text.chars().count() > MAX_CODE_LEN {
            return Err(QrError::NotAPaymentCode);
        }
        let mut fields = fields(text).ok_or(QrError::Damaged)?;
        let Some((CHECK, check)) = fields.pop() else {
            return Err(QrError::Damaged);
        };
        let checked = text.len() - check.len();
        if !check.eq_ignore_ascii_case(&crc(&text.as_bytes()[..checked])) {
            return Err(QrError::Damaged);
        }
        let twice = |i: usize| fields[..i].iter().any(|f| f.0 == fields[i].0);
        if (0..fields.len()).any(twice) {
            return Err(QrError::Damaged);
        }
        let code = Self { fields };
        if code.name().is_empty() || !(2..=51).any(|to| code.field(to).is_some()) {
            return Err(QrError::NotAPaymentCode);
        }
        if code.field(AMOUNT).is_some() {
            return Err(QrError::ForOnePayment);
        }
        if code.field(CURRENCY).is_none() || code.field(CURRENCY) != numeric(currency) {
            return Err(QrError::OtherCurrency);
        }
        Ok(code)
    }

    /// Who is paid, as the customer's bank app shows it.
    pub fn name(&self) -> &str {
        self.field(NAME).unwrap_or_default().trim()
    }

    pub fn city(&self) -> &str {
        self.field(CITY).unwrap_or_default().trim()
    }

    /// A code of Sri Lanka's own scheme, which every bank app there reads.
    pub fn is_lanka_qr(&self) -> bool {
        self.field(COUNTRY) == Some("LK")
    }

    fn field(&self, id: u8) -> Option<&str> {
        self.fields.iter().find(|f| f.0 == id).map(|f| f.1.as_str())
    }

    /// The code for one payment of `amount`. `reference` comes back in the shop's statement, where
    /// the banks pass it on.
    ///
    /// # Errors
    /// The amount is not above zero, or does not fit.
    pub fn for_payment(&self, amount: Money, currency: Currency, reference: &str) -> Result<String, QrError> {
        if amount.minor() <= 0 || Some(numeric(currency)).flatten() != self.field(CURRENCY) {
            return Err(QrError::Amount);
        }
        let amount = plain(amount, currency.exponent);
        if amount.len() > 13 {
            return Err(QrError::Amount);
        }
        let mut out = String::new();
        let mut put = |id: u8, value: &str| {
            out.push_str(&format!("{id:02}{:02}{value}", value.chars().count()));
        };
        put(FORMAT, self.field(FORMAT).unwrap_or("01"));
        // "12": made for one payment, so an app does not keep it.
        put(USE, "12");
        let mut more = None;
        for (id, value) in &self.fields {
            match *id {
                FORMAT | USE | AMOUNT => {}
                id if TIPS.contains(&id) => {}
                MORE => more = Some(value.as_str()),
                CURRENCY => {
                    put(CURRENCY, value);
                    put(AMOUNT, &amount);
                }
                id if id < MORE => put(id, value),
                _ => {}
            }
        }
        let more = with_bill(more.unwrap_or_default(), reference);
        if !more.is_empty() {
            put(MORE, &more);
        }
        for (id, value) in self.fields.iter().filter(|f| f.0 > CHECK) {
            put(*id, value);
        }
        out.push_str(&format!("{CHECK}04"));
        let check = crc(out.as_bytes());
        Ok(out + &check)
    }
}

/// The additional data with the bill's reference in it; without it where that would not fit.
fn with_bill(more: &str, reference: &str) -> String {
    let reference: String = reference
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(MAX_REFERENCE_LEN)
        .collect();
    let mut kept = fields(more).unwrap_or_default();
    kept.retain(|f| f.0 != BILL);
    if !reference.is_empty() {
        kept.insert(0, (BILL, reference));
    }
    let whole: String = kept
        .iter()
        .map(|(id, value)| format!("{id:02}{:02}{value}", value.chars().count()))
        .collect();
    if whole.chars().count() > 99 {
        more.to_owned()
    } else {
        whole
    }
}

/// `None`: it does not add up.
fn fields(text: &str) -> Option<Vec<(u8, String)>> {
    let mut chars = text.chars();
    let two = |chars: &mut std::str::Chars<'_>| -> Option<Option<u8>> {
        let Some(a) = chars.next() else { return Some(None) };
        let b = chars.next()?;
        let digit = |c: char| c.to_digit(10).and_then(|d| u8::try_from(d).ok());
        Some(Some(digit(a)? * 10 + digit(b)?))
    };
    let mut out = Vec::new();
    while let Some(id) = two(&mut chars)? {
        let len = two(&mut chars)??;
        let value: String = chars.by_ref().take(usize::from(len)).collect();
        if len == 0 || value.chars().count() != usize::from(len) {
            return None;
        }
        out.push((id, value));
    }
    Some(out)
}

/// CRC-16/CCITT-FALSE, in four hexadecimal digits.
fn crc(bytes: &[u8]) -> String {
    let mut crc: u16 = 0xFFFF;
    for b in bytes {
        crc ^= u16::from(*b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x1021
            };
        }
    }
    format!("{crc:04X}")
}

/// `1234.50`: digits and a point, whatever the language.
fn plain(amount: Money, exponent: u8) -> String {
    let unit = 10_i64.pow(u32::from(exponent.min(4)));
    let (whole, part) = (amount.minor() / unit, amount.minor() % unit);
    if exponent == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{part:0width$}", width = usize::from(exponent))
    }
}

/// The three digits a currency has in such a code (ISO 4217), where these codes are in use.
fn numeric(currency: Currency) -> Option<&'static str> {
    Some(match currency.code.as_str() {
        "LKR" => "144",
        "INR" => "356",
        "BDT" => "050",
        "NPR" => "524",
        "PKR" => "586",
        "MVR" => "462",
        "SGD" => "702",
        "MYR" => "458",
        "THB" => "764",
        "IDR" => "360",
        "PHP" => "608",
        "VND" => "704",
        "KHR" => "116",
        "LAK" => "418",
        "HKD" => "344",
        "CNY" => "156",
        "TWD" => "901",
        "KRW" => "410",
        "JPY" => "392",
        "AED" => "784",
        "SAR" => "682",
        "BHD" => "048",
        "OMR" => "512",
        "KES" => "404",
        "TZS" => "834",
        "UGX" => "800",
        "GHS" => "936",
        "NGN" => "566",
        "ZAR" => "710",
        "BRL" => "986",
        "PEN" => "604",
        "COP" => "170",
        "USD" => "840",
        "EUR" => "978",
        "GBP" => "826",
        "AUD" => "036",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn lkr() -> Currency {
        Currency::from_iso("LKR").unwrap()
    }

    /// A shop's printed code, as a bank gives it.
    fn printed(more: &str) -> String {
        let body = format!(
            "00020101021126300012lk.lankaqr.001106001002001520454115303144\
             5802LK5912NUWAN STORES6007COLOMBO{more}6304"
        );
        let check = crc(body.as_bytes());
        body + &check
    }

    #[test]
    fn the_check_is_the_one_banks_use() {
        // The published check value of CRC-16/CCITT-FALSE.
        assert_eq!(crc(b"123456789"), "29B1");
        // The example of EMVCo's own specification, letters that take more than a byte included.
        let example = "00020101021229300012D156000000000510A93FO3230Q31280012D1560000000103081234567852044111580\
2CN5914BEST TRANSPORT6007BEIJING64200002ZH0104最佳运输0202北京540523.7253031565502016233030412340603***070\
8A60086670902ME91320016A0112233449988770708123456786304";
        assert_eq!(crc(example.as_bytes()), "A13A");
        let whole = format!("{example}A13A");
        assert_eq!(fields(&whole).unwrap().len(), 15);
        let yuan = Currency::from_iso("CNY").unwrap();
        // It has an amount in it.
        assert_eq!(ShopCode::parse(&whole, yuan), Err(QrError::ForOnePayment));
    }

    #[test]
    fn a_shops_code_says_who_is_paid() {
        let code = ShopCode::parse(&format!("  {}\n", printed("")), lkr()).unwrap();
        assert_eq!((code.name(), code.city()), ("NUWAN STORES", "COLOMBO"));
    }

    #[test]
    fn a_payment_has_the_amount_and_the_reference_and_nothing_to_type() {
        // It asks for a tip, and prompts for a bill number.
        let mut code = ShopCode::parse(&printed("62200103***0709TERMINAL1"), lkr()).unwrap();
        code.fields.push((55, "01".into()));
        let made = code
            .for_payment(Money::from_minor(39_463), lkr(), "R01-7F3A2C")
            .unwrap();
        let f = fields(&made).unwrap();
        let get = |id: u8| f.iter().find(|f| f.0 == id).map(|f| f.1.as_str());
        assert_eq!((get(1), get(54), get(55)), (Some("12"), Some("394.63"), None));
        assert_eq!(get(62), Some("0110R01-7F3A2C0709TERMINAL1"));
        // Who is paid is as it was.
        assert_eq!((get(26), get(59)), (code.field(26), code.field(59)));
        // It reads back, for one payment.
        assert_eq!(ShopCode::parse(&made, lkr()), Err(QrError::ForOnePayment));
        assert!(made.ends_with(&crc(&made.as_bytes()[..made.len() - 4])));
    }

    #[test]
    fn what_is_no_shops_code_is_refused() {
        let good = printed("");
        let not = |t: &str| ShopCode::parse(t, lkr()).unwrap_err();
        assert_eq!(not("4791234567891"), QrError::NotAPaymentCode);
        assert_eq!(not("https://example.com"), QrError::NotAPaymentCode);
        // Read badly: a character lost, or another.
        assert_eq!(not(&good[..good.len() - 1]), QrError::Damaged);
        assert_eq!(not(&good.replace("NUWAN", "NUVAN")), QrError::Damaged);
        let rupees = Currency::from_iso("INR").unwrap();
        assert_eq!(ShopCode::parse(&good, rupees), Err(QrError::OtherCurrency));
        let code = ShopCode::parse(&good, lkr()).unwrap();
        for none in [0, -100] {
            assert_eq!(
                code.for_payment(Money::from_minor(none), lkr(), ""),
                Err(QrError::Amount)
            );
        }
    }

    proptest! {
        #[test]
        fn any_amount_is_written_exactly(minor in 1_i64..99_999_999_999) {
            let code = ShopCode::parse(&printed(""), lkr()).unwrap();
            let made = code.for_payment(Money::from_minor(minor), lkr(), "R01-1").unwrap();
            let amount = fields(&made).unwrap().into_iter().find(|f| f.0 == AMOUNT).unwrap().1;
            let (whole, part) = amount.split_once('.').unwrap();
            prop_assert_eq!(part.len(), 2);
            prop_assert_eq!(whole.parse::<i64>().unwrap() * 100 + part.parse::<i64>().unwrap(), minor);
        }

        #[test]
        fn nothing_a_scanner_reads_makes_it_fall_over(text in "(000201)?[0-9A-Zක-ෆ]{0,60}") {
            let _ = ShopCode::parse(&text, lkr());
        }
    }
}
