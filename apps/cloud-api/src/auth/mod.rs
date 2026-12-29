//! Owner authentication (E16-T03): `/auth/signup`, `/auth/login`, the user token and the
//! extractors that require a token.

pub mod identity;
pub mod jwt;
pub mod password;
mod routes;
pub mod sign_in;

pub use routes::{UserPrincipal, bearer, routes};

/// Lifetime of a user token (seconds).
pub const USER_TOKEN_SECS: i64 = 15 * 60;

pub(crate) fn now_secs() -> i64 {
    pos_cloud_db::now_ms() / 1000
}
