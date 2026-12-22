//! Windows: print through the HP queue as RAW, scan through WIA, copy as both in turn.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};
use valprinter_core::scan_file;
use valprinter_win::{PrintQueue, RawJob, Scan};

use crate::jobs;

const NO_QUEUE: &str = "Antrean printer HP DeskJet 2300 tidak ditemukan. \
Colok printer, tunggu Windows memasang driver, lalu coba lagi.";

const OFFLINE: &str = "Windows menandai printer offline, jadi tidak ada yang akan tercetak. \
Cek kabel USB dan daya printer. Jika sudah benar, buka antrean printer di Windows dan \
matikan \"Use Printer Offline\".";

const NO_SCANNER: &str = "Windows tidak melihat scanner HP. Cek kabel USB dan daya printer. \
Jika sudah benar, pasang driver lengkap HP yang mencakup scan.";

pub fn printer_status(_app: &AppHandle) -> Result<PrinterStatus, String> {
    let Some(queue) = valprinter_win::find_deskjet_queue().map_err(|e| e.to_string())? else {
        return Ok(PrinterStatus::NotFound);
    };
    if queue.is_offline() {
        return Ok(PrinterStatus::Offline { name: queue.name });
    }
    let scan_problem = match valprinter_win::find_scanner() {
        Ok(Some(_)) => None,
        Ok(None) => Some(NO_SCANNER.to_string()),
        Err(err) => Some(err.to_string()),
    };
    Ok(PrinterStatus::Ready {
        name: queue.name,
        connection: Connection::WindowsSpooler,
        scan: scan_problem.is_none(),
        scan_problem,
    })
}

pub fn request_usb_permission(_app: &AppHandle) -> Result<bool, String> {
    // Windows needs no per-app USB permission.
    Ok(true)
}

pub fn print_test_page(_app: &AppHandle, settings: &PrintSettings) -> Result<JobOutcome, String> {
    let queue = printing_queue()?;
    let job = jobs::test_page(settings)?;
    let sent = valprinter_win::send_raw(&queue.name, "ValPrinter - halaman uji", &job.data)
        .map_err(|e| e.to_string())?;
    Ok(JobOutcome {
        pages: job.pages,
        bytes_sent: sent,
    })
}

pub fn scan(app: &AppHandle, settings: &ScanSettings) -> Result<ScanOutcome, String> {
    let page = scan_page(settings)?;
    let bytes = scan_file::encode_pixels(&page.pixels, page.dpi, settings.format)
        .map_err(|e| e.to_string())?;
    let path = new_scan_path(&scans_folder(app)?, settings.format.extension());
    std::fs::write(&path, &bytes)
        .map_err(|e| format!("gagal menyimpan {}: {e}", path.display()))?;
    Ok(ScanOutcome {
        path: path.display().to_string(),
        pages: 1,
    })
}

pub fn copy(_app: &AppHandle, settings: &CopySettings) -> Result<JobOutcome, String> {
    // Check the printer before the scan, so a missing one is not found out a minute later.
    let queue = printing_queue()?;
    let (scan_settings, print_settings) = copy::plan(settings);
    let page = scan_page(&scan_settings)?;
    let scan = ScanImage::from_pixels(page.pixels, page.dpi).map_err(|e| e.to_string())?;

    // The job opens only once the scan is in, and pages stream into it as they are encoded.
    let mut job = RawJob::start(&queue.name, "ValPrinter - copy").map_err(|e| e.to_string())?;
    let pages = jobs::copy(&print_settings, &scan, |bytes| {
        job.write(bytes).map_err(|e| e.to_string())
    })?;
    let sent = job.finish().map_err(|e| e.to_string())?;
    Ok(JobOutcome {
        pages,
        bytes_sent: sent,
    })
}

/// The HP queue, if jobs sent to it now would print.
fn printing_queue() -> Result<PrintQueue, String> {
    let queue = valprinter_win::find_deskjet_queue()
        .map_err(|e| e.to_string())?
        .ok_or(NO_QUEUE)?;
    if queue.holds_jobs() {
        return Err(OFFLINE.into());
    }
    Ok(queue)
}

fn scan_page(settings: &ScanSettings) -> Result<Scan, String> {
    valprinter_win::find_scanner()
        .and_then(|scanner| scanner.map(|s| s.scan(settings)).transpose())
        .inspect_err(|e| log::error!("{e}"))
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
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("gagal membuat folder {}: {e}", folder.display()))?;
    Ok(folder)
}

/// `ValPrinter-<date>-<time>`, as on Android, and never the name of an existing file.
fn new_scan_path(folder: &Path, extension: &str) -> PathBuf {
    let name = format!("ValPrinter-{}", valprinter_win::local_stamp());
    let mut path = folder.join(format!("{name}.{extension}"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{name}-{n}.{extension}"));
        n += 1;
    }
    path
}
