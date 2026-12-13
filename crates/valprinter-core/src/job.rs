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
