//! Cash sessions (E15-T02, DER-001): a drawer opened with a float and closed with a count.
//!
//! What should be in the drawer is the float plus the cash kept from sales (the amount
//! applied to each sale: what was handed over less the change given) less the cash paid
//! out as refunds, and what was moved in or out without a sale. The difference between the
//! count and that is the variance.

use crate::settlement::TenderKind;
use crate::{CashMovementId, CashSessionId, Money, PaymentCorrectionId, SaleId, TenderId, Timestamp, UserId};
use serde::{Deserialize, Serialize};

/// Per tender kind: how many and how much.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TenderTotal {
    pub kind: TenderKind,
    pub count: u32,
    pub amount: Money,
}

/// Cash that moves without a sale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum MovementKind {
    /// Taken to the safe while the drawer stays open, so that it never holds much.
    Drop,
    /// Put in, such as change from the bank.
    PaidIn,
    /// Paid out, such as to a supplier.
    PaidOut,
}

impl MovementKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Drop => "drop",
            Self::PaidIn => "paid_in",
            Self::PaidOut => "paid_out",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        use strum::IntoEnumIterator;
        Self::iter().find(|k| k.as_str() == code)
    }
}

/// Per kind of movement: how many and how much.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovementTotal {
    pub kind: MovementKind,
    pub count: u32,
    pub amount: Money,
}

/// The longest reason, in characters.
pub const LONGEST_REASON: usize = 200;
/// More than a drawer ever holds, and little enough that no sum of them overflows.
const MOST_AT_ONCE: i64 = 1_000_000_000_000;

/// One movement, as recorded and synced (`cash_session.movement` v1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashMovement {
    pub id: CashMovementId,
    pub session_id: CashSessionId,
    pub kind: MovementKind,
    pub amount: Money,
    pub reason: Option<String>,
    pub made_by: UserId,
    pub approved_by: Option<UserId>,
    pub made_at: Timestamp,
}

impl CashMovement {
    /// What it says of itself is acceptable: an amount, and a reason where money comes from or
    /// goes to someone outside the shop.
    pub fn check(
        kind: MovementKind,
        amount: Money,
        reason: Option<&str>,
    ) -> Result<Option<String>, CashError> {
        if amount.minor() <= 0 {
            return Err(CashError::NoAmount);
        }
        if amount.minor() > MOST_AT_ONCE {
            return Err(CashError::Overflow);
        }
        let reason = reason.map(str::trim).filter(|r| !r.is_empty());
        match reason {
            Some(r) if r.chars().count() > LONGEST_REASON => Err(CashError::ReasonTooLong),
            None if kind != MovementKind::Drop => Err(CashError::NoReason),
            _ => Ok(reason.map(str::to_owned)),
        }
    }
}

/// A payment that was recorded as one kind and was another: "Cash" pressed for a card (POS-018).
/// The sale stays as it was recorded. This stands beside it, and from then on the payment counts as
/// what it was: in the drawer, the reports and the lists. Also the shared form
/// (`sale.payment_corrected` v1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentCorrection {
    pub id: PaymentCorrectionId,
    pub sale_id: SaleId,
    pub tender_id: TenderId,
    /// What it counted as until now.
    pub from: TenderKind,
    pub to: TenderKind,
    /// The whole payment, always.
    pub amount: Money,
    /// From the slip of the machine that took it.
    pub reference: Option<String>,
    pub made_by: UserId,
    pub approved_by: Option<UserId>,
    pub made_at: Timestamp,
}

/// What the card machine or the bank's app says was taken, beside what the till has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckedTotal {
    pub kind: TenderKind,
    pub counted: Money,
    pub expected: Money,
}

impl CheckedTotal {
    /// counted − expected, as for cash.
    ///
    /// # Errors
    /// Out of range.
    pub fn variance(&self) -> Result<Money, CashError> {
        variance(self.counted, self.expected)
    }
}

/// What happened during a session, from the recorded sales and returns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTotals {
    pub sales_count: u32,
    /// Sum of sale totals (what customers were charged).
    pub sales_total: Money,
    pub tax_total: Money,
    /// Line and order discounts together.
    pub discount_total: Money,
    pub rounding_total: Money,
    /// Amounts applied to sales, by tender kind (cash net of change).
    pub tenders: Vec<TenderTotal>,
    pub returns_count: u32,
    pub refunds_total: Money,
    pub refunds: Vec<TenderTotal>,
    /// Cash moved without a sale. Left out where there was none, as in sessions from before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movements: Vec<MovementTotal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CashError {
    #[error("the amount is too large")]
    Overflow,
    #[error("an amount of cash cannot be negative")]
    Negative,
    #[error("say how much cash is moved")]
    NoAmount,
    #[error("say what the money is for")]
    NoReason,
    #[error("a reason is at most {LONGEST_REASON} characters")]
    ReasonTooLong,
    #[error("cash is counted, and each other way to pay is checked once")]
    CheckedTwice,
}

