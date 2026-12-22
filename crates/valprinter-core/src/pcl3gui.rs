//! PCL3 GUI encoder for the DeskJet 2300 series.
//!
//! Ported from hpcups in HPLIP (`Encapsulator.cpp`, `Pcl3Gui2.cpp`, `Job.cpp`, `Mode10.cpp`,
//! `PrinterCommands.h`; BSD-3-Clause, © HP). HPLIP drives this printer as `pcl3gui2`: RGB
//! rows in compression mode 10, no separate black plane.
//!
//! Upstream also runs an "Ernie" smoothing filter before mode 10. It is not ported: its
//! source is GPL-2.0-or-later, and Debian and Ubuntu have shipped hpcups without it since
//! 2016. The printer gets valid mode 10 rows either way; for the same pixels this encoder
//! produces the same bytes as Debian's and Ubuntu's hpcups, which `tools/hpcups-compare`
//! checks.

mod layout;
mod mode10;

pub use layout::PageLayout;

use crate::job::PrintSettings;
use crate::{Error, Result};
use mode10::Mode10;

/// `ESC E`: printer reset.
pub const RESET: &[u8] = b"\x1bE";
/// Universal Exit Language: leaves the current language and returns to PJL.
pub const UEL: &[u8] = b"\x1b%-12345X";
/// Language name hpcups' `Pcl3Gui2` encapsulator passes to `@PJL ENTER LANGUAGE`.
pub const LANGUAGE: &str = "PCL3GUI";

/// `ESC*o5W 0D 03 00`, then a two-byte media subtype: `MediaSubtypeSeq`.
const MEDIA_SUBTYPE: &[u8] = b"\x1b*o5W\x0d\x03\x00";
/// `ESC*o5W 0B 01 00 00`, then the grayscale mode: `GrayscaleSeq`.
const GRAYSCALE: &[u8] = b"\x1b*o5W\x0b\x01\x00\x00";
/// `ESC*r1A`: start raster graphics.
const RASTER_START: &[u8] = b"\x1b*r1A";
/// `ESC*rC` ends raster graphics, form feed ejects the page.
const PAGE_END: &[u8] = b"\x1b*rC\x0c";

/// One page of 8-bit RGB pixels, row by row, no padding. It must be exactly the printable
/// area of the job's [`PageLayout`].
#[derive(Debug, Clone, Copy)]
pub struct RgbPage<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}

/// Builds one print job: `start_job`, then each page (`encode_page`, or `begin_page` and
/// rows one by one), then `end_job`. Output is appended to a `Vec<u8>`; callers that stream
/// to the printer can send and clear it between rows.
#[derive(Debug)]
pub struct Encoder {
    settings: PrintSettings,
    layout: PageLayout,
    job_name: String,
    pages: u32,
}

impl Encoder {
    pub fn new(settings: PrintSettings, job_name: &str) -> Result<Self> {
        settings.validate()?;
        Ok(Self {
            layout: PageLayout::new(&settings),
            settings,
            job_name: pjl_string(job_name),
            pages: 0,
        })
    }

    pub fn settings(&self) -> &PrintSettings {
        &self.settings
    }

    /// The printable area pages must fill.
    pub fn layout(&self) -> &PageLayout {
        &self.layout
    }

    /// Pages finished so far.
    pub fn pages(&self) -> u32 {
        self.pages
    }

    /// Job header, as hpcups' `Encapsulator::StartJob` writes it: reset, UEL, PJL settings,
    /// then the switch into PCL3 GUI. hpcups adds accounting comments (user, host, time);
    /// the printer does not need them, so they are left out.
    pub fn start_job(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(RESET);
        out.extend_from_slice(UEL);
        out.extend_from_slice(b"@PJL SET STRINGCODESET=UTF8\n");
        out.extend_from_slice(format!("@PJL SET JOBNAME=\"{}\"\n", self.job_name).as_bytes());
        out.extend_from_slice(format!("@PJL ENTER LANGUAGE={LANGUAGE}\n").as_bytes());
    }

    /// Writes the page header and returns the writer for its rows. hpcups'
    /// `Pcl3Gui2::StartPage`, from the main tray, simplex, with margins.
    pub fn begin_page(&mut self, out: &mut Vec<u8>) -> PageEncoder {
        let l = &self.layout;
        // Media source 1 (main tray), media type, page size, print quality.
        out.extend_from_slice(
            format!(
                "\x1b&l1H\x1b&l{}M\x1b&l{}A\x1b*o{}M",
                l.media_type, l.pcl_size_id, l.print_quality
            )
            .as_bytes(),
        );
        out.extend_from_slice(MEDIA_SUBTYPE);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&configure_raster_data(l.dpi));
        if l.gray_mode != 0 {
            out.extend_from_slice(GRAYSCALE);
            out.push(l.gray_mode);
        }
        out.extend_from_slice(format!("\x1b&u{0}D\x1b*t{0}R\x1b*r{1}S", l.dpi, l.width).as_bytes());
        // Media pre-load.
        out.extend_from_slice(b"\x1b&l-2H");
        // hpcups only sends the "speed mech" commands when it knows the page count, which
        // it never does under CUPS; so neither does this.
        out.extend_from_slice(RASTER_START);
        out.extend_from_slice(format!("\x1b*p{}Y", l.y_offset).as_bytes());

