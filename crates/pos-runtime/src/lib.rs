//! The till without a user interface. [`AppServices`] opens the database and wires the services,
//! session, devices, sync and backups; [`api`] is everything a user interface can ask of it.
//! Business rules live in `pos-domain` and `pos-application`; no UI toolkit is known here.

pub mod api;
mod backups;
pub mod card_guard;
mod cloud_backups;
pub mod db_key;
#[cfg(feature = "dispatch")]
mod dispatch;
pub mod dto;
mod error;
mod phone_folder;
mod places;
mod services;
mod sync_loop;

/// What the app fills in where it drives USB printers itself (Android): see
/// [`AppServices::set_usb`].
pub mod usb {
    pub use pos_device_hw::TransportError;
    pub use pos_device_hw::transport::usb::{
        UsbBus, UsbInterface, UsbPipe, UsbPrinter, UsbSettings, choose_channel,
    };
}

pub use backups::BackupNotice;
#[cfg(feature = "dispatch")]
pub use dispatch::{COMMANDS, dispatch};
pub use error::{ApiError, ErrorDetails};
pub use phone_folder::{Chosen, FolderFile, PhoneFolder, Place};
pub use services::{AppServices, CloudAt, FileDialog, Session};
