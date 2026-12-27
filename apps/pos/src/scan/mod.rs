//! Barcode input: keyboard-wedge scanners here, serial and USB scanners through `pos-runtime`,
//! the camera on phones.

pub mod detector;
#[cfg(not(target_arch = "wasm32"))]
pub mod photo;
pub mod wedge;