impl SessionTotals {
    fn of(list: &[TenderTotal], kind: TenderKind) -> Result<Money, CashError> {
        list.iter()
            .filter(|t| t.kind == kind)
            .try_fold(Money::ZERO, |a, t| a.checked_add(t.amount))
            .map_err(|_| CashError::Overflow)
    }

    /// Cash kept from sales: handed over less change.
    pub fn cash_in(&self) -> Result<Money, CashError> {
        Self::of(&self.tenders, TenderKind::Cash)
    }

    /// Cash paid out as refunds.
    pub fn cash_out(&self) -> Result<Money, CashError> {
        Self::of(&self.refunds, TenderKind::Cash)
    }

    /// What was taken in this way, less what went back.
    ///
    /// # Errors
    /// Out of range.
    pub fn kept(&self, kind: TenderKind) -> Result<Money, CashError> {
        Self::of(&self.tenders, kind)?
            .checked_sub(Self::of(&self.refunds, kind)?)
            .map_err(|_| CashError::Overflow)
    }

    /// The totals read off the card machine and the bank's app, beside the till's own.
    ///
    /// # Errors
    /// Cash, or a way to pay named twice.
    pub fn check(&self, read: &[(TenderKind, Money)]) -> Result<Vec<CheckedTotal>, CashError> {
        read.iter()
            .enumerate()
            .map(|(i, &(kind, counted))| {
                if kind.is_cash() || read[..i].iter().any(|(k, _)| *k == kind) {
                    return Err(CashError::CheckedTwice);
                }
                Ok(CheckedTotal {
                    kind,
                    counted,
                    expected: self.kept(kind)?,
                })
            })
            .collect()
    }

    /// How much was moved in this way.
    pub fn moved(&self, kind: MovementKind) -> Result<Money, CashError> {
        self.movements
            .iter()
            .filter(|m| m.kind == kind)
            .try_fold(Money::ZERO, |a, m| a.checked_add(m.amount))
            .map_err(|_| CashError::Overflow)
    }

    /// float + cash kept from sales − cash refunds + paid in − paid out − taken to the safe.
    pub fn expected_cash(&self, float: Money) -> Result<Money, CashError> {
        let comes = [self.cash_in()?, self.moved(MovementKind::PaidIn)?];
        let goes = [
            self.cash_out()?,
            self.moved(MovementKind::PaidOut)?,
            self.moved(MovementKind::Drop)?,
        ];
        let all = comes.iter().try_fold(float, |a, m| a.checked_add(*m));
        goes.iter()
            .try_fold(all.map_err(|_| CashError::Overflow)?, |a, m| a.checked_sub(*m))
            .map_err(|_| CashError::Overflow)
    }
}

/// A float or a count: never negative.
pub fn cash_amount(m: Money) -> Result<Money, CashError> {
    if m.minor() < 0 {
        Err(CashError::Negative)
    } else {
        Ok(m)
    }
}

/// counted − expected: positive is over, negative is short.
pub fn variance(counted: Money, expected: Money) -> Result<Money, CashError> {
    counted.checked_sub(expected).map_err(|_| CashError::Overflow)
}

impl crate::HasErrorCode for CashError {
    fn error_code(&self) -> crate::ErrorCode {
        crate::ErrorCode::ValidationFailed
    }
}

/// The `cash_session.opened` v1 payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedSession {
    pub id: CashSessionId,
    pub opened_by: UserId,
    pub opened_at: Timestamp,
    pub opening_float: Money,
    pub business_date: crate::time::BusinessDate,
}

