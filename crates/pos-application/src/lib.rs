//! Use-case services, `CommandContext`, permission enforcement, the `WriteSet` builder and
//! the port traits implemented by `pos-local-db` and device adapters
//! (docs/backlog/06-rust-interfaces.md §9).

pub mod approval;
pub mod audit;
pub mod audit_log;
pub mod auth;
pub mod backups;
pub mod cart;
pub mod cash;
pub mod catalog;
pub mod checkout;
pub mod cloud_reports;
pub mod config;
pub mod conflict;
pub mod context;
pub mod customer_display;
pub mod devices;
pub mod exchange;
pub mod export;
pub mod import;
pub mod kitchen;
pub mod labels;
pub mod link;
pub mod mode;
pub mod ordering;
pub mod payments;
pub mod printing;
pub mod queries;
pub mod receipts;
pub mod records;
pub mod replay;
pub mod reports;
pub mod returns;
pub mod sales;
pub mod scale;
pub mod scan;
pub mod settings;
pub mod setup;
pub mod shop_setup;
pub mod staff;
pub mod stock;
pub mod sync;
pub mod tax_invoice;
pub mod write;

pub use write::{
    AppliedWriteSet, ChangeNotice, Counter, LocalStore, NumberSlot, OutboxDraft, Replay, WriteContext,
    WriteError, WriteOp, WriteSet, WriteSetBuilder, WriteSetError,
};
