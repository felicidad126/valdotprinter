use std::path::{Path, PathBuf};

use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Scanners::{
    ImageScanner, ImageScannerColorMode, ImageScannerFormat, ImageScannerResolution,
    ImageScannerScanSource,
};
use windows::Storage::StorageFolder;
use windows::core::HSTRING;

use valprinter_core::device::WINDOWS_MODEL_NAME;
use valprinter_core::job::{ColorMode, ScanFormat, ScanSettings};

use crate::{Error, Result};

/// The HP scanner as WIA exposes it.
pub struct Scanner {
    pub name: String,
    inner: ImageScanner,
}

/// Finds the DeskJet 2300's scanner. `None` means the HP scan driver is not installed or the
/// printer is unplugged; the installer then offers the WinUSB fallback (PRD DV-9).
pub fn find_scanner() -> Result<Option<Scanner>> {
    let selector = ImageScanner::GetDeviceSelector().map_err(scan_err)?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .and_then(|op| op.join())
        .map_err(scan_err)?;
    for info in devices {
        let name = info.Name().map_err(scan_err)?.to_string_lossy();
        if !name.contains(WINDOWS_MODEL_NAME) {
            continue;
        }
        let id = info.Id().map_err(scan_err)?;
        let inner = ImageScanner::FromIdAsync(&id)
            .and_then(|op| op.join())
            .map_err(scan_err)?;
        return Ok(Some(Scanner { name, inner }));
    }
    Ok(None)
}

impl Scanner {
    /// Scans one page from the flatbed into `folder` and returns the files WIA wrote.
    pub fn scan_flatbed(&self, settings: &ScanSettings, folder: &Path) -> Result<Vec<PathBuf>> {
        settings
            .validate()
            .map_err(|e| Error::Scanner(e.to_string()))?;
        let config = self.inner.FlatbedConfiguration().map_err(scan_err)?;

        let wanted = match settings.format {
            ScanFormat::Pdf => ImageScannerFormat::Pdf,
            ScanFormat::Jpeg => ImageScannerFormat::Jpeg,
            ScanFormat::Png => ImageScannerFormat::Png,
        };
        // Not every driver writes PDF itself; fall back to JPEG and let the app wrap it.
        let format = if config.IsFormatSupported(wanted).unwrap_or(false) {
            wanted
        } else {
            log::warn!("driver cannot write {wanted:?}, scanning to JPEG");
            ImageScannerFormat::Jpeg
        };
        config.SetFormat(format).map_err(scan_err)?;
        config
            .SetDesiredResolution(ImageScannerResolution {
                DpiX: settings.dpi as f32,
                DpiY: settings.dpi as f32,
            })
            .map_err(scan_err)?;
        config
            .SetColorMode(match settings.color {
                ColorMode::Color => ImageScannerColorMode::Color,
                ColorMode::Grayscale => ImageScannerColorMode::Grayscale,
            })
            .map_err(scan_err)?;

        let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder))
            .and_then(|op| op.join())
            .map_err(scan_err)?;
        let result = self
            .inner
            .ScanFilesToFolderAsync(ImageScannerScanSource::Flatbed, &folder)
            .and_then(|op| op.join())
            .map_err(scan_err)?;

        let mut paths = Vec::new();
        for file in result.ScannedFiles().map_err(scan_err)? {
            paths.push(PathBuf::from(file.Path().map_err(scan_err)?.to_os_string()));
        }
        Ok(paths)
    }
}

fn scan_err(err: windows::core::Error) -> Error {
    Error::Scanner(err.message())
}
