//! The cloud's data (ADR-028). Each business has a SQLite database of its own (a Durable
//! Object on Cloudflare); a small shared [`directory`] (D1) says who the owners are and which
//! business each one has. The queries here see neither: they run on [`Sql`] and [`Shared`],
//! which Cloudflare provides live and [`local`] provides for tests and development.

pub mod backups;
pub mod business;
pub mod directory;
pub mod facts;
pub mod limits;
#[cfg(feature = "local")]
pub mod local;
pub mod master;
pub mod reports;
pub mod schema;
mod sql;
pub mod sync;

pub use sql::{DbError, Row, Shared, Sql, Value, check, now_ms, transaction};
