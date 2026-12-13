use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Scanners::{
    ImageScanner, ImageScannerAutoCroppingMode, ImageScannerColorMode,
    ImageScannerFlatbedConfiguration, ImageScannerFormat, ImageScannerResolution,
    ImageScannerScanSource,
};
use windows::Foundation::Rect;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Storage::{FileAccessMode, StorageFile, StorageFolder};
use windows::core::HSTRING;

use valprinter_core::copy::ScanImage;
use valprinter_core::device::WINDOWS_MODEL_NAME;
use valprinter_core::job::{ColorMode, ScanFormat, ScanSettings};
use valprinter_core::media::MediaSize;

use crate::{Error, Result};

/// What a copy asks the driver for, best first. JPEG smears text edges, and the copy would
/// print the smear, so it is the last resort.
const COPY_FORMATS: [ImageScannerFormat; 4] = [
    ImageScannerFormat::Png,
    ImageScannerFormat::DeviceIndependentBitmap,
    ImageScannerFormat::Tiff,
    ImageScannerFormat::Jpeg,
];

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
        let wanted = match settings.format {
            ScanFormat::Pdf => ImageScannerFormat::Pdf,
            ScanFormat::Jpeg => ImageScannerFormat::Jpeg,
            ScanFormat::Png => ImageScannerFormat::Png,
        };
        // Not every driver writes PDF itself; fall back to JPEG and let the app wrap it.
        let files = self.scan_files(settings, &[wanted, ImageScannerFormat::Jpeg], folder)?;
        files
            .iter()
            .map(|file| Ok(PathBuf::from(file.Path().map_err(scan_err)?.to_os_string())))
            .collect()
    }

    /// Scans one page for a copy and reads it back as RGB. WIA only writes files, so the
    /// scan goes through a fresh folder under `work_dir`, removed again before this returns.
    pub fn scan_image(&self, settings: &ScanSettings, work_dir: &Path) -> Result<ScanImage> {
        let folder = WorkFolder::create(work_dir)?;
        let files = self.scan_files(settings, &COPY_FORMATS, &folder.0)?;
        let file = files
            .first()
            .ok_or_else(|| Error::Scanner("scanner tidak menghasilkan file".into()))?;
        let resolution = self
            .inner
            .FlatbedConfiguration()
            .and_then(|config| config.ActualResolution())
            .unwrap_or_default();
        let image = decode(file, resolution).map_err(scan_err)?;
        image
            .validate()
            .map_err(|e| Error::Scanner(e.to_string()))?;
        log::info!(
            "scanned {}×{} px at {}×{} dpi",
            image.width,
            image.height,
            image.dpi_x,
            image.dpi_y
        );
        Ok(image)
    }

    /// Sets the flatbed up for `settings`, scans one page into `folder` and returns the files.
    /// `formats` is the driver's file format in order of preference.
    fn scan_files(
        &self,
        settings: &ScanSettings,
        formats: &[ImageScannerFormat],
        folder: &Path,
    ) -> Result<Vec<StorageFile>> {
        settings
            .validate()
            .map_err(|e| Error::Scanner(e.to_string()))?;
        let config = self.inner.FlatbedConfiguration().map_err(scan_err)?;

        let format = formats
            .iter()
            .copied()
            .find(|&f| config.IsFormatSupported(f).unwrap_or(false))
            .unwrap_or(ImageScannerFormat::Jpeg);
        if formats.first() != Some(&format) {
            log::warn!(
                "driver cannot write {:?}, scanning to {format:?}",
                formats[0]
            );
        }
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
        // The whole platen is the fallback: a copy still lines up, it just scans more glass.
        if let Err(err) = select_paper(&config, settings.media) {
            log::warn!(
                "scanning the whole platen, scan region rejected: {}",
                err.message()
            );
        }

        let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder))
            .and_then(|op| op.join())
            .map_err(scan_err)?;
        let result = self
            .inner
            .ScanFilesToFolderAsync(ImageScannerScanSource::Flatbed, &folder)
            .and_then(|op| op.join())
            .map_err(scan_err)?;
        Ok(result
            .ScannedFiles()
            .map_err(scan_err)?
            .into_iter()
            .collect())
    }
}

/// Scans the paper's area from the platen's origin corner rather than the whole glass. F4
/// and Legal are longer than the 2335's glass, so they get as much as it holds.
fn select_paper(
    config: &ImageScannerFlatbedConfiguration,
    media: MediaSize,
) -> windows::core::Result<()> {
    // The driver ignores the region unless auto-cropping is off.
    if config
        .IsAutoCroppingModeSupported(ImageScannerAutoCroppingMode::Disabled)
        .unwrap_or(false)
    {
        config.SetAutoCroppingMode(ImageScannerAutoCroppingMode::Disabled)?;
    }
    let max = config.MaxScanArea()?;
    let (width, height) = media.tenth_mm();
    config.SetSelectedScanRegion(Rect {
        X: 0.0,
        Y: 0.0,
        // Inches, which are 254 tenths of a millimetre.
        Width: (width as f32 / 254.0).min(max.Width),
        Height: (height as f32 / 254.0).min(max.Height),
    })
}

/// Reads a scanned file back as 8-bit RGB through WIC, which decodes any format the
/// driver may have written.
fn decode(file: &StorageFile, scanned: ImageScannerResolution) -> windows::core::Result<ScanImage> {
    let stream = file.OpenAsync(FileAccessMode::Read)?.join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (width, height) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    // WIA reports the resolution it scanned at; the file's own tag is the fallback.
    let dpi = |reported: f32, tagged: f64| {
        let dpi = if reported > 0.0 {
            f64::from(reported)
        } else {
            tagged
        };
        dpi.round() as u32
    };
    let dpi_x = dpi(scanned.DpiX, decoder.DpiX()?);
    let dpi_y = dpi(scanned.DpiY, decoder.DpiY()?);

    let rgba = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Ignore,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?
        .DetachPixelData()?;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
    for px in rgba.as_chunks::<4>().0 {
        pixels.extend_from_slice(&px[..3]);
    }
    Ok(ScanImage {
        width,
        height,
        dpi_x,
        dpi_y,
        pixels,
    })
}

/// A folder for one scan, deleted with whatever WIA wrote into it.
struct WorkFolder(PathBuf);

impl WorkFolder {
    fn create(parent: &Path) -> Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = parent.join(format!("scan-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path)
            .map_err(|e| Error::Scanner(format!("folder sementara {}: {e}", path.display())))?;
        Ok(Self(path))
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.0) {
            log::warn!("could not remove {}: {err}", self.0.display());
        }
    }
}

fn scan_err(err: windows::core::Error) -> Error {
    Error::Scanner(err.message())
}
