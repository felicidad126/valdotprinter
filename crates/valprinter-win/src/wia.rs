//! Scanning through the WIA 2.0 COM interfaces, the ones Windows Fax and Scan and other
//! desktop scan apps use. The page arrives as a BMP, the one format every flatbed driver
//! has to support, and `valprinter-core` turns it into the user's file.
//!
//! v0.1.0 used `Windows.Devices.Scanners` instead. On a real DeskJet 2335 that failed with
//! "An async operation was not properly started" and "The parameter is incorrect", without
//! saying which step went wrong. Here every step names itself in its error.

mod props;
#[cfg(test)]
mod tests;
mod transfer;

use windows::Win32::Devices::ImageAcquisition::{
    IWiaDevMgr2, IWiaItem2, IWiaPropertyStorage, IWiaTransfer, WIA_CATEGORY_FLATBED,
    WIA_DATA_COLOR, WIA_DATA_GRAYSCALE, WIA_DEVINFO_ENUM_ALL, WIA_DEVINFO_ENUM_LOCAL,
    WIA_DIP_DEV_ID, WIA_DIP_DEV_NAME, WIA_DIP_PNP_ID, WIA_ERROR_BUSY, WIA_ERROR_COVER_OPEN,
    WIA_ERROR_DEVICE_COMMUNICATION, WIA_ERROR_DEVICE_LOCKED, WIA_ERROR_EXCEPTION_IN_DRIVER,
    WIA_ERROR_GENERAL_ERROR, WIA_ERROR_INCORRECT_HARDWARE_SETTING,
    WIA_ERROR_INVALID_DRIVER_RESPONSE, WIA_ERROR_OFFLINE, WIA_ERROR_USER_INTERVENTION,
    WIA_ERROR_WARMING_UP, WIA_INTENT_IMAGE_TYPE_COLOR, WIA_INTENT_IMAGE_TYPE_GRAYSCALE,
    WIA_IPA_DATATYPE, WIA_IPA_FORMAT, WIA_IPA_TYMED, WIA_IPS_CUR_INTENT, WIA_IPS_XEXTENT,
    WIA_IPS_XPOS, WIA_IPS_XRES, WIA_IPS_YEXTENT, WIA_IPS_YPOS, WIA_IPS_YRES,
    WIA_S_NO_DEVICE_AVAILABLE, WiaDevMgr2, WiaImgFmt_BMP,
};
use windows::Win32::Foundation::{ERROR_SERVICE_DISABLED, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    TYMED_FILE,
};
use windows::core::{BSTR, HRESULT, Interface};

use valprinter_core::device::{DESKJET_2300_PRODUCT_ID, HP_VENDOR_ID};
use valprinter_core::job::{ColorMode, ScanSettings};
use valprinter_core::media::MediaSize;
use valprinter_core::scan_file::{Pixels, bmp, jpeg};

use crate::{Error, Result};
use props::Props;
use transfer::Receiver;

/// The HP scanner as WIA lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scanner {
    pub name: String,
    id: String,
}

/// One scanned page.
#[derive(Debug)]
pub struct Scan {
    pub pixels: Pixels,
    /// The resolution the driver really used, in both directions.
    pub dpi: u32,
}

/// What WIA knows about the DeskJet 2300's scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannerSearch {
    Found(Scanner),
    /// The scan driver is installed, but Windows does not see the scanner connected.
    Disconnected {
        name: String,
    },
    /// WIA does not know the scanner at all. `others` names the scanners it does know.
    Missing {
        others: Vec<String>,
    },
}

/// Looks for the DeskJet 2300's scanner. This only reads WIA's device lists and does not
/// open the scanner, so it is safe to call while a scan runs.
pub fn find_scanner() -> Result<ScannerSearch> {
    let _com = Apartment::enter()?;
    let connected = list_devices(WIA_DEVINFO_ENUM_LOCAL)?;
    if let Some(scanner) = connected.iter().find(|d| d.is_deskjet()) {
        return Ok(ScannerSearch::Found(Scanner {
            name: scanner.name.clone(),
            id: scanner.id.clone(),
        }));
    }
    // This list also has installed scanners that are not connected right now, which tells a
    // missing driver from a cable that does not get through.
    let known = list_devices(WIA_DEVINFO_ENUM_ALL)?;
    log::debug!("no DeskJet scanner; connected: {connected:?}, known: {known:?}");
    Ok(match known.iter().find(|d| d.is_deskjet()) {
        Some(device) => ScannerSearch::Disconnected {
            name: device.name.clone(),
        },
        None => ScannerSearch::Missing {
            others: known.into_iter().map(|d| d.name).collect(),
        },
    })
}

/// An entry of WIA's device list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Device {
    name: String,
    id: String,
    /// Windows' hardware path, with the USB ids of a USB scanner. Empty if WIA has none.
    pnp_id: String,
}

