//! Windows backend for ValPrinter.
//!
//! - Printing: PCL3 GUI bytes from `valprinter-core` go to the HP print queue as a `RAW` job,
//!   so the spooler passes them to `usbprint.sys` untouched (PRD PR-9).
//! - Scanning: WIA through the HP scan driver, via `Windows.Devices.Scanners` (PRD DV-5).
//!
//! Every call blocks. Run them on a worker thread (`spawn_blocking`), never on the UI thread.
//! On other platforms the crate only exports [`Error`].

#[cfg(windows)]
mod spooler;
#[cfg(windows)]
mod wia;

#[cfg(windows)]
pub use spooler::{PrintQueue, RawJob, find_deskjet_queue, list_queues, send_raw};
#[cfg(windows)]
pub use wia::{Scanner, find_scanner};

use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("antrean printer {0} tidak ada")]
    NoQueue(String),

    #[error("spooler Windows: {0}")]
    Spooler(String),

    #[error("scanner WIA: {0}")]
    Scanner(String),
}

#[cfg(windows)]
impl From<windows::core::Error> for Error {
    fn from(err: windows::core::Error) -> Self {
        Error::Spooler(err.message())
    }
}
