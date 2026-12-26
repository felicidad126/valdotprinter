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
        if self.media == MediaSize::Card {
            return Err(Error::InvalidSettings(
                "kartu bukan ukuran kertas untuk mencetak".into(),
            ));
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

/// Which sides of the paper one run prints. The 2335 has no duplex unit: the fronts come
/// first, then the user puts the stack back in for the backs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// One page on every sheet.
    #[default]
    All,
    Front,
    Back,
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
    pub side: Side,
}

/// What each sheet of a run gets, in feeding order: a page number, or nothing where the
/// back of a sheet stays blank but the sheet still has to go through.
///
/// Printed fronts pile up face up. Turned over as a whole, "blank side up and top of the
/// page down" as HP's guide says, the first sheet is in front again, so the backs print in
/// the same order. Blank backs at the end are left out: those sheets just stay in the tray.
pub fn sheet_sides(pages: &[u32], copies: u16, side: Side) -> Vec<Option<u32>> {
    let copy: Vec<Option<u32>> = match side {
        Side::All => pages.iter().copied().map(Some).collect(),
        Side::Front => pages.chunks(2).map(|sheet| Some(sheet[0])).collect(),
        Side::Back => pages.chunks(2).map(|sheet| sheet.get(1).copied()).collect(),
    };
    let mut sides = copy.repeat(usize::from(copies));
    while sides.last() == Some(&None) {
        sides.pop();
    }
    sides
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
    /// Pages the printer got, which is fewer than asked for after a cancel.
    pub pages: u32,
    pub bytes_sent: u64,
    #[serde(default)]
    pub cancelled: bool,
}

/// How far the running print or copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Progress {
    pub done: u32,
    pub total: u32,
}

/// The part of a page to keep, as shares of its width and height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Crop {
    /// All of it.
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        }
    }
}

/// Changes to a scanned page. They are applied when it is saved; the scan stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PageEdit {
    /// Quarter turns clockwise.
    pub turns: u8,
    /// Of the page as turned.
    pub crop: Crop,
    /// White paper and darker print.
    pub clear: bool,
}

impl PageEdit {
    /// What a fresh scan of `media` needs to stand upright. The scanner's origin is the front
    /// right corner of the glass and its lines run from the front to the back, so a card
    /// with its long side along the front comes out with its top on the right.
    pub fn for_scan(media: MediaSize) -> Self {
        Self {
            turns: if media == MediaSize::Card { 3 } else { 0 },
            ..Self::default()
        }
    }

    /// Another quarter turn clockwise. The cut keeps the same part of the page.
    pub fn turn(&mut self) {
        let Crop {
            left,
            top,
            right,
            bottom,
        } = self.crop;
        self.turns = (self.turns + 1) % 4;
        self.crop = Crop {
            left: 1.0 - bottom,
            top: left,
            right: 1.0 - top,
            bottom: right,
        };
    }
}

/// A page that was scanned but not saved yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedPage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

/// Which scanned page to save, and how.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageChoice {
    pub id: u32,
    pub edit: PageEdit,
}

/// The two sides of a card to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardSide {
    Front,
    Back,
}

/// Result of saving scans: where they went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanOutcome {
    /// Where the user finds the file, or the first of them.
    pub path: String,
    pub pages: u32,
    /// Images hold one page each, so several pages become several files.
    pub files: u32,
    /// What opens it: the path on Windows, a content URI on Android.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Print,
    Scan,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Done,
    Cancelled,
    Failed,
}

/// One line of the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub task: Task,
    pub name: String,
    /// Pages printed or scanned, out of `planned`.
    pub pages: u32,
    pub planned: u32,
    /// Milliseconds since 1970, UTC.
    pub time: u64,
    pub ending: Ending,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What opens a scan, see [`ScanOutcome::open`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// Whether the app still has the printed file, to print it again.
    #[serde(default)]
    pub kept: bool,
}

/// Newest first, with the pages printed lately for the monthly count: (time, pages).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub entries: Vec<HistoryEntry>,
    pub printed: Vec<(u64, u32)>,
}

/// Facts about this installation for the settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub version: String,
    pub android: bool,
    pub scan_folder: String,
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
    fn two_sided_sheets_stay_in_step() {
        let front = |pages: &[u32], copies| sheet_sides(pages, copies, Side::Front);
        let back = |pages: &[u32], copies| sheet_sides(pages, copies, Side::Back);
        let four = [1, 2, 3, 4];
        assert_eq!(sheet_sides(&four, 1, Side::All).len(), 4);
        assert_eq!(front(&four, 1), [Some(1), Some(3)]);
        assert_eq!(back(&four, 1), [Some(2), Some(4)]);

        // The last sheet of an odd count has no back. With more copies behind it, it has to
        // go through anyway, or every later back would land on the wrong sheet.
        let three = [1, 2, 3];
        assert_eq!(back(&three, 1), [Some(2)]);
        assert_eq!(front(&three, 2), [Some(1), Some(3), Some(1), Some(3)]);
        assert_eq!(back(&three, 2), [Some(2), None, Some(2)]);
        assert_eq!(back(&[5], 3), []);
    }

    #[test]
    fn a_card_is_no_paper() {
        let settings = PrintSettings {
            media: MediaSize::Card,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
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