impl Device {
    /// The name comes from the driver's INF file and need not be the print queue's, so a
    /// shortened one ("HP DJ 2300 series") or the printer's USB ids count too.
    fn is_deskjet(&self) -> bool {
        let name = self.name.to_uppercase();
        let usb_ids = format!("VID_{HP_VENDOR_ID:04X}&PID_{DESKJET_2300_PRODUCT_ID:04X}");
        name.contains("2300") && (name.contains("DESKJET") || name.contains("DJ"))
            || self.pnp_id.to_uppercase().contains(&usb_ids)
    }
}

fn list_devices(which: u32) -> Result<Vec<Device>> {
    let step = failed("membaca daftar scanner");
    let list = match unsafe { manager()?.EnumDeviceInfo(which as i32) } {
        Err(err) if err.code() == WIA_S_NO_DEVICE_AVAILABLE => return Ok(Vec::new()),
        list => list.map_err(&step)?,
    };
    let mut devices = Vec::new();
    loop {
        let (mut device, mut fetched) = (None, 0);
        unsafe { list.Next(1, &mut device, &mut fetched) }.map_err(&step)?;
        let Some(device) = device else {
            return Ok(devices);
        };
        let props = Props(&device);
        devices.push(Device {
            name: props.string(WIA_DIP_DEV_NAME).map_err(&step)?,
            id: props.string(WIA_DIP_DEV_ID).map_err(&step)?,
            pnp_id: props.string(WIA_DIP_PNP_ID).unwrap_or_default(),
        });
    }
}

impl Scanner {
    /// Scans one page from the flatbed.
    pub fn scan(&self, settings: &ScanSettings) -> Result<Scan> {
        settings
            .validate()
            .map_err(|e| Error::Scanner(e.to_string()))?;
        log::info!(
            "scanning on {:?} ({}) with {settings:?}",
            self.name,
            self.id
        );
        let _com = Apartment::enter()?;
        let root = unsafe { manager()?.CreateDevice(0, &BSTR::from(self.id.as_str())) }
            .map_err(failed("membuka scanner"))?;
        let flatbed: IWiaPropertyStorage = flatbed(&root)?
            .cast()
            .map_err(failed("membaca pengaturan scanner"))?;
        acquire(&flatbed, settings)
    }
}

fn manager() -> Result<IWiaDevMgr2> {
    unsafe { CoCreateInstance(&WiaDevMgr2, None, CLSCTX_LOCAL_SERVER) }
        .map_err(failed("menghubungi layanan WIA"))
}

/// The scanner's glass, a child of the device's root item.
fn flatbed(root: &IWiaItem2) -> Result<IWiaItem2> {
    let step = failed("mencari kaca scanner");
    let children = unsafe { root.EnumChildItems(None) }.map_err(&step)?;
    loop {
        let (mut item, mut fetched) = (None, 0);
        unsafe { children.Next(1, &mut item, &mut fetched) }.map_err(&step)?;
        let Some(item) = item else {
            return Err(Error::Scanner(
                "driver scan tidak menyediakan kaca scanner (flatbed)".into(),
            ));
        };
        let category = unsafe { item.GetItemCategory() }.map_err(&step)?;
        if category == WIA_CATEGORY_FLATBED {
            return Ok(item);
        }
        log::info!("skipping WIA item of category {category:?}");
    }
}

/// Sets `flatbed` up for `settings`, scans, and decodes what the driver sends.
fn acquire(flatbed: &IWiaPropertyStorage, settings: &ScanSettings) -> Result<Scan> {
    let dpi = configure(&Props(flatbed), settings)?;

    let transfer: IWiaTransfer = flatbed.cast().map_err(failed("menyiapkan scan"))?;
    let receiver = Receiver::new();
    unsafe { transfer.Download(0, &receiver.callback()) }.map_err(failed("memindai"))?;
    let image = receiver
        .take_image()
        .ok_or_else(|| Error::Scanner("scanner tidak mengirim gambar".into()))?;
    log::info!("WIA sent {} bytes at {dpi} dpi", image.len());

    let mut pixels = decode(image)?;
    if settings.color == ColorMode::Grayscale {
        pixels = pixels.into_gray();
    }
    log::info!(
        "scanned {}×{} px, {} component(s)",
        pixels.width,
        pixels.height,
        pixels.components
    );
    Ok(Scan { pixels, dpi })
}

