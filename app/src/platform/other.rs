//! Platforms outside Phase 1 (Linux and macOS desktop builds used for development).

use tauri::AppHandle;
use valprinter_core::device::PrinterStatus;
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};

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

pub fn print_test_page(_app: &AppHandle, _settings: &PrintSettings) -> Result<JobOutcome, String> {
    Err(UNSUPPORTED.into())
}

pub fn scan(_app: &AppHandle, _settings: &ScanSettings) -> Result<ScanOutcome, String> {
    Err(UNSUPPORTED.into())
}

pub fn copy(_app: &AppHandle, _settings: &CopySettings) -> Result<JobOutcome, String> {
    Err(UNSUPPORTED.into())
}
