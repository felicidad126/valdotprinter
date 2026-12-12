//! Commands the UI calls through `invoke`. Each one moves to a worker thread, because the
//! backends block on USB, the spooler, WIA, or Android's permission dialog.

use tauri::AppHandle;
use valprinter_core::device::PrinterStatus;
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};

use crate::platform;

type CmdResult<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn printer_status(app: AppHandle) -> CmdResult<PrinterStatus> {
    blocking(move || platform::printer_status(&app)).await
}

#[tauri::command]
pub async fn request_usb_permission(app: AppHandle) -> CmdResult<bool> {
    blocking(move || platform::request_usb_permission(&app)).await
}

#[tauri::command]
pub async fn print_test_page(app: AppHandle, settings: PrintSettings) -> CmdResult<JobOutcome> {
    settings.validate().map_err(|e| e.to_string())?;
    blocking(move || platform::print_test_page(&app, &settings)).await
}

#[tauri::command]
pub async fn scan(app: AppHandle, settings: ScanSettings) -> CmdResult<ScanOutcome> {
    settings.validate().map_err(|e| e.to_string())?;
    blocking(move || platform::scan(&app, &settings)).await
}

#[tauri::command]
pub async fn copy(app: AppHandle, settings: CopySettings) -> CmdResult<JobOutcome> {
    blocking(move || platform::copy(&app, &settings)).await
}