/// Writes the scan settings, in the order WIA wants them: each one narrows the valid
/// values of the next. Returns the resolution the driver settled on.
///
/// Only the resolution can fail the scan. The other settings have a usable fallback, and
/// what the driver sends is checked afterwards anyway.
fn configure(props: &Props, settings: &ScanSettings) -> Result<u32> {
    let optional = |what: &str, result: windows::core::Result<()>| {
        if let Err(err) = &result {
            log::warn!("driver rejected {what}: {}", describe(err));
        }
        result.is_ok()
    };
    optional("BMP", props.set_guid(WIA_IPA_FORMAT, &WiaImgFmt_BMP));
    optional("file transfer", props.set(WIA_IPA_TYMED, TYMED_FILE.0));

    let (data_type, intent) = match settings.color {
        ColorMode::Color => (WIA_DATA_COLOR, WIA_INTENT_IMAGE_TYPE_COLOR),
        ColorMode::Grayscale => (WIA_DATA_GRAYSCALE, WIA_INTENT_IMAGE_TYPE_GRAYSCALE),
    };
    if !optional("data type", props.set(WIA_IPA_DATATYPE, data_type as i32)) {
        optional("intent", props.set(WIA_IPS_CUR_INTENT, intent as i32));
    }

    let step = failed("mengatur resolusi");
    for id in [WIA_IPS_XRES, WIA_IPS_YRES] {
        props.set_closest(id, settings.dpi as i32).map_err(&step)?;
    }
    let x = props.number(WIA_IPS_XRES).map_err(&step)?;
    let y = props.number(WIA_IPS_YRES).map_err(&step)?;
    let dpi = u32::try_from(x)
        .ok()
        .filter(|&dpi| dpi > 0 && x == y)
        .ok_or_else(|| Error::Scanner(format!("driver memilih resolusi {x}×{y} dpi")))?;
    if dpi != settings.dpi {
        log::warn!("driver scans at {dpi} dpi instead of {}", settings.dpi);
    }

    // The whole platen is the fallback: a copy still lines up, it just scans more glass.
    optional("scan area", select_paper(props, settings.media, dpi));
    Ok(dpi)
}

/// Scans the paper's area from the platen's origin corner rather than the whole glass. F4
/// and Legal are longer than the 2335's glass, so they get as much as it holds.
fn select_paper(props: &Props, media: MediaSize, dpi: u32) -> windows::core::Result<()> {
    let (width, height) = media.pixels(dpi);
    props.set_closest(WIA_IPS_XPOS, 0)?;
    props.set_closest(WIA_IPS_YPOS, 0)?;
    props.set_closest(WIA_IPS_XEXTENT, width as i32)?;
    props.set_closest(WIA_IPS_YEXTENT, height as i32)
}

/// A driver that ignores the BMP request most likely sends its own JPEG.
fn decode(image: Vec<u8>) -> Result<Pixels> {
    let pixels = if bmp::is_bmp(&image) {
        bmp::decode(image)
    } else if image.starts_with(&[0xFF, 0xD8]) {
        jpeg::decode(&image)
    } else {
        let start = &image[..image.len().min(8)];
        return Err(Error::Scanner(format!(
            "format gambar tidak dikenal ({start:02X?})"
        )));
    };
    pixels.map_err(|e| Error::Scanner(e.to_string()))
}

/// Keeps COM initialised on this thread. Declare it before any COM object, so that it is
/// dropped after them.
struct Apartment {
    entered: bool,
}

impl Apartment {
    fn enter() -> Result<Self> {
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // The thread already belongs to a single-threaded apartment, which works as well.
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self { entered: false });
        }
        result.ok().map_err(failed("menyiapkan COM"))?;
        Ok(Self { entered: true })
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            unsafe { CoUninitialize() };
        }
    }
}

/// Turns a COM error into "gagal <step>: <reason> (<code>)", so a report from the user
/// says where the scan stopped.
fn failed(step: &'static str) -> impl Fn(windows::core::Error) -> Error {
    move |err| Error::Scanner(format!("gagal {step}: {}", describe(&err)))
}

fn describe(err: &windows::core::Error) -> String {
    let code = err.code();
    let reason = match explain(code) {
        Some(reason) => reason.to_string(),
        None => err.message(),
    };
    // Windows has no text for some codes, such as those of a missing COM class.
    let reason = match reason.trim() {
        "" => "error tidak dikenal",
        reason => reason,
    };
    format!("{reason} (0x{:08X})", code.0)
}

/// What the user can do about the errors Windows has no useful text for.
fn explain(code: HRESULT) -> Option<&'static str> {
    Some(match code {
        WIA_ERROR_OFFLINE => "Scanner offline. Cek kabel USB dan daya printer.",
        WIA_ERROR_BUSY | WIA_ERROR_DEVICE_LOCKED => {
            "Scanner sedang dipakai. Tutup app scan lain, tunggu sebentar, lalu coba lagi."
        }
        WIA_ERROR_WARMING_UP => "Scanner sedang bersiap. Tunggu sebentar lalu coba lagi.",
        WIA_ERROR_COVER_OPEN => "Tutup scanner terbuka.",
        WIA_ERROR_USER_INTERVENTION => "Printer butuh perhatian. Cek lampu dan layar printer.",
        WIA_ERROR_DEVICE_COMMUNICATION => {
            "Komunikasi dengan scanner terputus. Cabut lalu colok lagi kabel USB."
        }
        WIA_ERROR_GENERAL_ERROR
        | WIA_ERROR_EXCEPTION_IN_DRIVER
        | WIA_ERROR_INVALID_DRIVER_RESPONSE
        | WIA_ERROR_INCORRECT_HARDWARE_SETTING => {
            "Driver scan HP bermasalah. Matikan lalu nyalakan printer, dan coba lagi."
        }
        code if code == ERROR_SERVICE_DISABLED.to_hresult() => {
            "Layanan Windows Image Acquisition (WIA) dimatikan di laptop ini."
        }
        _ => return None,
    })
}