/// The `cash_session.closed` v1 payload. `expected` and `variance` are what the store
/// recomputed inside the closing transaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedSession {
    pub id: CashSessionId,
    pub closed_by: UserId,
    pub closed_at: Timestamp,
    pub opening_float: Money,
    pub counted: Money,
    pub expected: Money,
    pub variance: Money,
    pub totals: SessionTotals,
    pub note: Option<String>,
    /// Ways to pay checked against the card machine and the bank's app. Left out where none was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked: Vec<CheckedTotal>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(kind: TenderKind, count: u32, minor: i64) -> TenderTotal {
        TenderTotal {
            kind,
            count,
            amount: Money::from_minor(minor),
        }
    }

    #[test]
    fn expected_is_float_plus_cash_kept_less_cash_refunds() {
        // Float 100.00. Cash sales 12.50 and 7.30 (net of change), a card sale 20.00, a split
        // 5.00 card + 3.00 cash; refunds 2.50 cash and 4.00 to a card.
        let totals = SessionTotals {
            tenders: vec![
                t(TenderKind::Cash, 3, 1250 + 730 + 300),
                t(TenderKind::CardExternal, 2, 2000 + 500),
            ],
            refunds: vec![t(TenderKind::Cash, 1, 250), t(TenderKind::CardExternal, 1, 400)],
            ..SessionTotals::default()
        };
        let expected = totals.expected_cash(Money::from_minor(10_000)).unwrap();
        assert_eq!(expected.minor(), 10_000 + 1250 + 730 + 300 - 250);
        assert_eq!(
            variance(Money::from_minor(12_000), expected).unwrap().minor(),
            -30
        );
        assert_eq!(variance(Money::from_minor(12_100), expected).unwrap().minor(), 70);
        assert_eq!(cash_amount(Money::from_minor(-1)), Err(CashError::Negative));
        assert!(
            SessionTotals::default()
                .expected_cash(Money::from_minor(i64::MAX))
                .is_ok()
        );
        let huge = SessionTotals {
            tenders: vec![t(TenderKind::Cash, 1, i64::MAX)],
            ..SessionTotals::default()
        };
        assert_eq!(huge.expected_cash(Money::from_minor(1)), Err(CashError::Overflow));
        let two = SessionTotals {
            tenders: vec![t(TenderKind::Cash, 1, i64::MAX), t(TenderKind::Cash, 1, 1)],
            ..SessionTotals::default()
        };
        assert_eq!(two.cash_in(), Err(CashError::Overflow));
    }

    #[test]
    fn cash_moved_without_a_sale_counts() {
        let m = |kind, count, minor| MovementTotal {
            kind,
            count,
            amount: Money::from_minor(minor),
        };
        let totals = SessionTotals {
            tenders: vec![t(TenderKind::Cash, 3, 9_000)],
            refunds: vec![t(TenderKind::Cash, 1, 250)],
            movements: vec![
                m(MovementKind::Drop, 2, 8_000),
                m(MovementKind::PaidIn, 1, 500),
                m(MovementKind::PaidOut, 1, 120),
            ],
            ..SessionTotals::default()
        };
        let expected = totals.expected_cash(Money::from_minor(5_000)).unwrap();
        assert_eq!(expected.minor(), 5_000 + 9_000 - 250 + 500 - 120 - 8_000);
        // A session from before there were movements reads and is written as it was.
        let old = serde_json::to_value(SessionTotals::default()).unwrap();
        assert!(old.get("movements").is_none(), "{old}");
        assert_eq!(
            serde_json::from_value::<SessionTotals>(old).unwrap(),
            SessionTotals::default()
        );
    }

    #[test]
    fn a_movement_says_how_much_and_why() {
        let check = |kind, minor, why| CashMovement::check(kind, Money::from_minor(minor), why);
        assert_eq!(check(MovementKind::Drop, 100, None), Ok(None));
        assert_eq!(
            check(MovementKind::Drop, 100, Some(" safe ")),
            Ok(Some("safe".into()))
        );
        assert_eq!(
            check(MovementKind::PaidOut, 100, Some("  ")),
            Err(CashError::NoReason)
        );
        assert_eq!(check(MovementKind::PaidIn, 100, None), Err(CashError::NoReason));
        assert_eq!(check(MovementKind::Drop, 0, None), Err(CashError::NoAmount));
        assert_eq!(
            check(MovementKind::Drop, i64::MAX, None),
            Err(CashError::Overflow)
        );
        assert_eq!(
            check(MovementKind::Drop, 1, Some(&"x".repeat(201))),
            Err(CashError::ReasonTooLong)
        );
        for kind in [MovementKind::Drop, MovementKind::PaidIn, MovementKind::PaidOut] {
            assert_eq!(MovementKind::from_code(kind.as_str()), Some(kind));
        }
    }
}
