//! Windows: print through the HP queue as RAW, scan through WIA.

use std::path::PathBuf;

use tauri::{AppHandle, Manager};
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};

use crate::jobs;

const NO_QUEUE: &str = "Antrean printer HP DeskJet 2300 tidak ditemukan. \
Colok printer, tunggu Windows memasang driver, lalu coba lagi.";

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
    let scanner = valprinter_win::find_scanner()
        .map_err(|e| e.to_string())?
        .ok_or("Scanner HP tidak terlihat di WIA. Pastikan driver scan HP terpasang.")?;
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

pub fn copy(_app: &AppHandle, _settings: &CopySettings) -> Result<JobOutcome, String> {
    // Copy = scan (WIA) + print (PCL3 GUI). The encoder is ready; what is left is reading
    // the scanned image back and fitting it to the printable area.
    Err(valprinter_core::Error::NotImplemented {
        feature: "Copy",
        milestone: "M1",
    }
    .to_string())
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
