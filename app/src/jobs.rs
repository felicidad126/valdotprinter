//! Platform-independent job building: pages in, printer bytes out.

use valprinter_core::copy::{CopyPage, ScanImage};
use valprinter_core::job::PrintSettings;
use valprinter_core::pcl3gui::{Encoder, PageLayout};
use valprinter_core::testpage;

/// Encoded bytes are handed on in pieces about this big, so a job streams to the printer
/// instead of being held whole.
const CHUNK: usize = 256 * 1024;

/// A job ready for the printer.
pub struct Job {
    pub data: Vec<u8>,
    pub pages: u32,
}

/// The test page, once per copy. Rows are drawn one at a time, so even at 600 dpi only the
/// compressed job is held in memory (about 50 KB a page).
pub fn test_page(settings: &PrintSettings) -> Result<Job, String> {
    let mut data = Vec::new();
    let pages = stream(
        settings,
        "ValPrinter - halaman uji",
        testpage::render_row,
        |bytes| {
            data.extend_from_slice(bytes);
            Ok(())
        },
    )?;
    Ok(Job { data, pages })
}

/// A scanned page printed once per copy. The bytes go to `sink` as they are encoded: a
/// photo-like page is several megabytes at 600 dpi. Returns the pages printed.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub fn copy(
    settings: &PrintSettings,
    scan: &ScanImage,
    sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u32, String> {
    let page = CopyPage::new(scan, &PageLayout::new(settings)).map_err(|e| e.to_string())?;
    stream(
        settings,
        "ValPrinter - copy",
        |_, y, row| page.render_row(y, row),
        sink,
    )
}

/// Encodes `settings.copies` pages, each drawn one row at a time by `render_row`, and
/// passes the job to `sink` in pieces of about [`CHUNK`] bytes. Returns the pages encoded.
fn stream(
    settings: &PrintSettings,
    name: &str,
    mut render_row: impl FnMut(&PageLayout, u32, &mut [u8]),
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u32, String> {
    let mut encoder = Encoder::new(settings.clone(), name).map_err(|e| e.to_string())?;
    let layout = *encoder.layout();
    let mut out = Vec::with_capacity(CHUNK + layout.row_bytes() * 2);
    let mut row = vec![0u8; layout.row_bytes()];

    encoder.start_job(&mut out);
    for _ in 0..settings.copies {
        let mut page = encoder.begin_page(&mut out);
        for y in 0..layout.height {
            render_row(&layout, y, &mut row);
            page.push_row(&row, &mut out).map_err(|e| e.to_string())?;
            if out.len() >= CHUNK {
                sink(&out)?;
                out.clear();
            }
        }
        encoder
            .finish_page(page, &mut out)
            .map_err(|e| e.to_string())?;
    }
    encoder.end_job(&mut out);
    sink(&out)?;
    Ok(encoder.pages())
}

#[cfg(test)]
mod tests {
    use super::*;
    use valprinter_core::job::PrintQuality;
    use valprinter_core::media::MediaSize;

    fn form_feeds(data: &[u8]) -> usize {
        data.windows(5).filter(|w| w == b"\x1b*rC\x0c").count()
    }

    #[test]
    fn test_page_job_is_framed() {
        let settings = PrintSettings {
            quality: PrintQuality::Draft,
            copies: 2,
            ..PrintSettings::default()
        };
        let job = test_page(&settings).unwrap();
        assert_eq!(job.pages, 2);
        assert!(job.data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(job.data.ends_with(b"\x1b*rC\x0c\x1bE\x1b%-12345X"));
        assert_eq!(form_feeds(&job.data), 2);
    }

    /// An A4 scan at 300 dpi: scanner-white across the top half, a fine texture below so
    /// the job is too big for one piece.
    fn half_dark_scan() -> ScanImage {
        let (width, height) = MediaSize::A4.pixels(300);
        let mut pixels = vec![240u8; width as usize * height as usize * 3];
        let line = width as usize * 3;
        for (y, row) in pixels
            .chunks_exact_mut(line)
            .enumerate()
            .skip(height as usize / 2)
        {
            for (i, v) in row.iter_mut().enumerate() {
                *v = ((i * 7 + y * 13) % 200) as u8;
            }
        }
        ScanImage {
            width,
            height,
            dpi_x: 300,
            dpi_y: 300,
            pixels,
        }
    }

    /// Whether `data` holds a vertical move (`ESC * b <n> Y`) of more than 1000 rows.
    fn has_long_skip(data: &[u8]) -> bool {
        data.windows(9).any(|w| {
            w.starts_with(b"\x1b*b")
                && w[3..7].iter().all(u8::is_ascii_digit)
                && (w[7] == b'Y' || (w[7].is_ascii_digit() && w[8] == b'Y'))
        })
    }

    #[test]
    fn copy_streams_in_chunks() {
        let settings = PrintSettings {
            quality: PrintQuality::Draft,
            copies: 2,
            ..PrintSettings::default()
        };
        let mut pieces = Vec::new();
        let pages = copy(&settings, &half_dark_scan(), |bytes| {
            pieces.push(bytes.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(pages, 2);
        assert!(pieces.len() > 2, "{} pieces", pieces.len());
        assert!(pieces.iter().all(|p| p.len() < CHUNK * 2));

        let data = pieces.concat();
        assert!(data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(data.ends_with(b"\x1b*rC\x0c\x1bE\x1b%-12345X"));
        assert_eq!(form_feeds(&data), 2);
        // Scanner-white prints as no ink, so the top half is one vertical move a page.
        assert!(has_long_skip(&data));
    }

    #[test]
    fn copy_stops_when_the_printer_does() {
        let mut calls = 0;
        let settings = PrintSettings {
            quality: PrintQuality::Draft,
            ..PrintSettings::default()
        };
        let err = copy(&settings, &half_dark_scan(), |_| {
            calls += 1;
            Err("spooler: antrean penuh".into())
        })
        .unwrap_err();
        assert_eq!(err, "spooler: antrean penuh");
        assert_eq!(calls, 1);
    }
}
