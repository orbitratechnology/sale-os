//! Issued approvals waiting to be used (E05-T04).
//!
//! Tokens live only in memory: they last 120 s and a restart rightly voids them. Taking a
//! token removes it, so two commands can never both use one approval.

use crate::context::{AppError, ApprovalToken};
use pos_domain::{ApprovalId, Timestamp};
use std::collections::HashMap;
use std::sync::Mutex;

/// Unknown cards shown in a row, for the pause that follows too many. In memory like the tokens: a
/// restart forgets them, but guessing a card costs a slow hash each time anyway.
#[derive(Default, Clone, Copy)]
struct CardTries {
    failed: u32,
    until: Option<Timestamp>,
}

/// How long an approval stays usable.
pub const APPROVAL_TTL_MS: i64 = 120_000;

#[derive(Default)]
pub struct Approvals {
    tokens: Mutex<HashMap<ApprovalId, ApprovalToken>>,
    cards: Mutex<CardTries>,
}

impl Approvals {
    pub fn issue(&self, token: ApprovalToken) {
        self.lock().insert(token.id, token);
    }

    /// Removes and returns the token. Unknown, used or expired tokens give `APPROVAL_INVALID`.
    pub fn take(&self, id: ApprovalId, now: Timestamp) -> Result<ApprovalToken, AppError> {
        let mut tokens = self.lock();
        tokens.retain(|_, t| t.expires_at > now);
        tokens.remove(&id).ok_or(AppError::ApprovalInvalid(
            "the approval was already used or has expired",
        ))
    }

    /// Puts back a token whose command failed for another reason, so the cashier can retry.
    pub fn restore(&self, token: ApprovalToken) {
        self.issue(token);
    }

    /// Whether a card may be tried now; if not, from when.
    pub fn card_allowed(&self, now: Timestamp) -> Result<(), AppError> {
        match self.cards().until.filter(|u| *u > now) {
            Some(until) => Err(AppError::LockedOut {
                retry_at_ms: until.as_millis(),
            }),
            None => Ok(()),
        }
    }

    /// Counts a card nobody has. Returns how many in a row there were.
    pub fn card_failed(&self, now: Timestamp) -> u32 {
        let mut cards = self.cards();
        cards.failed = cards.failed.saturating_add(1);
        cards.until = pos_domain::staff::lockout_duration_ms(cards.failed)
            .map(|ms| Timestamp::from_millis(now.as_millis() + ms));
        cards.failed
    }

    pub fn card_known(&self) {
        *self.cards() = CardTries::default();
    }

    fn cards(&self) -> std::sync::MutexGuard<'_, CardTries> {
        self.cards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ApprovalId, ApprovalToken>> {
        // A panic while holding this lock cannot leave the map half-updated: recover it.
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_domain::{ApprovalScope, IdGenerator, Permission, UserId, UuidV7Generator};

    fn token(expires_ms: i64) -> ApprovalToken {
        let ids: &dyn IdGenerator = &UuidV7Generator;
        ApprovalToken {
            id: ApprovalId::generate(ids),
            approver: UserId::generate(ids),
            scope: ApprovalScope {
                permission: Permission::CartVoid,
                entity_id: "cart".into(),
                max_ppm: None,
            },
            expires_at: Timestamp::from_millis(expires_ms),
        }
    }

    #[test]
    fn a_token_is_single_use_and_expires() {
        let a = Approvals::default();
        let t = token(120_000);
        a.issue(t.clone());
        assert_eq!(a.take(t.id, Timestamp::from_millis(1)).unwrap(), t);
        assert!(matches!(
            a.take(t.id, Timestamp::from_millis(1)),
            Err(AppError::ApprovalInvalid(_))
        ));
        a.restore(t.clone());
        assert!(matches!(
            a.take(t.id, Timestamp::from_millis(120_000)),
            Err(AppError::ApprovalInvalid(_))
        ));
    }
}
