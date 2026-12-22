//! Windows: print through the HP queue in printer language, scan through WIA, copy as both in turn.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintQuality, ScanOutcome, ScanSettings};
use valprinter_core::scan_file;
use valprinter_win::{PrintQueue, QueuedJob, RawJob, Scan, Scanner, ScannerSearch};

use crate::jobs::{self, Sink};

const NO_QUEUE: &str = "Antrean printer HP DeskJet 2300 tidak ditemukan. \
Colok printer, tunggu Windows memasang driver, lalu coba lagi.";

const OFFLINE: &str = "Windows menandai printer offline, jadi tidak ada yang akan tercetak. \
Cek kabel USB dan daya printer. Jika sudah benar, buka antrean printer di Windows dan \
matikan \"Use Printer Offline\".";

const PAUSED: &str = "Antrean printer ini sedang dijeda di Windows, jadi tidak ada yang akan \
tercetak. Buka antrean printer di Windows, lalu pilih Resume.";

pub fn printer_status(_app: &AppHandle) -> Result<PrinterStatus, String> {
    let Some(queue) = valprinter_win::find_deskjet_queue().map_err(|e| e.to_string())? else {
        return Ok(PrinterStatus::NotFound);
    };
    if let Some(reason) = blocked(&queue).or(queue.is_offline().then_some(OFFLINE)) {
        return Ok(PrinterStatus::Offline {
            name: queue.name,
            reason: reason.into(),
        });
    }
    let scan_problem = find_scanner().err();
    Ok(PrinterStatus::Ready {
        detail: Some(format!(
            "Port {} · driver {} · data {}",
            queue.port,
            queue.driver,
            valprinter_win::datatype(&queue.name).map_or_else(|e| e.to_string(), Into::into)
        )),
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

/// Prints the job `make` produces. The first bytes open it, so a job that fails before that
/// never shows up in the queue.
pub fn print(
    _app: &AppHandle,
    title: &str,
    quality: PrintQuality,
    make: impl FnOnce(Sink) -> Result<u32, String>,
) -> Result<JobOutcome, String> {
    send(&printing_queue()?, title, quality, make)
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

    send(
        &queue,
        "ValPrinter - copy",
        print_settings.quality,
        |sink| jobs::copy(&print_settings, &scan, sink),
    )
}

/// Streams a job into `queue` as it is encoded and waits until the printer has it. If `make`
/// fails, the job is deleted from the queue.
fn send(
    queue: &PrintQueue,
    title: &str,
    quality: PrintQuality,
    make: impl FnOnce(Sink) -> Result<u32, String>,
) -> Result<JobOutcome, String> {
    let mut job = None;
    let pages = make(&mut |bytes| {
        let job = match &mut job {
            Some(job) => job,
            none => none.insert(RawJob::start(&queue.name, title).map_err(|e| e.to_string())?),
        };
        job.write(bytes).map_err(|e| e.to_string())
    })?;
    let job = job.ok_or("tidak ada yang bisa dicetak")?;
    delivered(&job.finish().map_err(|e| e.to_string())?, pages, quality)
}

/// Waits until the printer has taken `job`. The spooler accepts jobs for a printer that is
/// not there, so only this makes "sent" true.
fn delivered(job: &QueuedJob, pages: u32, quality: PrintQuality) -> Result<JobOutcome, String> {
    // The printer takes a page's data about as fast as it prints it. Generous, because a
    // slow page reported as stuck is worse than a stuck one reported late.
    let per_page = match quality {
        PrintQuality::Draft => 60,
        PrintQuality::Normal => 90,
        PrintQuality::Best => 240,
    };
    let limit = Duration::from_secs(30 + per_page * u64::from(pages));
    job.wait(limit).map_err(|e| e.to_string())?;
    Ok(JobOutcome {
        pages,
        bytes_sent: job.bytes,
    })
}

/// Why `queue` would keep new jobs instead of printing them.
fn blocked(queue: &PrintQueue) -> Option<&'static str> {
    if queue.holds_jobs() {
        Some(OFFLINE)
    } else if queue.is_paused() {
        Some(PAUSED)
    } else {
        None
    }
}

/// The HP queue, if jobs sent to it now would print.
fn printing_queue() -> Result<PrintQueue, String> {
    let queue = valprinter_win::find_deskjet_queue()
        .map_err(|e| e.to_string())?
        .ok_or(NO_QUEUE)?;
    log::info!("printing on {queue:?}");
    match blocked(&queue) {
        Some(reason) => Err(reason.into()),
        None => Ok(queue),
    }
}

/// The scanner, or why there is none to use.
fn find_scanner() -> Result<Scanner, String> {
    match valprinter_win::find_scanner().map_err(|e| e.to_string())? {
        ScannerSearch::Found(scanner) => Ok(scanner),
        ScannerSearch::Disconnected { name } => Err(format!(
            "Driver scan {name} sudah terpasang, tapi Windows tidak melihat scannernya \
             tersambung. Cek kabel USB dan daya printer, atau coba port USB lain."
        )),
        ScannerSearch::Missing { others } if others.is_empty() => Err(
            "Windows tidak mengenal satu pun scanner. Cek kabel USB dan daya printer. Jika sudah \
             benar, pasang driver lengkap HP yang mencakup scan."
                .into(),
        ),
        ScannerSearch::Missing { others } => Err(format!(
            "Windows tidak mengenal scanner DeskJet 2300, hanya: {}. Pasang driver lengkap HP \
             yang mencakup scan.",
            others.join(", ")
        )),
    }
}

fn scan_page(settings: &ScanSettings) -> Result<Scan, String> {
    find_scanner()
        .and_then(|scanner| scanner.scan(settings).map_err(|e| e.to_string()))
        .inspect_err(|e| log::error!("{e}"))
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
