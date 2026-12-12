//! Android: the printer hangs off the tablet's USB-C port; nusb talks to it through the file
//! descriptor the USB plugin gets from UsbManager.

use tauri::AppHandle;
use tauri_plugin_valprinter_usb::{UsbDevice, UsbHostExt};
use valprinter_core::device::{self, Connection, PrinterStatus};
use valprinter_core::job::{CopySettings, JobOutcome, PrintSettings, ScanOutcome, ScanSettings};
use valprinter_usb::Printer;

use crate::jobs;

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
            // Scanning over LEDM on Android arrives in milestone M2.
            scan: false,
        },
    })
}

pub fn request_usb_permission(app: &AppHandle) -> Result<bool, String> {
    let printer = find_printer(app)?.ok_or("Printer belum tercolok")?;
    app.usb_host()
        .request_permission(&printer.device_name)
        .map_err(|e| e.to_string())
}

pub fn print_test_page(app: &AppHandle, settings: &PrintSettings) -> Result<JobOutcome, String> {
    let job = jobs::test_page(settings)?;
    let device = find_printer(app)?.ok_or("Printer belum tercolok")?;
    let usb = app.usb_host();
    let fd = usb
        .open_fd(&device.device_name)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let printer = Printer::from_fd(fd).map_err(|e| e.to_string())?;
        let mut channel = printer.print_channel().map_err(|e| e.to_string())?;
        channel.send(&job.data).map_err(|e| e.to_string())
    })();
    let _ = usb.close(&device.device_name);
    result?;
    Ok(JobOutcome {
        pages: job.pages,
        bytes_sent: job.data.len() as u64,
    })
}

pub fn scan(_app: &AppHandle, _settings: &ScanSettings) -> Result<ScanOutcome, String> {
    Err(valprinter_core::Error::NotImplemented {
        feature: "Scan di Android (LEDM)",
        milestone: "M2",
    }
    .to_string())
}

pub fn copy(_app: &AppHandle, _settings: &CopySettings) -> Result<JobOutcome, String> {
    Err(valprinter_core::Error::NotImplemented {
        feature: "Copy di Android",
        milestone: "M2",
    }
    .to_string())
}
