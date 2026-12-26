//! Windows: print through the HP queue in printer language, scan through WIA, copy as both in turn.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintQuality, ScanFormat, ScanSettings};
use valprinter_core::scan_file::jpeg;
use valprinter_win::{PrintQueue, QueuedJob, RawJob, Scan, Scanner, ScannerSearch};

use crate::jobs::{self, Control, Sheets};
use crate::scans;

use super::Saved;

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

/// Prints `count` sheets.
pub fn print(
    _app: &AppHandle,
    title: &str,
    quality: PrintQuality,
    count: u32,
    control: &Control,
    sheets: &Sheets,
) -> Result<JobOutcome, String> {
    send(&printing_queue()?, title, quality, count, control, sheets)
}

/// Scans one page.
pub fn scan(_app: &AppHandle, settings: &ScanSettings) -> Result<scans::Scan, String> {
    let page = scan_page(settings)?;
    Ok(scans::Scan {
        jpeg: jpeg::encode(&page.pixels, page.dpi).map_err(|e| e.to_string())?,
        dpi: page.dpi,
    })
}

/// Saves the files of one scan into `Documents\ValPrinter`, never over another one.
pub fn save_scans(
    app: &AppHandle,
    stem: &str,
    format: ScanFormat,
    files: &[Vec<u8>],
) -> Result<Saved, String> {
    let folder = scans_folder(app)?;
    let paths = free_paths(&folder, stem, format.extension(), files.len());
    for (path, bytes) in paths.iter().zip(files) {
        std::fs::write(path, bytes)
            .map_err(|e| format!("gagal menyimpan {}: {e}", path.display()))?;
    }
    let first = paths.first().ok_or("tidak ada yang disimpan")?;
    Ok(Saved {
        path: first.display().to_string(),
        open: Some(first.display().to_string()),
    })
}

pub fn scan_folder(app: &AppHandle) -> String {
    scans_folder(app).map_or_else(|e| e, |folder| folder.display().to_string())
}

pub fn open_scan_folder(app: &AppHandle) -> Result<(), String> {
    open(app, &scans_folder(app)?.display().to_string())
}

/// Opens a scan in the program Windows uses for its kind.
pub fn open(app: &AppHandle, path: &str) -> Result<(), String> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| format!("{path} tidak bisa dibuka: {e}"))
}

/// The file another program asked to open with ValPrinter, as name and content.
pub fn incoming(app: &AppHandle) -> Result<Option<(String, Vec<u8>)>, String> {
    let Some(path) = app.state::<Incoming>().take() else {
        return Ok(None);
    };
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some((name, bytes))),
        Err(err) => Err(format!("{name} tidak bisa dibaca: {err}")),
    }
}

/// The path from "Open with", until the screen fetches it.
#[derive(Default)]
pub struct Incoming(Mutex<Option<PathBuf>>);

impl Incoming {
    /// Takes the command line of a start of the app: the program, then maybe a file.
    pub fn put(&self, arguments: impl IntoIterator<Item = String>, folder: &Path) {
        let file = arguments
            .into_iter()
            .skip(1)
            .map(|argument| folder.join(argument))
            .find(|path| path.is_file());
        if file.is_some() {
            *self.slot() = file;
        }
    }

    fn take(&self) -> Option<PathBuf> {
        self.slot().take()
    }

