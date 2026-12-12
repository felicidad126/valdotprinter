//! Copy is scan, then print. The 2335's firmware does not expose its copy function to a
//! host, so the app chains the two jobs itself: [`plan`] picks the scan and print settings,
//! the platform scans into a [`ScanImage`], and [`CopyPage`] lays that scan onto the
//! printable area row by row for the PCL3 GUI encoder.

use crate::job::{CopySettings, PrintQuality, PrintSettings, ScanFormat, ScanSettings};
use crate::pcl3gui::PageLayout;
use crate::{Error, Result};

/// Scanned paper is not pure white. Anything at least this bright prints as no ink, and
/// darker values are stretched to match, so the copy has no gray cast and blank areas
/// stay blank (which also lets the encoder skip them).
pub const PAPER_WHITE: u8 = 235;

/// Splits a copy request into the scan and the print that carry it out.
pub fn plan(copy: &CopySettings) -> (ScanSettings, PrintSettings) {
    let scan = ScanSettings {
        // 300 dpi is the flatbed's detail for a copy; draft halves it to scan faster. The
        // print side scales the scan to its own resolution.
        dpi: match copy.quality {
            PrintQuality::Draft => 150,
            PrintQuality::Normal | PrintQuality::Best => 300,
        },
        color: copy.color,
        // Raw-ish pages go straight back to the printer; no PDF wrapping needed.
        format: ScanFormat::Png,
        media: copy.media,
    };
    let print = PrintSettings {
        media: copy.media,
        color: copy.color,
        quality: copy.quality,
        copies: copy.copies.max(1),
        ..PrintSettings::default()
    };
    (scan, print)
}

/// A scanned page in memory: 8-bit RGB, row by row, no padding. Its top-left pixel is the
/// platen's origin corner, where the document's corner is placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanImage {
    pub width: u32,
    pub height: u32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub pixels: Vec<u8>,
}

impl ScanImage {
    pub fn validate(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 || self.dpi_x == 0 || self.dpi_y == 0 {
            return Err(Error::InvalidRaster(format!(
                "hasil scan {}×{} piksel, {}×{} dpi",
                self.width, self.height, self.dpi_x, self.dpi_y
            )));
        }
        let expected = self.width as usize * self.height as usize * 3;
        if self.pixels.len() != expected {
            return Err(Error::InvalidRaster(format!(
                "hasil scan butuh {expected} byte RGB, dapat {}",
                self.pixels.len()
            )));
        }
        Ok(())
    }
}

/// A scan laid onto one printed page at its original size, as a copier does: the sheet's
/// top-left corner is the platen's origin, the unprintable margins are cut off, and
/// whatever the scan does not cover stays white. Each printed pixel takes the scan pixel
/// under its centre, so 300 dpi scans print as clean 2×2 blocks at 600 dpi.
#[derive(Debug)]
pub struct CopyPage<'a> {
    scan: &'a ScanImage,
    layout: PageLayout,
    /// Scan column for each printed column, or `None` past the scan's right edge.
    columns: Vec<Option<usize>>,
    levels: [u8; 256],
}

impl<'a> CopyPage<'a> {
    pub fn new(scan: &'a ScanImage, layout: &PageLayout) -> Result<Self> {
        scan.validate()?;
        let columns = (0..layout.width)
            .map(|x| source(layout.left + x, layout.dpi, scan.dpi_x))
            .map(|sx| (sx < u64::from(scan.width)).then_some(sx as usize))
            .collect();
        let mut levels = [0u8; 256];
        for (v, out) in levels.iter_mut().enumerate() {
            *out = (v * 255 / usize::from(PAPER_WHITE)).min(255) as u8;
        }
        Ok(Self {
            scan,
            layout: *layout,
            columns,
            levels,
        })
    }

    /// Fills `row` (RGB, `layout.width` pixels) with printed row `y`.
    pub fn render_row(&self, y: u32, row: &mut [u8]) {
        debug_assert_eq!(row.len(), self.layout.row_bytes());
        let sy = source(self.layout.top + y, self.layout.dpi, self.scan.dpi_y);
        if sy >= u64::from(self.scan.height) {
            row.fill(0xFF);
            return;
        }
        let line_len = self.scan.width as usize * 3;
        let line = &self.scan.pixels[sy as usize * line_len..][..line_len];
        for (out, column) in row.chunks_exact_mut(3).zip(&self.columns) {
            match column {
                Some(sx) => {
                    let px = &line[sx * 3..sx * 3 + 3];
                    for c in 0..3 {
                        out[c] = self.levels[usize::from(px[c])];
                    }
                }
                None => out.fill(0xFF),
            }
        }
    }
}

