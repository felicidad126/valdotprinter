//! Page geometry for the DeskJet 2300, as CUPS lays it out from HPLIP's PPD.
//!
//! The numbers come from the "Pyramid15" class in HPLIP's `hpcups.drv` (paper sizes,
//! 8.4 pt margins on every side, `HPMechOffset` 117) and are turned into pixels the way
//! libcups' `cupsRasterInterpretPPD` does, because hpcups derives its page commands from
//! that header. The `hpcups-compare` tool checks every size and resolution against libcups.

use crate::job::{ColorMode, PrintQuality, PrintSettings};
use crate::media::MediaSize;

/// Unprintable margin on each side: 8.4 pt, in hundredths of a point.
const MARGIN: u32 = 840;
/// `HPMechOffset` for this class, in thousandths of an inch.
const MECH_OFFSET: u32 = 117;

/// Where the printable area of one page lies, and the PCL values that describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLayout {
    /// Raster resolution, the same across and down.
    pub dpi: u32,
    /// Printable width in pixels. Every row sent to the printer has this many pixels.
    pub width: u32,
    /// Printable height in pixels: the number of rows in a page.
    pub height: u32,
    /// Offset of the printable area from the left and top edges of the sheet, in pixels.
    pub left: u32,
    pub top: u32,
    pub(crate) pcl_size_id: u32,
    /// `ESC&l#M`: 0 for plain paper, 5 for photo paper (`cupsMediaType` in the PPD).
    pub(crate) media_type: u32,
    /// `ESC*p#Y`: the printable area's top relative to where the printer starts the page.
    pub(crate) y_offset: i32,
    /// `ESC*o#M`: hpcups' print quality value (`OutputType` in the PPD).
    pub(crate) print_quality: i32,
    /// 0 for colour; otherwise the grayscale mode in `ESC*o5W 0B 01`.
    pub(crate) gray_mode: u8,
}

impl PageLayout {
    pub fn new(settings: &PrintSettings) -> Self {
        let (dpi, print_quality) = quality(settings);
        Self::at(settings, dpi, print_quality)
    }

    /// The same page at screen resolution, to show what will be printed.
    pub fn preview(settings: &PrintSettings, dpi: u32) -> Self {
        Self::at(settings, dpi, 0)
    }

    fn at(settings: &PrintSettings, dpi: u32, print_quality: i32) -> Self {
        let (pcl_size_id, page_w, page_h) = paper(settings.media);

        // libcups: PageSize and ImagingBoundingBox truncate to whole points; cupsWidth and
        // cupsHeight round the exact printable size to whole pixels.
        let to_px = |hundredths: u32| (hundredths * dpi + 3600) / 7200;
        let page_h_pt = page_h / 100;
        let bbox_top_pt = (page_h - MARGIN) / 100;
        // hpcups' printable_start_y, then minus the mechanism offset.
        let start_y = (page_h_pt - bbox_top_pt) * dpi / 72;
        let y_offset = start_y as i32 - (MECH_OFFSET * dpi / 1000) as i32;

        Self {
            dpi,
            width: to_px(page_w - 2 * MARGIN),
            height: to_px(page_h - 2 * MARGIN),
            left: to_px(MARGIN),
            top: to_px(MARGIN),
            pcl_size_id,
            media_type: match settings.media {
                MediaSize::Photo4R => 5,
                _ => 0,
            },
            y_offset,
            print_quality,
            gray_mode: match settings.color {
                ColorMode::Color => 0,
                // PPD "KGray": grayscale with black ink only. ("CMYGray" would be 1.)
                ColorMode::Grayscale => 2,
            },
        }
    }

    /// The whole sheet in pixels: the printable area and the margins around it.
    pub fn sheet(&self) -> (u32, u32) {
        (self.width + 2 * self.left, self.height + 2 * self.top)
    }

    /// Bytes in one RGB row.
    pub fn row_bytes(&self) -> usize {
        self.width as usize * 3
    }
}

/// PCL page size id and the sheet in hundredths of a point, from `hpcups.drv`.
fn paper(media: MediaSize) -> (u32, u32, u32) {
    match media {
        // `PrintSettings::validate` turns a card away; it is no paper size.
        MediaSize::A4 | MediaSize::Card => (26, 59544, 84168),
        MediaSize::Letter => (2, 61200, 79200),
        MediaSize::Legal => (3, 61200, 100800),
        // The printer knows folio as 8.5 × 13 in (215.9 × 330.2 mm).
        MediaSize::F4 => (10, 61200, 93600),
        MediaSize::Photo4R => (74, 28800, 43200),
    }
}

/// Resolution and `OutputType` for each quality, from the PPD's `OutputMode` choices. The PPD
/// rules out draft on photo paper, so that prints as normal.
fn quality(settings: &PrintSettings) -> (u32, i32) {
    match settings.quality {
        PrintQuality::Draft if settings.media == MediaSize::Photo4R => (600, 0),
        PrintQuality::Draft => (300, -2),
        PrintQuality::Normal => (600, 0),
        PrintQuality::Best => (600, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(media: MediaSize, quality: PrintQuality) -> PageLayout {
        PageLayout::new(&PrintSettings {
            media,
            quality,
            ..PrintSettings::default()
        })
    }

    /// Values printed by `tools/hpcups-compare/mkraster` (libcups) for the HPLIP PPD.
    #[test]
    fn matches_libcups_header() {
        let cases = [
            (MediaSize::A4, PrintQuality::Draft, 2411, 3437, -2),
            (MediaSize::A4, PrintQuality::Normal, 4822, 6874, -4),
            (MediaSize::Letter, PrintQuality::Draft, 2480, 3230, 2),
            (MediaSize::Letter, PrintQuality::Best, 4960, 6460, 5),
            (MediaSize::Legal, PrintQuality::Normal, 4960, 8260, 5),
            (MediaSize::F4, PrintQuality::Draft, 2480, 3830, 2),
            (MediaSize::F4, PrintQuality::Normal, 4960, 7660, 5),
            (MediaSize::Photo4R, PrintQuality::Draft, 2260, 3460, 5),
            (MediaSize::Photo4R, PrintQuality::Best, 2260, 3460, 5),
        ];
        for (media, q, w, h, y) in cases {
            let l = layout(media, q);
            assert_eq!(
                (l.width, l.height, l.y_offset),
                (w, h, y),
                "{media:?} {q:?}"
            );
        }
    }

    #[test]
    fn preview_has_the_printed_page_shape() {
        let settings = PrintSettings::default();
        let page = PageLayout::preview(&settings, 100);
        assert_eq!((page.width, page.height, page.left), (804, 1146, 12));
        assert_eq!(page.sheet(), (828, 1170));
    }

    #[test]
    fn margins_are_8_4_points() {
        let l = layout(MediaSize::A4, PrintQuality::Normal);
        assert_eq!((l.left, l.top), (70, 70));
        let l = layout(MediaSize::A4, PrintQuality::Draft);
        assert_eq!((l.left, l.top), (35, 35));
    }
}