        PageEncoder {
            mode10: Mode10::new(l.width as usize),
            width: l.width,
            height: l.height,
            rows: 0,
            skipped: 0,
            data_sent: false,
            buf: Vec::new(),
        }
    }

    /// Encodes one whole page held in memory.
    pub fn encode_page(&mut self, page: &RgbPage<'_>, out: &mut Vec<u8>) -> Result<()> {
        let l = self.layout;
        if (page.width, page.height) != (l.width, l.height) {
            return Err(Error::InvalidRaster(format!(
                "halaman harus {}×{} piksel, dapat {}×{}",
                l.width, l.height, page.width, page.height
            )));
        }
        if page.pixels.len() != l.row_bytes() * l.height as usize {
            return Err(Error::InvalidRaster(format!(
                "butuh {} byte RGB, dapat {}",
                l.row_bytes() * l.height as usize,
                page.pixels.len()
            )));
        }
        let mut writer = self.begin_page(out);
        for row in page.pixels.chunks_exact(l.row_bytes()) {
            writer.push_row(row, out)?;
        }
        self.finish_page(writer, out)
    }

    /// Ends a page started with `begin_page`. Every row must have been pushed.
    pub fn finish_page(&mut self, page: PageEncoder, out: &mut Vec<u8>) -> Result<()> {
        page.finish(out)?;
        self.pages += 1;
        Ok(())
    }

    /// Ends the job in the middle of a page: whatever has arrived is printed and the sheet
    /// comes out. `out` must hold whole rows, or the printer takes this for raster data.
    pub fn abort_page(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(PAGE_END);
        self.end_job(out);
    }

    /// Job trailer, as `Encapsulator::EndJob`: reset, then UEL.
    pub fn end_job(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(RESET);
        out.extend_from_slice(UEL);
    }
}

/// Rows of one page, top to bottom. hpcups' `Job::SendRasters` and `Job::NewPage`: blank
/// rows are not sent but skipped with a vertical move, the rest go through mode 10.
#[derive(Debug)]
pub struct PageEncoder {
    mode10: Mode10,
    width: u32,
    height: u32,
    rows: u32,
    skipped: u32,
    data_sent: bool,
    buf: Vec<u8>,
}

impl PageEncoder {
    /// Rows still expected.
    pub fn remaining(&self) -> u32 {
        self.height - self.rows
    }

    /// Adds the next row: `width × 3` bytes of RGB.
    pub fn push_row(&mut self, row: &[u8], out: &mut Vec<u8>) -> Result<()> {
        if row.len() != self.width as usize * 3 {
            return Err(Error::InvalidRaster(format!(
                "baris harus {} byte, dapat {}",
                self.width as usize * 3,
                row.len()
            )));
        }
        if self.rows == self.height {
            return Err(Error::InvalidRaster("baris melebihi tinggi halaman".into()));
        }
        self.rows += 1;

        if row.iter().all(|&b| b == 0xFF) {
            self.skipped += 1;
            return Ok(());
        }
        if self.skipped > 0 {
            // A vertical move resets the printer's seed row to white.
            self.mode10.reset();
            out.extend_from_slice(format!("\x1b*b{}Y", self.skipped).as_bytes());
            self.skipped = 0;
        }
        self.send(row, out);
        Ok(())
    }

    fn send(&mut self, row: &[u8], out: &mut Vec<u8>) {
        self.data_sent = true;
        self.buf.clear();
        self.mode10.compress(row, &mut self.buf);
        out.extend_from_slice(format!("\x1b*b{}W", self.buf.len()).as_bytes());
        out.extend_from_slice(&self.buf);
    }

    fn finish(mut self, out: &mut Vec<u8>) -> Result<()> {
        if self.rows != self.height {
            return Err(Error::InvalidRaster(format!(
                "halaman baru {} dari {} baris",
                self.rows, self.height
            )));
        }
        // A page with nothing on it still sends one white row, as hpcups does.
        if !self.data_sent && self.skipped > 0 {
            let white = vec![0xFF; self.width as usize * 3];
            self.send(&white, out);
        }
        out.extend_from_slice(PAGE_END);
        Ok(())
    }
}

/// `ESC*g12W`, Configure Raster Data for one RGB component: format 6, 1 component, the
/// resolution twice, compression 10, orientation 1, 32 bits per pixel, 1 plane. hpcups'
/// `crd_sequence_color` with the resolution filled in by `configureRasterData`.
fn configure_raster_data(dpi: u32) -> [u8; 18] {
    let [hi, lo] = (dpi as u16).to_be_bytes();
    [
        0x1b, b'*', b'g', b'1', b'2', b'W', 0x06, 0x07, 0x00, 0x01, hi, lo, hi, lo, 0x0a, 0x01,
        0x20, 0x01,
    ]
}

