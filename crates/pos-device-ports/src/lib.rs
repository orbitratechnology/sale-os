//! Device port traits (docs/backlog/06-rust-interfaces.md §10, ADR-024): barcode input,
//! receipt output, cash drawer, payment, customer display, scale. Implementations live in `pos-device-virtual`
//! (simulators) and `pos-device-hw` (real transports: network, serial/COM, USB, OS spooler).
//!
//! The ports describe *what* a device does, never *how* it is connected: the application
//! layer works the same with a network printer, a USB printer behind the Windows spooler or
//! the virtual printer.

pub mod display;
pub mod drawer;
pub mod payment;
pub mod printer;
pub mod scale;
pub mod scanner;

pub use display::{CustomerDisplayPort, DisplayFrame, DisplayLine};
pub use drawer::{CashDrawerPort, DrawerPin};
pub use payment::{
    PaymentCapabilities, PaymentKind, PaymentPort, PaymentRequest, PaymentStatus, may_have_been_sent,
};
pub use printer::{
    CommandDialect, CutSupport, PaperLevel, PrintFailure, PrintResult, PrinterCapabilities, PrinterStatus,
    PushedStatus, ReceiptOutputPort,
};
pub use scale::{ScalePort, ScaleReading, Weight, WeightUnit};
pub use scanner::{BarcodeInputPort, ScanEvent, ScanSource};

/// What stops a device, in the few ways that whoever stands at the till can do something about.
/// The words people read are made from this, where they are shown; what the system said about it
/// never gets there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// Unplugged, switched off, or no longer where it was.
    NotThere,
    /// Another program is using it.
    InUse,
    /// The system does not let Sale OS use it.
    NotAllowed,
    /// It is there and says nothing.
    NoAnswer,
    /// It answers in a way that the settings do not fit.
    Garbled,
    /// The scale weighs in pounds or ounces.
    WrongUnit,
    /// It cannot do this, or its settings cannot work.
    Unsuitable,
    PaperOut,
    PaperLow,
    CoverOpen,
    /// It reports a fault of its own, or refused what it was given.
    Faulty,
}

impl Trouble {
    /// The name it is kept under, such as in the record of a test.
    pub fn code(self) -> &'static str {
        match self {
            Trouble::NotThere => "not_there",
            Trouble::InUse => "in_use",
            Trouble::NotAllowed => "not_allowed",
            Trouble::NoAnswer => "no_answer",
            Trouble::Garbled => "garbled",
            Trouble::WrongUnit => "wrong_unit",
            Trouble::Unsuitable => "unsuitable",
            Trouble::PaperOut => "paper_out",
            Trouble::PaperLow => "paper_low",
            Trouble::CoverOpen => "cover_open",
            Trouble::Faulty => "faulty",
        }
    }
}

/// Why a device operation did not happen. Its text is for developers; people are told its
/// [`trouble`](DeviceError::trouble).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// No device of this kind is set up on this till.
    #[error("no device is set up")]
    NotConfigured,
    /// The device could not be reached (unplugged, switched off, wrong address or port).
    #[error("the device is not connected: {0}")]
    Disconnected(String),
    /// Another program has it.
    #[error("the device is in use: {0}")]
    InUse(String),
    /// The system refused to open it.
    #[error("the device may not be used: {0}")]
    NotAllowed(String),
    /// The device did not answer in time.
    #[error("the device did not answer in time")]
    Timeout,
    /// The device or its connection cannot do this (e.g. status over a one-way link).
    #[error("not supported by this device: {0}")]
    Unsupported(String),
    #[error("the scale does not weigh in kilograms")]
    WrongUnit,
    /// What it sent makes no sense with these settings.
    #[error("the device answers in an unknown way: {0}")]
    Garbled(String),
    /// Anything else the operating system or device reported.
    #[error("device error: {0}")]
    Io(String),
}

impl DeviceError {
    pub fn trouble(&self) -> Trouble {
        match self {
            DeviceError::NotConfigured | DeviceError::Disconnected(_) => Trouble::NotThere,
            DeviceError::InUse(_) => Trouble::InUse,
            DeviceError::NotAllowed(_) => Trouble::NotAllowed,
            DeviceError::Timeout => Trouble::NoAnswer,
            DeviceError::Unsupported(_) => Trouble::Unsuitable,
            DeviceError::WrongUnit => Trouble::WrongUnit,
            DeviceError::Garbled(_) => Trouble::Garbled,
            DeviceError::Io(_) => Trouble::Faulty,
        }
    }
}

/// What a health check found: shown in the status bar and the devices screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceHealth {
    Ready,
    /// Works, but needs attention soon (e.g. paper near end).
    Warning(Trouble),
    /// Cannot be used right now, with the reason.
    Offline(Trouble),
    /// The device cannot report its state (one-way connection, or not asked yet).
    Unknown,
}
