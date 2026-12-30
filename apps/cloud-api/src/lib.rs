//! The cloud API (ADR-028), in two parts that speak the same contract:
//!
//! - [`front`] answers at the edge. It signs owners in, checks every token's signature and
//!   hands a request to the business it is about.
//! - [`business`] answers for one business, beside that business's own database, and checks
//!   the caller against it.
//!
//! Where each runs is the host's concern: Cloudflare's in `apps/cloud-worker`, and [`local`]'s
//! for tests and development.

pub mod auth;
pub mod backups;
pub mod business;
pub mod catalog;
pub mod config;
pub mod devices;
pub mod extract;
pub mod front;
#[cfg(feature = "local")]
pub mod local;
mod nul_text;
mod problem;
pub mod reports;
mod stock;
pub mod sync;
#[cfg(feature = "local")]
pub mod web;

pub use business::Business;
pub use config::Config;
pub use front::Front;
pub use problem::Problem;