    fn slot(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn copy(
    _app: &AppHandle,
    settings: &CopySettings,
    control: &Control,
) -> Result<JobOutcome, String> {
    // Check the printer before the scan, so a missing one is not found out a minute later.
    let queue = printing_queue()?;
    let (scan_settings, print_settings) = copy::plan(settings);
    let page = scan_page(&scan_settings)?;
    let scan = ScanImage::from_pixels(page.pixels, page.dpi).map_err(|e| e.to_string())?;

    if control.is_cancelled() {
        return Ok(JobOutcome {
            pages: 0,
            bytes_sent: 0,
            cancelled: true,
        });
    }
    send(
        &queue,
        jobs::COPY,
        print_settings.quality,
        u32::from(print_settings.copies),
        control,
        &|sheets, control, sink| jobs::copy(&print_settings, &scan, sheets, control, sink),
    )
}

/// Sends every sheet as a job of its own and waits until the printer has it before the next.
/// That is what makes the page count true and a cancel clean: the sheet under way comes out
/// whole and the rest never reaches the queue.
fn send(
    queue: &PrintQueue,
    title: &str,
    quality: PrintQuality,
    count: u32,
    control: &Control,
    sheets: &Sheets,
) -> Result<JobOutcome, String> {
    // The printer takes a page's data about as fast as it prints it. Generous, because a
    // slow page reported as stuck is worse than a stuck one reported late.
    let limit = Duration::from_secs(match quality {
        PrintQuality::Draft => 90,
        PrintQuality::Normal => 120,
        PrintQuality::Best => 270,
    });
    let mut outcome = JobOutcome {
        pages: 0,
        bytes_sent: 0,
        cancelled: false,
    };
    let mut last: Option<QueuedJob> = None;
    for sheet in 0..count {
        if control.is_cancelled() {
            outcome.cancelled = true;
            break;
        }
        let title = match count {
            1 => title.to_string(),
            _ => format!("{title} ({}/{count})", sheet + 1),
        };
        let job = queue_sheet(queue, &title, sheet as usize, sheets)?;
        match job.leave_queue(limit, control.cancel_flag()) {
            Err(valprinter_win::Error::Cancelled) => {
                outcome.cancelled = true;
                break;
            }
            left => left.map_err(|e| e.to_string())?,
        }
        // Windows may log a failure late, so the sheet before is looked at again.
        if last.iter().chain([&job]).any(QueuedJob::was_dropped) {
            return Err(valprinter_win::Error::Dropped.to_string());
        }
        outcome.pages += 1;
        outcome.bytes_sent += job.bytes;
        control.page_done();
        last = Some(job);
    }
    if let Some(job) = last {
        job.confirm().map_err(|e| e.to_string())?;
    }
    Ok(outcome)
}

/// Puts one sheet into the queue. If encoding it fails, nothing stays there.
fn queue_sheet(
    queue: &PrintQueue,
    title: &str,
    sheet: usize,
    sheets: &Sheets,
) -> Result<QueuedJob, String> {
    let mut job = None;
    // A control of its own: a cancel takes effect between sheets, not inside one.
    sheets(sheet..sheet + 1, &Control::default(), &mut |bytes| {
        let job = match &mut job {
            Some(job) => job,
            none => none.insert(RawJob::start(&queue.name, title).map_err(|e| e.to_string())?),
        };
        job.write(bytes).map_err(|e| e.to_string())
    })?;
    job.ok_or("tidak ada yang bisa dicetak")?
        .finish()
        .map_err(|e| e.to_string())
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

/// Paths for `count` files called `stem`. If any of them is taken, all get another name, so
/// the pages of one scan stay together.
fn free_paths(folder: &Path, stem: &str, extension: &str, count: usize) -> Vec<PathBuf> {
    let paths = |stem: &str| -> Vec<PathBuf> {
        scans::file_names(stem, count)
            .into_iter()
            .map(|name| folder.join(format!("{name}.{extension}")))
            .collect()
    };
    let mut free = paths(stem);
    let mut n = 2;
    while free.iter().any(|path| path.exists()) {
        free = paths(&format!("{stem} ({n})"));
        n += 1;
    }
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_never_overwrites() {
        let folder = std::env::temp_dir().join(format!("valprinter-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let names = |count| -> Vec<String> {
            free_paths(&folder, "Nota", "jpg", count)
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(1), ["Nota.jpg"]);
        std::fs::write(folder.join("Nota.jpg"), "").unwrap();
        assert_eq!(names(1), ["Nota (2).jpg"]);
        assert_eq!(names(2), ["Nota-1.jpg", "Nota-2.jpg"]);
        // One of the two is taken: both move.
        std::fs::write(folder.join("Nota-2.jpg"), "").unwrap();
        assert_eq!(names(2), ["Nota (2)-1.jpg", "Nota (2)-2.jpg"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn open_with_hands_over_the_file() {
        let folder = std::env::temp_dir();
        let name = format!("valprinter uji {}.pdf", std::process::id());
        let file = folder.join(&name);
        std::fs::write(&file, b"%PDF").unwrap();
        let start = |argument: String| vec![r"C:\ValPrinter.exe".to_string(), argument];

        // Explorer gives the full path; a command line may give one from its own folder.
        let incoming = Incoming::default();
        incoming.put(start(file.display().to_string()), Path::new(r"C:\"));
        assert_eq!(incoming.take(), Some(file.clone()));
        incoming.put(start(name), &folder);
        assert_eq!(incoming.take(), Some(file.clone()));
        assert_eq!(incoming.take(), None);

        // A plain second start, or an option, is no file.
        incoming.put(vec![r"C:\ValPrinter.exe".to_string()], &folder);
        incoming.put(start("--flag".into()), &folder);
        assert_eq!(incoming.take(), None);
        std::fs::remove_file(file).unwrap();
    }
}
