//! USB transport for the DeskJet 2300 series, built on [`nusb`].
//!
//! Used on Android (the app gets a file descriptor from `UsbManager` and hands it over with
//! [`Printer::from_fd`]), on Linux for the Phase 2 Hub, and on Windows only as the WinUSB
//! fallback for scanning (PRD DV-9). Printing on Windows goes through the spooler instead;
//! see `valprinter-win`.
//!
//! The API is blocking. Call it from a worker thread, never from the UI thread.

#[cfg(not(target_arch = "wasm32"))]
mod ledm;
#[cfg(not(target_arch = "wasm32"))]
mod printer;

#[cfg(not(target_arch = "wasm32"))]
pub use printer::{Channel, Printer};
#[cfg(not(target_arch = "wasm32"))]
pub use valprinter_core::ledm::client::ScannedPage;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("printer HP DeskJet 2300 tidak ditemukan di USB")]
    NotFound,

    #[error("printer tidak punya interface {:02x}/{:02x}/{:02x}", .0.0, .0.1, .0.2)]
    MissingInterface((u8, u8, u8)),

    #[error("interface {0:02x}/{1:02x}/{2:02x} tidak punya endpoint bulk OUT")]
    MissingEndpoint(u8, u8, u8),

    #[cfg(not(target_arch = "wasm32"))]
    #[error("USB: {0}")]
    Usb(#[from] nusb::Error),

    #[cfg(not(target_arch = "wasm32"))]
    #[error("USB: {0}")]
    Configuration(#[from] nusb::ActiveConfigurationError),

    #[error("USB: {0}")]
    Io(#[from] std::io::Error),
}
