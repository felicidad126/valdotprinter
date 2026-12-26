//! Platforms outside Phase 1 (Linux and macOS desktop builds used for development).

use tauri::AppHandle;
use valprinter_core::device::PrinterStatus;
use valprinter_core::job::{CopySettings, JobOutcome, PrintQuality, ScanFormat, ScanSettings};

use crate::jobs::{Control, Sheets};
use crate::scans;

use super::Saved;

const UNSUPPORTED: &str =
    "Fase 1 mendukung Windows dan Android. Device lain menyusul lewat Hub di Fase 2.";

pub fn printer_status(_app: &AppHandle) -> Result<PrinterStatus, String> {
    Ok(PrinterStatus::Unsupported {
        reason: UNSUPPORTED.into(),
    })
}

pub fn request_usb_permission(_app: &AppHandle) -> Result<bool, String> {
    Err(UNSUPPORTED.into())
}

pub fn print(
    _app: &AppHandle,
    _title: &str,
    _quality: PrintQuality,
    _count: u32,
    _control: &Control,
    _sheets: &Sheets,
) -> Result<JobOutcome, String> {
    Err(UNSUPPORTED.into())
}

pub fn scan(_app: &AppHandle, _settings: &ScanSettings) -> Result<scans::Scan, String> {
    Err(UNSUPPORTED.into())
}

pub fn save_scans(
    _app: &AppHandle,
    _stem: &str,
    _format: ScanFormat,
    _files: &[Vec<u8>],
) -> Result<Saved, String> {
    Err(UNSUPPORTED.into())
}

pub fn copy(
    _app: &AppHandle,
    _settings: &CopySettings,
    _control: &Control,
) -> Result<JobOutcome, String> {
    Err(UNSUPPORTED.into())
}

pub fn scan_folder(_app: &AppHandle) -> String {
    "-".into()
}

pub fn open_scan_folder(_app: &AppHandle) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub fn open(_app: &AppHandle, _target: &str) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub fn incoming(_app: &AppHandle) -> Result<Option<(String, Vec<u8>)>, String> {
    Ok(None)
}
