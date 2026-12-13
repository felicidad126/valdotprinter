//! Printer logic shared by the ValPrinter app (Windows, Android) and the Phase 2 Hub.
//!
//! This crate does no I/O. It turns jobs into bytes for the printer and parses what the
//! printer sends back; the transports live in `valprinter-usb` and `valprinter-win`.
//! It also compiles to `wasm32` so the UI can share the job types.

pub mod copy;
pub mod device;
pub mod error;
pub mod job;
pub mod ledm;
pub mod media;
pub mod pcl3gui;
pub mod scan_file;
pub mod testpage;

pub use error::{Error, Result};
