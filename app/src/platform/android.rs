//! Android: the printer hangs off the tablet's USB-C port; nusb talks to it through the file
//! descriptor the USB plugin gets from UsbManager. Printing uses the printer class
//! interface, scanning LEDM on HP's vendor interface, and copy one after the other.

use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};
use tauri_plugin_valprinter_usb::{UsbDevice, UsbHostExt};
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::device::{self, Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintQuality, ScanOutcome, ScanSettings};
use valprinter_core::scan_file;
use valprinter_usb::Printer;

use crate::jobs::{self, Sink};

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

/// Prints the job `make` produces, sending it as it is encoded.
pub fn print(
    app: &AppHandle,
    _title: &str,
    _quality: PrintQuality,
    make: impl FnOnce(Sink) -> Result<u32, String>,
) -> Result<JobOutcome, String> {
    let device = find_printer(app)?.ok_or("Printer belum tercolok")?;
    let usb = app.usb_host();
    let fd = usb
        .open_fd(&device.device_name)
        .map_err(|e| e.to_string())?;
    let result = Printer::from_fd(fd)
        .map_err(|e| e.to_string())
        .and_then(|printer| send(&printer, make));
    let _ = usb.close(&device.device_name);
    result
}

fn send(
    printer: &Printer,
    make: impl FnOnce(Sink) -> Result<u32, String>,
) -> Result<JobOutcome, String> {
    let mut channel = printer.print_channel().map_err(|e| e.to_string())?;
    let mut sent = 0u64;
    let pages = make(&mut |bytes| {
        channel.send(bytes).map_err(print_error)?;
        sent += bytes.len() as u64;
        Ok(())
    })?;
    Ok(JobOutcome {
        pages,
        bytes_sent: sent,
    })
}

pub fn scan(app: &AppHandle, settings: &ScanSettings) -> Result<ScanOutcome, String> {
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

    let bytes = scan_file::encode(&page.jpeg, page.job.resolution, settings.format)
        .map_err(|e| e.to_string())?;
    // Written to the app's cache first; the plugin moves it to shared storage, where only
    // Android's MediaStore may write.
    let folder = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let temp = folder.join(format!("scan-{stamp}.{}", settings.format.extension()));
    std::fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
    let location = usb
        .save_to_shared(
            &temp,
            settings.format.extension(),
            settings.format.mime_type(),
        )
        .map_err(|e| e.to_string())?;
    Ok(ScanOutcome {
        path: location,
        pages: 1,
    })
}

pub fn copy(app: &AppHandle, settings: &CopySettings) -> Result<JobOutcome, String> {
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
        send(&printer, |sink| jobs::copy(&print_settings, &scan, sink))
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
