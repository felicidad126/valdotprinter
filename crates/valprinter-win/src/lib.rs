//! Windows backend for ValPrinter.
//!
//! - Printing: PCL3 GUI bytes from `valprinter-core` go to the HP print queue in a datatype
//!   the spooler passes to `usbprint.sys` untouched: `XPS_PASS` for an XPS-based driver, `RAW`
//!   for the others (PRD PR-9).
//! - Scanning: WIA 2.0 through the HP scan driver (PRD DV-5).
//!
//! Every call blocks. Run them on a worker thread (`spawn_blocking`), never on the UI thread.
//! On other platforms the crate only exports [`Error`].

#[cfg(windows)]
mod eventlog;
#[cfg(windows)]
mod spooler;
#[cfg(windows)]
mod wia;

#[cfg(windows)]
pub use spooler::{
    PrintQueue, QueuedJob, RawJob, datatype, find_deskjet_queue, list_queues, send_raw,
};
#[cfg(windows)]
pub use wia::{Scan, Scanner, ScannerSearch, find_scanner};

use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("antrean printer {0} tidak ada")]
    NoQueue(String),

    #[error("spooler Windows: {0}")]
    Spooler(String),

    /// The job is in the queue but the printer does not take it.
    #[error(
        "job sudah masuk antrean Windows, tapi belum sampai ke printer: {0}. Job masih di \
         antrean; hapus dari sana jika tidak ingin tercetak nanti"
    )]
    Stuck(String),

    #[error("job dihapus dari antrean Windows sebelum tercetak")]
    Deleted,

    #[error("dibatalkan")]
    Cancelled,

    #[error(
        "Windows gagal mengolah job ini untuk printer, jadi tidak ada yang tercetak. Rinciannya \
         ada di Event Viewer, PrintService/Admin, event 372"
    )]
    Dropped,

    #[error("scanner WIA: {0}")]
    Scanner(String),
}

/// Local date and time as `20261231-235959`, for file names.
#[cfg(windows)]
pub fn local_stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[cfg(windows)]
impl From<windows::core::Error> for Error {
    fn from(err: windows::core::Error) -> Self {
        Error::Spooler(err.message())
    }
}
