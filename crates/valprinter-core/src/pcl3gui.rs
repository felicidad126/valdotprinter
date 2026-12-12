//! PCL3 GUI encoder for the DeskJet 2300 series.
//!
//! Ported step by step from hpcups in HPLIP (`prnt/hpcups/Encapsulator.cpp`,
//! `Pcl3Gui2.cpp`, `PrinterCommands.h`; BSD-3-Clause, © Hewlett-Packard). Job framing is done;
//! the raster path (Ernie filter, mode 10 for colour rows, mode 9 for black rows) lands in
//! milestone M1.

use crate::job::PrintSettings;
use crate::{Error, Result};

/// `ESC E`: printer reset.
pub const RESET: &[u8] = b"\x1bE";
/// Universal Exit Language: leaves the current language and returns to PJL.
pub const UEL: &[u8] = b"\x1b%-12345X";
/// Language name hpcups' `Pcl3Gui2` encapsulator passes to `@PJL ENTER LANGUAGE`.
pub const LANGUAGE: &str = "PCL3GUI";

/// One page of 8-bit RGB pixels, row by row, no padding.
#[derive(Debug, Clone, Copy)]
pub struct RgbPage<'a> {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub pixels: &'a [u8],
}

impl RgbPage<'_> {
    fn validate(&self) -> Result<()> {
        let expected = self.width as usize * self.height as usize * 3;
        if self.width == 0 || self.height == 0 {
            return Err(Error::InvalidRaster("halaman kosong".into()));
        }
        if self.pixels.len() != expected {
            return Err(Error::InvalidRaster(format!(
                "butuh {expected} byte RGB, dapat {}",
                self.pixels.len()
            )));
        }
        Ok(())
    }
}

/// Builds one print job: `start_job`, then `encode_page` per page, then `end_job`.
#[derive(Debug)]
pub struct Encoder {
    settings: PrintSettings,
    job_name: String,
    pages: u32,
}

impl Encoder {
    pub fn new(settings: PrintSettings, job_name: &str) -> Result<Self> {
        settings.validate()?;
        Ok(Self {
            settings,
            job_name: pjl_string(job_name),
            pages: 0,
        })
    }

    pub fn settings(&self) -> &PrintSettings {
        &self.settings
    }

    pub fn pages(&self) -> u32 {
        self.pages
    }

    /// Job header, as hpcups' `Encapsulator::StartJob` writes it: reset, UEL, PJL settings,
    /// then the switch into PCL3 GUI.
    pub fn start_job(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(RESET);
        out.extend_from_slice(UEL);
        out.extend_from_slice(b"@PJL SET STRINGCODESET=UTF8\n");
        out.extend_from_slice(format!("@PJL SET JOBNAME=\"{}\"\n", self.job_name).as_bytes());
        out.extend_from_slice(format!("@PJL ENTER LANGUAGE={LANGUAGE}\n").as_bytes());
    }

    /// Encodes one page. Not written yet: see `Pcl3Gui2::StartPage` and `encapsulateRaster`.
    pub fn encode_page(&mut self, page: &RgbPage<'_>, _out: &mut Vec<u8>) -> Result<()> {
        page.validate()?;
        Err(Error::NotImplemented {
            feature: "Encoder raster PCL3 GUI",
            milestone: "M1",
        })
    }

    /// Job trailer, as `Encapsulator::EndJob`: reset, then UEL.
    pub fn end_job(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(RESET);
        out.extend_from_slice(UEL);
    }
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

    fn encoder() -> Encoder {
        Encoder::new(PrintSettings::default(), "Halaman uji").unwrap()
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
    fn rejects_short_raster() {
        let page = RgbPage {
            width: 2,
            height: 2,
            dpi: 300,
            pixels: &[0; 5],
        };
        let err = encoder().encode_page(&page, &mut Vec::new()).unwrap_err();
        assert!(matches!(err, Error::InvalidRaster(_)));
    }

    #[test]
    fn raster_path_reports_milestone() {
        let pixels = [255u8; 12];
        let page = RgbPage {
            width: 2,
            height: 2,
            dpi: 300,
            pixels: &pixels,
        };
        let err = encoder().encode_page(&page, &mut Vec::new()).unwrap_err();
        assert!(matches!(
            err,
            Error::NotImplemented {
                milestone: "M1",
                ..
            }
        ));
    }
}
