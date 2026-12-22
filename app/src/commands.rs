//! Commands the UI calls through `invoke`. Each one moves to a worker thread, because the
//! backends block on USB, the spooler, WIA, or Android's permission dialog.

use tauri::{AppHandle, Manager};
use valprinter_core::device::PrinterStatus;
use valprinter_core::job::{
    CopySettings, FileInfo, FileSettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings,
};

use crate::files::{self, Files};
use crate::{jobs, platform};

type CmdResult<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

/// Work that reads a file from outside. It gets a thread with room for deeply nested PDFs,
/// and if a damaged file crashes the decoder the user sees an error and the app lives on.
async fn reading_file<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    blocking(move || {
        std::thread::Builder::new()
            .name("file".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(work)
            .map_err(|e| e.to_string())?
            .join()
            .unwrap_or_else(|_| {
                log::error!("the file's decoder crashed");
                Err("file ini tidak bisa dibaca. Mungkin rusak".into())
            })
    })
    .await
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
    blocking(move || {
        platform::print(&app, "ValPrinter - halaman uji", settings.quality, |sink| {
            jobs::test_page(&settings, sink)
        })
    })
    .await
}

/// Announces a file of `size` bytes. Its content follows through [`file_add`].
#[tauri::command]
pub async fn file_start(app: AppHandle, name: String, size: u64) -> CmdResult<u32> {
    app.state::<Files>().start(name, size)
}

#[tauri::command]
pub async fn file_add(app: AppHandle, id: u32, piece: String) -> CmdResult<()> {
    app.state::<Files>().add(id, &piece)
}

#[tauri::command]
pub async fn file_open(app: AppHandle, id: u32) -> CmdResult<FileInfo> {
    reading_file(move || app.state::<Files>().open(id)).await
}

#[tauri::command]
pub async fn file_close(app: AppHandle, id: u32) {
    app.state::<Files>().close(id);
}

#[tauri::command]
pub async fn file_preview(
    app: AppHandle,
    id: u32,
    page: u32,
    settings: FileSettings,
) -> CmdResult<String> {
    reading_file(move || files::preview(&*app.state::<Files>().get(id)?, page, &settings)).await
}

#[tauri::command]
pub async fn print_file(app: AppHandle, id: u32, settings: FileSettings) -> CmdResult<JobOutcome> {
    settings.print.validate().map_err(|e| e.to_string())?;
    reading_file(move || {
        let file = app.state::<Files>().get(id)?;
        let title = format!("ValPrinter - {}", file.name);
        platform::print(&app, &title, settings.print.quality, |sink| {
            jobs::file(&settings, &file.document, &title, sink)
        })
    })
    .await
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
