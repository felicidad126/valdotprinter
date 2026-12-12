//! Windows: print through the HP queue as RAW, scan through WIA, copy as both in turn.

use std::path::PathBuf;

use tauri::{AppHandle, Manager};
use valprinter_core::copy;
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};

use crate::jobs;

const NO_QUEUE: &str = "Antrean printer HP DeskJet 2300 tidak ditemukan. \
Colok printer, tunggu Windows memasang driver, lalu coba lagi.";

const NO_SCANNER: &str = "Scanner HP tidak terlihat di WIA. Pastikan driver scan HP terpasang.";

pub fn printer_status(_app: &AppHandle) -> Result<PrinterStatus, String> {
    let Some(queue) = valprinter_win::find_deskjet_queue().map_err(|e| e.to_string())? else {
        return Ok(PrinterStatus::NotFound);
    };
    let scan = matches!(valprinter_win::find_scanner(), Ok(Some(_)));
    Ok(PrinterStatus::Ready {
        name: queue.name,
        connection: Connection::WindowsSpooler,
        scan,
    })
}

pub fn request_usb_permission(_app: &AppHandle) -> Result<bool, String> {
    // Windows needs no per-app USB permission.
    Ok(true)
}

pub fn print_test_page(_app: &AppHandle, settings: &PrintSettings) -> Result<JobOutcome, String> {
    let queue = valprinter_win::find_deskjet_queue()
        .map_err(|e| e.to_string())?
        .ok_or(NO_QUEUE)?;
    let job = jobs::test_page(settings)?;
    let sent = valprinter_win::send_raw(&queue.name, "ValPrinter - halaman uji", &job.data)
        .map_err(|e| e.to_string())?;
    Ok(JobOutcome {
        pages: job.pages,
        bytes_sent: sent,
    })
}

pub fn scan(app: &AppHandle, settings: &ScanSettings) -> Result<ScanOutcome, String> {
    let scanner = find_scanner()?;
    let folder = scans_folder(app)?;
    let files = scanner
        .scan_flatbed(settings, &folder)
        .map_err(|e| e.to_string())?;
    let first = files.first().ok_or("Scanner tidak menghasilkan file")?;
    Ok(ScanOutcome {
        path: first.display().to_string(),
        pages: files.len() as u32,
    })
}

pub fn copy(_app: &AppHandle, settings: &CopySettings) -> Result<JobOutcome, String> {
    // Check both ends before the scan, so a missing printer is not found out a minute later.
    let queue = valprinter_win::find_deskjet_queue()
        .map_err(|e| e.to_string())?
        .ok_or(NO_QUEUE)?;
    let scanner = find_scanner()?;
    let (scan_settings, print_settings) = copy::plan(settings);
    let work_dir = std::env::temp_dir().join("ValPrinter");
    let scan = scanner
        .scan_image(&scan_settings, &work_dir)
        .map_err(|e| e.to_string())?;

    // The job opens only once the scan is in, and pages stream into it as they are encoded.
    let mut job = valprinter_win::RawJob::start(&queue.name, "ValPrinter - copy")
        .map_err(|e| e.to_string())?;
    let pages = jobs::copy(&print_settings, &scan, |bytes| {
        job.write(bytes).map_err(|e| e.to_string())
    })?;
    let sent = job.finish().map_err(|e| e.to_string())?;
    Ok(JobOutcome {
        pages,
        bytes_sent: sent,
    })
}

fn find_scanner() -> Result<valprinter_win::Scanner, String> {
    valprinter_win::find_scanner()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| NO_SCANNER.to_string())
}

/// `Documents\ValPrinter`, created on first use.
fn scans_folder(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app
        .path()
        .document_dir()
        .map_err(|e| e.to_string())?
        .join("ValPrinter");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}
