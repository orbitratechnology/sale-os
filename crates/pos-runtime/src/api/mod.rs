//! What a user interface can ask of the till. Each function checks the session and role through
//! the application services, and refuses card numbers before anything else runs (PAY-005).

pub mod app;
pub mod backup;
pub mod cash;
pub mod config;
pub mod device;
pub mod diagnostics;
pub mod imports;
pub mod info;
pub mod labels;
pub mod orders;
pub mod payment;
pub mod photo;
pub mod recover;
pub mod report;
pub mod restore;
pub mod sale;
pub mod setup_file;
pub mod shop;
pub mod sync;

pub use app::*;
pub use backup::*;
pub use cash::*;
pub use config::*;
pub use device::*;
pub use diagnostics::*;
pub use imports::*;
pub use info::*;
pub use labels::*;
pub use orders::*;
pub use payment::*;
pub use photo::*;
pub use recover::*;
pub use report::*;
pub use restore::*;
pub use sale::*;
pub use setup_file::*;
pub use shop::*;
pub use sync::*;
