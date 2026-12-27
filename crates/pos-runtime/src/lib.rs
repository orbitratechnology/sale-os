//! The till without a user interface. [`AppServices`] opens the database and wires the services,
//! session, devices, sync and backups; [`api`] is everything a user interface can ask of it.
//! Business rules live in `pos-domain` and `pos-application`; no UI toolkit is known here.

pub mod api;
mod backups;
pub mod card_guard;
pub mod db_key;
#[cfg(feature = "dispatch")]
mod dispatch;
pub mod dto;
mod error;
mod services;
mod sync_loop;

#[cfg(feature = "dispatch")]
pub use dispatch::{COMMANDS, dispatch};
pub use error::{ApiError, ErrorDetails};
pub use services::{AppServices, FileDialog, Session};
