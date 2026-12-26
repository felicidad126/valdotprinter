//! Copy is scan, then print. The 2335's firmware does not expose its copy function to a
//! host, so the app chains the two jobs itself: [`plan`] picks the scan and print settings,
//! the platform scans into a [`ScanImage`], and [`CopyPage`] lays that scan onto the
//! printable area row by row for the PCL3 GUI encoder.

use crate::job::{CopySettings, PrintQuality, PrintSettings, ScanFormat, ScanSettings};
use crate::media::MediaSize;
use crate::pcl3gui::PageLayout;
use crate::scan_file::{Pixels, jpeg};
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
        // The scan goes straight back to the printer, never to a file, so neither WIA nor
        // LEDM looks at this.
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
    /// The JPEG a LEDM scan returns, scanned at `dpi` in both directions.
    pub fn from_jpeg(jpeg: &[u8], dpi: u32) -> Result<Self> {
        Self::from_pixels(jpeg::decode_rgb(jpeg)?, dpi)
    }

    /// The pixels a WIA scan returns, scanned at `dpi` in both directions. A gray scan gets
    /// three equal channels.
    pub fn from_pixels(pixels: Pixels, dpi: u32) -> Result<Self> {
        let image = Self {
            width: pixels.width,
            height: pixels.height,
            dpi_x: dpi,
            dpi_y: dpi,
            pixels: match pixels.components {
                1 => pixels.data.iter().flat_map(|&v| [v; 3]).collect(),
                _ => pixels.data,
            },
        };
        image.validate()?;
        Ok(image)
    }

    /// Copies `other` in at (`left`, `top`), at its physical size.
    fn paste(&mut self, other: &ScanImage, left: u32, top: u32) {
        let size = |pixels: u32, dpi: u32| pixels * self.dpi_x / dpi;
        let columns = size(other.width, other.dpi_x).min(self.width.saturating_sub(left));
        let rows = size(other.height, other.dpi_y).min(self.height.saturating_sub(top));
        for y in 0..rows {
            let from = source(y, self.dpi_y, other.dpi_y) as usize * other.width as usize;
            let to = (top + y) as usize * self.width as usize + left as usize;
            for x in 0..columns {
                let from = (from + source(x, self.dpi_x, other.dpi_x) as usize) * 3;
                let to = (to + x as usize) * 3;
                self.pixels[to..to + 3].copy_from_slice(&other.pixels[from..from + 3]);
            }
        }
    }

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

/// Both sides of a card, upright, on one sheet at their own size: in the middle across, the
/// front 70 mm from the top and the back below it.
pub fn card_sheet(front: &ScanImage, back: &ScanImage, media: MediaSize) -> Result<ScanImage> {
    front.validate()?;
    back.validate()?;
    let dpi = front.dpi_x;
    let (width, height) = media.pixels(dpi);
    let mut sheet = ScanImage {
        width,
        height,
        dpi_x: dpi,
        dpi_y: dpi,
        pixels: vec![0xFF; width as usize * height as usize * 3],
    };
    let px = |tenth_mm: u32| tenth_mm * dpi / 254;
    // The card itself is 85.6 × 54 mm; the scan has 4 mm more to its right and above it.
    let left = width.saturating_sub(px(856)) / 2;
    sheet.paste(front, left, px(660));
    sheet.paste(back, left, px(1460));
    Ok(sheet)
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
        let width = self.scan.width as usize;
        let (scan_rows, _) = self.scan.pixels.as_chunks::<3>();
        let line = &scan_rows[sy as usize * width..][..width];
        let (printed, _) = row.as_chunks_mut::<3>();
        for (out, column) in printed.iter_mut().zip(&self.columns) {
            *out = match column {
                Some(sx) => line[*sx].map(|v| self.levels[usize::from(v)]),
                None => [0xFF; 3],
            };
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
    fn ledm_jpeg_becomes_an_rgb_scan() {
        use crate::scan_file::jpeg::tests::{COLOR, GRAY, color_with_dnl};

        let color = ScanImage::from_jpeg(&color_with_dnl(), 200).unwrap();
        assert_eq!((color.width, color.height), (64, 48));
        assert_eq!((color.dpi_x, color.dpi_y), (200, 200));
        assert_eq!(color, ScanImage::from_jpeg(COLOR, 200).unwrap());

        let gray = ScanImage::from_jpeg(GRAY, 300).unwrap();
        assert_eq!(gray.pixels.len(), 64 * 48 * 3);
        assert!(
            gray.pixels
                .as_chunks::<3>()
                .0
                .iter()
                .all(|[r, g, b]| r == g && g == b)
        );
        // A 64-pixel scan at 200 dpi lands on the printed page at its own size.
        let page = CopyPage::new(&color, &layout(PrintQuality::Normal)).unwrap();
        assert_eq!(page.columns.iter().flatten().count(), 64 * 3 - 70);

        assert!(ScanImage::from_jpeg(b"\x89PNG", 300).is_err());
    }

    #[test]
    fn both_sides_of_a_card_share_a_sheet() {
        let side = |dpi: u32, color: [u8; 3]| {
            let (height, width) = MediaSize::Card.pixels(dpi);
            ScanImage {
                width,
                height,
                dpi_x: dpi,
                dpi_y: dpi,
                pixels: color.repeat(width as usize * height as usize),
            }
        };
        const RED: [u8; 3] = [255, 0, 0];
        const BLUE: [u8; 3] = [0, 0, 255];
        // The back was scanned at another resolution and still comes out at its size.
        let sheet = card_sheet(&side(150, RED), &side(300, BLUE), MediaSize::A4).unwrap();
        sheet.validate().unwrap();
        assert_eq!((sheet.width, sheet.height, sheet.dpi_x), (1240, 1754, 150));
        let at = |mm_x: f64, mm_y: f64| {
            let px = |mm: f64| (mm / 25.4 * 150.0) as usize;
            let i = (px(mm_y) * 1240 + px(mm_x)) * 3;
            <[u8; 3]>::try_from(&sheet.pixels[i..i + 3]).unwrap()
        };
        // The 90 mm wide scan starts where a card in the middle does, 62.2 mm across.
        assert_eq!([at(61.5, 80.0), at(63.0, 80.0)], [[255; 3], RED]);
        assert_eq!([at(151.5, 80.0), at(153.0, 80.0)], [RED, [255; 3]]);
        // Down: 58 mm of front from 66 mm on, and of back from 146 mm on.
        let column = [65.0, 67.0, 123.0, 125.0, 145.0, 147.0, 203.0, 205.0].map(|y| at(105.0, y));
        const W: [u8; 3] = [255; 3];
        assert_eq!(column, [W, RED, RED, W, W, BLUE, BLUE, W]);
    }

    #[test]
    fn zero_copies_becomes_one() {
        let (_, print) = plan(&CopySettings::default());
        assert_eq!(print.copies, 1);
    }
}