/// The scan pixel under the centre of printed pixel `at` (both counted from the sheet's
/// edge).
fn source(at: u32, print_dpi: u32, scan_dpi: u32) -> u64 {
    (2 * u64::from(at) + 1) * u64::from(scan_dpi) / (2 * u64::from(print_dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::ColorMode;
    use crate::media::MediaSize;

    #[test]
    fn copy_keeps_media_and_colour() {
        let copy = CopySettings {
            copies: 2,
            color: ColorMode::Grayscale,
            media: MediaSize::F4,
            quality: PrintQuality::Best,
        };
        let (scan, print) = plan(&copy);
        assert_eq!(scan.media, MediaSize::F4);
        assert_eq!(scan.dpi, 300);
        assert_eq!(print.color, ColorMode::Grayscale);
        assert_eq!(print.copies, 2);
    }

    fn layout(quality: PrintQuality) -> PageLayout {
        PageLayout::new(&PrintSettings {
            quality,
            ..PrintSettings::default()
        })
    }

    /// An A4 scan at `dpi`, white with one black pixel at (`bx`, `by`).
    fn scan_with_dot(dpi: u32, bx: u32, by: u32, gray: u8) -> ScanImage {
        let (width, height) = MediaSize::A4.pixels(dpi);
        let mut pixels = vec![gray; width as usize * height as usize * 3];
        let i = (by as usize * width as usize + bx as usize) * 3;
        pixels[i..i + 3].copy_from_slice(&[0, 0, 0]);
        ScanImage {
            width,
            height,
            dpi_x: dpi,
            dpi_y: dpi,
            pixels,
        }
    }

    fn render(page: &CopyPage, y: u32) -> Vec<u8> {
        let mut row = vec![0; page.layout.row_bytes()];
        page.render_row(y, &mut row);
        row
    }

    #[test]
    fn scan_at_half_resolution_prints_as_2x2_blocks() {
        // Printable area starts 70 px (600 dpi) in, which is scan pixel 35 at 300 dpi.
        let l = layout(PrintQuality::Normal);
        assert_eq!((l.left, l.top), (70, 70));
        let scan = scan_with_dot(300, 36, 40, 255);
        let page = CopyPage::new(&scan, &l).unwrap();
        let black_at = |y: u32| -> Vec<usize> {
            render(&page, y)
                .chunks(3)
                .enumerate()
                .filter(|(_, p)| p == &[0, 0, 0])
                .map(|(x, _)| x)
                .collect()
        };
        // Scan (36, 40) covers sheet 72..74 × 80..82, printable 2..4 × 10..12.
        assert_eq!(black_at(9), Vec::<usize>::new());
        assert_eq!(black_at(10), vec![2, 3]);
        assert_eq!(black_at(11), vec![2, 3]);
        assert_eq!(black_at(12), Vec::<usize>::new());
    }

    #[test]
    fn paper_white_prints_as_no_ink() {
        let l = layout(PrintQuality::Draft);
        let scan = scan_with_dot(150, 0, 0, 240);
        let page = CopyPage::new(&scan, &l).unwrap();
        assert!(render(&page, l.height / 2).iter().all(|&b| b == 0xFF));

        let levels = page.levels;
        assert_eq!((levels[0], levels[235], levels[255]), (0, 255, 255));
        assert_eq!(levels[117], 126);
    }

    #[test]
    fn area_beyond_the_scan_is_white() {
        // A Letter scan is shorter than legal paper: the bottom of the page stays blank.
        let l = PageLayout::new(&PrintSettings {
            media: MediaSize::Legal,
            quality: PrintQuality::Draft,
            ..PrintSettings::default()
        });
        let (width, height) = MediaSize::Letter.pixels(150);
        let scan = ScanImage {
            width,
            height,
            dpi_x: 150,
            dpi_y: 150,
            pixels: vec![0; width as usize * height as usize * 3],
        };
        let page = CopyPage::new(&scan, &l).unwrap();
        assert!(render(&page, 10).iter().all(|&b| b == 0));
        assert!(render(&page, l.height - 1).iter().all(|&b| b == 0xFF));
    }

    #[test]
    fn rejects_a_broken_scan() {
        let scan = ScanImage {
            width: 10,
            height: 10,
            dpi_x: 300,
            dpi_y: 300,
            pixels: vec![0; 10],
        };
        assert!(CopyPage::new(&scan, &layout(PrintQuality::Normal)).is_err());
    }

    #[test]
    fn zero_copies_becomes_one() {
        let (_, print) = plan(&CopySettings::default());
        assert_eq!(print.copies, 1);
    }
}