/// PJL strings are quoted and single-line: drop quotes and control characters, cap the length.
fn pjl_string(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .filter(|c| *c != '"' && !c.is_control())
        .take(80)
        .collect();
    if cleaned.trim().is_empty() {
        "ValPrinter".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{ColorMode, PrintQuality};
    use crate::media::MediaSize;

    fn settings(quality: PrintQuality, color: ColorMode) -> PrintSettings {
        PrintSettings {
            media: MediaSize::A4,
            quality,
            color,
            ..PrintSettings::default()
        }
    }

    fn encoder() -> Encoder {
        Encoder::new(
            settings(PrintQuality::Draft, ColorMode::Color),
            "Halaman uji",
        )
        .unwrap()
    }

    fn page_bytes(enc: &mut Encoder, fill: impl Fn(u32, &mut [u8])) -> Vec<u8> {
        let l = *enc.layout();
        let mut out = Vec::new();
        let mut page = enc.begin_page(&mut out);
        let mut row = vec![0u8; l.row_bytes()];
        for y in 0..l.height {
            fill(y, &mut row);
            page.push_row(&row, &mut out).unwrap();
        }
        enc.finish_page(page, &mut out).unwrap();
        out
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    #[test]
    fn job_header_matches_hpcups_framing() {
        let mut out = Vec::new();
        encoder().start_job(&mut out);
        assert!(out.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(out.ends_with(b"@PJL ENTER LANGUAGE=PCL3GUI\n"));
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("@PJL SET JOBNAME=\"Halaman uji\"\n"));
    }

    #[test]
    fn job_trailer_is_reset_then_uel() {
        let mut out = Vec::new();
        encoder().end_job(&mut out);
        assert_eq!(out, b"\x1bE\x1b%-12345X");
    }

    #[test]
    fn job_name_is_sanitised() {
        assert_eq!(pjl_string("a\"b\nc"), "abc");
        assert_eq!(pjl_string("  "), "ValPrinter");
        assert_eq!(pjl_string(&"x".repeat(200)).len(), 80);
    }

    #[test]
    fn page_header_for_a4_draft() {
        let mut enc = encoder();
        let out = page_bytes(&mut enc, |_, row| row.fill(0xFF));
        let mut expected =
            b"\x1b&l1H\x1b&l0M\x1b&l26A\x1b*o-2M\x1b*o5W\x0d\x03\x00\x00\x00".to_vec();
        expected.extend_from_slice(b"\x1b*g12W\x06\x07\x00\x01\x01\x2c\x01\x2c\x0a\x01\x20\x01");
        expected.extend_from_slice(b"\x1b&u300D\x1b*t300R\x1b*r2411S\x1b&l-2H\x1b*r1A\x1b*p-2Y");
        assert!(
            out.starts_with(&expected),
            "{:?}",
            String::from_utf8_lossy(&out[..80])
        );
    }

    #[test]
    fn blank_page_sends_one_empty_row() {
        let mut enc = encoder();
        let out = page_bytes(&mut enc, |_, row| row.fill(0xFF));
        assert!(out.ends_with(b"\x1b*p-2Y\x1b*b0W\x1b*rC\x0c"));
        assert_eq!(enc.pages(), 1);
    }

    #[test]
    fn blank_rows_become_a_vertical_move() {
        let mut enc = encoder();
        let out = page_bytes(&mut enc, |y, row| {
            row.fill(if (10..12).contains(&y) { 0 } else { 0xFF })
        });
        // Ten blank rows, then two black rows (a run, then a copy of the seed row).
        let at = find(&out, b"\x1b*b10Y").expect("vertical move");
        let rest = &out[at..];
        assert!(rest.starts_with(b"\x1b*b10Y\x1b*b"));
        assert!(rest.ends_with(b"\x1b*b0W\x1b*rC\x0c"));
        // Trailing blank rows are not sent.
        assert_eq!(find(rest, b"Y\x1b*rC"), None);
    }

    #[test]
    fn grayscale_adds_black_only_mode() {
        let mut enc =
            Encoder::new(settings(PrintQuality::Normal, ColorMode::Grayscale), "x").unwrap();
        let out = page_bytes(&mut enc, |_, row| row.fill(0xFF));
        assert!(find(&out, b"\x1b*o5W\x0b\x01\x00\x00\x02\x1b&u600D").is_some());
        assert!(find(&out, b"\x1b*o0M").is_some());
    }

    #[test]
    fn rejects_wrong_page_size() {
        let page = RgbPage {
            width: 2,
            height: 2,
            pixels: &[0; 12],
        };
        let err = encoder().encode_page(&page, &mut Vec::new()).unwrap_err();
        assert!(matches!(err, Error::InvalidRaster(_)));
    }

    #[test]
    fn rejects_short_page() {
        let mut enc = encoder();
        let mut out = Vec::new();
        let mut page = enc.begin_page(&mut out);
        page.push_row(&vec![0; enc.layout().row_bytes()], &mut out)
            .unwrap();
        assert!(enc.finish_page(page, &mut out).is_err());
    }
}
