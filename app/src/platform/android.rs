//! Android: the printer hangs off the tablet's USB-C port; nusb talks to it through the file
//! descriptor the USB plugin gets from UsbManager. Printing uses the printer class
//! interface, scanning LEDM on HP's vendor interface, and copy one after the other.

use tauri::{AppHandle, Manager};
use tauri_plugin_valprinter_usb::{UsbDevice, UsbHostExt};
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::device::{self, Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintQuality, ScanFormat, ScanSettings};
use valprinter_usb::Printer;

use crate::jobs::{self, Control, Sheets};
use crate::scans;

use super::Saved;

const DISPLAY_NAME: &str = "HP DeskJet 2300 series";

fn find_printer(app: &AppHandle) -> Result<Option<UsbDevice>, String> {
    let devices = app.usb_host().list_devices().map_err(|e| e.to_string())?;
    Ok(devices
        .into_iter()
        .find(|d| device::is_supported(d.vendor_id, d.product_id)))
}

pub fn printer_status(app: &AppHandle) -> Result<PrinterStatus, String> {
    Ok(match find_printer(app)? {
        None => PrinterStatus::NotFound,
        Some(d) if !d.has_permission => PrinterStatus::NeedsPermission {
            device_name: d.device_name,
        },
        Some(_) => PrinterStatus::Ready {
            name: DISPLAY_NAME.into(),
            connection: Connection::AndroidUsbHost,
            // LEDM over the printer's own USB interface; nothing else to install.
            scan: true,
            scan_problem: None,
            detail: None,
        },
    })
}

pub fn request_usb_permission(app: &AppHandle) -> Result<bool, String> {
    let printer = find_printer(app)?.ok_or("Printer belum tercolok")?;
    app.usb_host()
        .request_permission(&printer.device_name)
        .map_err(|e| e.to_string())
}

/// Prints `count` sheets as one job, sent as it is encoded.
pub fn print(
    app: &AppHandle,
    _title: &str,
    _quality: PrintQuality,
    count: u32,
    control: &Control,
    sheets: &Sheets,
) -> Result<JobOutcome, String> {
    let device = find_printer(app)?.ok_or("Printer belum tercolok")?;
    let usb = app.usb_host();
    let fd = usb
        .open_fd(&device.device_name)
        .map_err(|e| e.to_string())?;
    let result = Printer::from_fd(fd)
        .map_err(|e| e.to_string())
        .and_then(|printer| send(&printer, count, control, sheets));
    let _ = usb.close(&device.device_name);
    result
}

fn send(
    printer: &Printer,
    count: u32,
    control: &Control,
    sheets: &Sheets,
) -> Result<JobOutcome, String> {
    let mut channel = printer.print_channel().map_err(|e| e.to_string())?;
    let mut sent = 0u64;
    let ending = sheets(0..count as usize, control, &mut |bytes| {
        channel.send(bytes).map_err(print_error)?;
        sent += bytes.len() as u64;
        Ok(())
    });
    let cancelled = match ending {
        Err(err) if err == jobs::CANCELLED => true,
        ending => {
            ending?;
            false
        }
    };
    Ok(JobOutcome {
        pages: control.progress().done,
        bytes_sent: sent,
        cancelled,
    })
}

/// Scans one page.
pub fn scan(app: &AppHandle, settings: &ScanSettings) -> Result<scans::Scan, String> {
    let device = find_printer(app)?.ok_or("Printer belum tercolok")?;
    let usb = app.usb_host();
    let fd = usb
        .open_fd(&device.device_name)
        .map_err(|e| e.to_string())?;
    let scanned = Printer::from_fd(fd)
        .map_err(|e| e.to_string())
        .and_then(|printer| printer.scan(settings).map_err(|e| e.to_string()));
    let _ = usb.close(&device.device_name);
    let page = scanned?;
    Ok(scans::Scan {
        jpeg: page.jpeg,
        dpi: page.job.resolution,
    })
}

/// Saves the files of one scan into shared storage. Android itself keeps names apart.
pub fn save_scans(
    app: &AppHandle,
    stem: &str,
    format: ScanFormat,
    files: &[Vec<u8>],
) -> Result<Saved, String> {
    // Written to the app's cache first; the plugin moves it to shared storage, where only
    // Android's MediaStore may write.
    let folder = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut first = None;
    for (name, bytes) in scans::file_names(stem, files.len()).iter().zip(files) {
        let temp = folder.join(format!("scan.{}", format.extension()));
        std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
        let file = format!("{name}.{}", format.extension());
        let saved = app
            .usb_host()
            .save_to_shared(&temp, &file, format.mime_type())
            .map_err(|e| e.to_string())?;
        first.get_or_insert(Saved {
            path: saved.location,
            open: saved.uri,
        });
    }
    first.ok_or_else(|| "tidak ada yang disimpan".into())
}

pub fn scan_folder(_app: &AppHandle) -> String {
    "PDF di Download/ValPrinter, gambar di Pictures/ValPrinter".into()
}

pub fn open_scan_folder(_app: &AppHandle) -> Result<(), String> {
    Err("Buka lewat app Files atau Galeri".into())
}

/// Opens a scan in the app the tablet uses for its kind.
pub fn open(app: &AppHandle, uri: &str) -> Result<(), String> {
    app.usb_host().open_uri(uri).map_err(|e| e.to_string())
}

/// The file another app shared with ValPrinter, as name and content.
pub fn incoming(app: &AppHandle) -> Result<Option<(String, Vec<u8>)>, String> {
    let Some(shared) = app
        .usb_host()
        .take_shared_file()
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    // The plugin copied it into the app's cache.
    let bytes = std::fs::read(&shared.path);
    let _ = std::fs::remove_file(&shared.path);
    match bytes {
        Ok(bytes) => Ok(Some((shared.name, bytes))),
        Err(err) => Err(format!("{} tidak bisa dibaca: {err}", shared.name)),
    }
}

pub fn copy(
    app: &AppHandle,
    settings: &CopySettings,
    control: &Control,
) -> Result<JobOutcome, String> {
    let device = find_printer(app)?.ok_or("Printer belum tercolok")?;
    let (scan_settings, print_settings) = copy::plan(settings);
    let usb = app.usb_host();
    let fd = usb
        .open_fd(&device.device_name)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let printer = Printer::from_fd(fd).map_err(|e| e.to_string())?;
        let page = printer.scan(&scan_settings).map_err(|e| e.to_string())?;
        let scan =
            ScanImage::from_jpeg(&page.jpeg, page.job.resolution).map_err(|e| e.to_string())?;
        drop(page);
        log::info!(
            "copy: scanned {}×{} px at {} dpi",
            scan.width,
            scan.height,
            scan.dpi_x
        );

        // Same printer, same file descriptor: the scan's LEDM interface is released by now,
        // and the print interface takes the job as it is encoded.
        send(
            &printer,
            u32::from(print_settings.copies),
            control,
            &|sheets, control, sink| jobs::copy(&print_settings, &scan, sheets, control, sink),
        )
    })();
    let _ = usb.close(&device.device_name);
    result
}

const PRINTER_STALLED: &str = "Printer berhenti menerima data. Cek kertas dan lampu \
peringatan di printer, lalu coba lagi.";

/// A printer that stops taking data is usually out of paper or jammed, not broken.
fn print_error(err: valprinter_usb::Error) -> String {
    match &err {
        valprinter_usb::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => {
            PRINTER_STALLED.into()
        }
        _ => err.to_string(),
    }
}
