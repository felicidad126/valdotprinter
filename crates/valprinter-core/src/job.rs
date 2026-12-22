//! Job model shared by the UI and the backends. Everything here crosses the Tauri bridge as
//! JSON, so field names are part of the UI contract.

use serde::{Deserialize, Serialize};

use crate::media::MediaSize;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    #[default]
    Color,
    Grayscale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintQuality {
    Draft,
    #[default]
    Normal,
    Best,
}

impl PrintQuality {
    /// Raster resolution sent to the printer, from HPLIP's PPD for this model: draft prints
    /// at 300 dpi, normal and best at 600 (best is a slower, heavier print mode).
    pub const fn dpi(self) -> u32 {
        match self {
            Self::Draft => 300,
            Self::Normal | Self::Best => 600,
        }
    }
}

/// The 2335 has no duplex unit, so two-sided printing is manual: odd pages first, then the
/// user turns the stack over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Duplex {
    #[default]
    Off,
    ManualLongEdge,
    ManualShortEdge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    pub media: MediaSize,
    pub color: ColorMode,
    pub quality: PrintQuality,
    pub copies: u16,
    pub duplex: Duplex,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self {
            media: MediaSize::default(),
            color: ColorMode::default(),
            quality: PrintQuality::default(),
            copies: 1,
            duplex: Duplex::default(),
        }
    }
}

impl PrintSettings {
    pub const MAX_COPIES: u16 = 99;

    pub fn validate(&self) -> Result<()> {
        if !(1..=Self::MAX_COPIES).contains(&self.copies) {
            return Err(Error::InvalidSettings(format!(
                "jumlah salinan harus 1 sampai {}",
                Self::MAX_COPIES
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanFormat {
    #[default]
    Pdf,
    Jpeg,
    Png,
}

impl ScanFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSettings {
    pub dpi: u32,
    pub color: ColorMode,
    pub format: ScanFormat,
    pub media: MediaSize,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self {
            dpi: 300,
            color: ColorMode::Color,
            format: ScanFormat::Pdf,
            media: MediaSize::A4,
        }
    }
}

impl ScanSettings {
    /// Resolutions offered in the UI. The scanner's own list comes from `/Scan/ScanCaps`
    /// (LEDM) or WIA properties and narrows this at runtime.
    pub const RESOLUTIONS: [u32; 5] = [100, 150, 200, 300, 600];

    pub fn validate(&self) -> Result<()> {
        if !Self::RESOLUTIONS.contains(&self.dpi) {
            return Err(Error::InvalidSettings(format!(
                "resolusi {} dpi tidak didukung",
                self.dpi
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CopySettings {
    pub copies: u16,
    pub color: ColorMode,
    pub media: MediaSize,
    pub quality: PrintQuality,
}

/// How large a file's page comes out on the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    /// As large as the printable area allows, smaller or larger than the original.
    #[default]
    Fit,
    /// 100%: a PDF page at its own size. An image has no size of its own, so for images the
    /// percentages count from [`Scale::Fit`].
    Full,
    ThreeQuarters,
    Half,
}

/// Which way a file's page lies on the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Turned when that makes a wide page fit the upright sheet better.
    #[default]
    Auto,
    Portrait,
    Landscape,
}

/// How to print a PDF or an image.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSettings {
    pub print: PrintSettings,
    /// Pages as the user typed them, see [`parse_pages`].
    pub pages: String,
    pub scale: Scale,
    pub orientation: Orientation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Pdf,
    Image,
}

/// A file that was opened for printing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub id: u32,
    pub name: String,
    pub kind: FileKind,
    pub pages: u32,
    pub bytes: u64,
}

/// Reads a page selection such as `1-3, 5, 8-` for a file of `count` pages. Pages count from
/// 1 and print in the order given, so `8-1` prints backwards. Nothing selects every page.
pub fn parse_pages(text: &str, count: u32) -> Result<Vec<u32>> {
    let invalid = |part: &str| {
        Error::InvalidSettings(format!("halaman \"{part}\" tidak dikenali. Contoh: 1-3, 5"))
    };
    let page = |number: &str, open_end: u32, part: &str| -> Result<u32> {
        let number = number.trim();
        if number.is_empty() {
            return Ok(open_end);
        }
        let page: u32 = number.parse().map_err(|_| invalid(part))?;
        if (1..=count).contains(&page) {
            Ok(page)
        } else {
            Err(Error::InvalidSettings(format!(
                "halaman {page} tidak ada, file ini punya {count} halaman"
            )))
        }
    };

    let mut pages = Vec::new();
    for part in text.split([',', ';']).map(str::trim) {
        match part.split_once(['-', '–']) {
            _ if part.is_empty() => {}
            Some((from, to)) if from.trim().is_empty() && to.trim().is_empty() => {
                return Err(invalid(part));
            }
            Some((from, to)) => {
                let (from, to) = (page(from, 1, part)?, page(to, count, part)?);
                if from <= to {
                    pages.extend(from..=to);
                } else {
                    pages.extend((to..=from).rev());
                }
            }
            None => pages.push(page(part, 1, part)?),
        }
    }
    if pages.is_empty() {
        pages.extend(1..=count);
    }
    Ok(pages)
}

/// Result of a print or copy job, shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOutcome {
    pub pages: u32,
    pub bytes_sent: u64,
}

/// Result of a scan: where the file was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanOutcome {
    pub path: String,
    pub pages: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        PrintSettings::default().validate().unwrap();
        ScanSettings::default().validate().unwrap();
    }

    #[test]
    fn page_selections() {
        let pages = |text| parse_pages(text, 8).map_err(|e| e.to_string());
        assert_eq!(pages(""), Ok((1..=8).collect()));
        assert_eq!(pages(" , "), Ok((1..=8).collect()));
        assert_eq!(pages("1-3, 5"), Ok(vec![1, 2, 3, 5]));
        assert_eq!(pages("7-;-2"), Ok(vec![7, 8, 1, 2]));
        assert_eq!(pages("3 – 1, 1"), Ok(vec![3, 2, 1, 1]));
        for (text, hint) in [
            ("9", "halaman 9 tidak ada, file ini punya 8 halaman"),
            ("0", "halaman 0 tidak ada"),
            ("2-90", "halaman 90 tidak ada"),
            ("dua", "\"dua\" tidak dikenali"),
            ("1-2-3", "\"1-2-3\" tidak dikenali"),
            ("-", "\"-\" tidak dikenali"),
            ("99999999999", "tidak dikenali"),
        ] {
            let err = pages(text).unwrap_err();
            assert!(err.contains(hint), "{text}: {err}");
        }
    }

    #[test]
    fn rejects_zero_copies() {
        let settings = PrintSettings {
            copies: 0,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    fn missing_fields_take_defaults() {
        let settings: PrintSettings = serde_json::from_str(r#"{"copies": 3}"#).unwrap();
        assert_eq!(settings.copies, 3);
        assert_eq!(settings.media, MediaSize::A4);
    }
}
