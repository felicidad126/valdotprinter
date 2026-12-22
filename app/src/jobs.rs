//! Platform-independent job building: pages in, printer bytes out.

use valprinter_core::copy::{CopyPage, ScanImage};
use valprinter_core::job::{FileSettings, PrintSettings, parse_pages};
use valprinter_core::pcl3gui::{Encoder, PageLayout};
use valprinter_core::testpage;
use valprinter_document::Document;

/// Encoded bytes are handed on in pieces about this big, so a job streams to the printer
/// instead of being held whole.
const CHUNK: usize = 256 * 1024;

/// Takes a job's bytes as they are encoded.
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), String>;

/// The test page, once per copy. Returns the pages printed.
pub fn test_page(settings: &PrintSettings, sink: Sink) -> Result<u32, String> {
    let mut job = Job::start(settings, "ValPrinter - halaman uji", sink)?;
    let layout = *job.encoder.layout();
    for _ in 0..settings.copies {
        job.page(|y, row| testpage::render_row(&layout, y, row))?;
    }
    job.finish()
}

/// The chosen pages of a file, the whole set once per copy. Returns the pages printed.
pub fn file(
    settings: &FileSettings,
    document: &Document,
    title: &str,
    sink: Sink,
) -> Result<u32, String> {
    let pages = parse_pages(&settings.pages, document.pages()).map_err(|e| e.to_string())?;
    let mut job = Job::start(&settings.print, title, sink)?;
    let mut painter = document.painter(job.encoder.layout(), settings);
    for _ in 0..settings.print.copies {
        for &number in &pages {
            let mut page = painter.page(number).map_err(|e| e.to_string())?;
            job.page(|y, row| page.row(y, row))?;
        }
    }
    job.finish()
}

/// A scanned page printed once per copy. A photo-like page is several megabytes at 600 dpi,
/// hence the sink. Returns the pages printed.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub fn copy(settings: &PrintSettings, scan: &ScanImage, sink: Sink) -> Result<u32, String> {
    let page = CopyPage::new(scan, &PageLayout::new(settings)).map_err(|e| e.to_string())?;
    let mut job = Job::start(settings, "ValPrinter - copy", sink)?;
    for _ in 0..settings.copies {
        job.page(|y, row| page.render_row(y, row))?;
    }
    job.finish()
}

/// Encodes pages drawn row by row and passes the job on in pieces of about [`CHUNK`] bytes.
struct Job<'a> {
    encoder: Encoder,
    out: Vec<u8>,
    row: Vec<u8>,
    sink: Sink<'a>,
}

impl<'a> Job<'a> {
    fn start(settings: &PrintSettings, title: &str, sink: Sink<'a>) -> Result<Self, String> {
        let encoder = Encoder::new(settings.clone(), title).map_err(|e| e.to_string())?;
        let row = vec![0u8; encoder.layout().row_bytes()];
        let mut out = Vec::with_capacity(CHUNK + row.len() * 2);
        encoder.start_job(&mut out);
        Ok(Self {
            encoder,
            out,
            row,
            sink,
        })
    }

    fn page(&mut self, mut render_row: impl FnMut(u32, &mut [u8])) -> Result<(), String> {
        let height = self.encoder.layout().height;
        let mut page = self.encoder.begin_page(&mut self.out);
        for y in 0..height {
            render_row(y, &mut self.row);
            page.push_row(&self.row, &mut self.out)
                .map_err(|e| e.to_string())?;
            if self.out.len() >= CHUNK {
                (self.sink)(&self.out)?;
                self.out.clear();
            }
        }
        self.encoder
            .finish_page(page, &mut self.out)
            .map_err(|e| e.to_string())
    }

    fn finish(mut self) -> Result<u32, String> {
        self.encoder.end_job(&mut self.out);
        (self.sink)(&self.out)?;
        Ok(self.encoder.pages())
    }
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
        let mut data = Vec::new();
        let pages = test_page(&settings, &mut |bytes| {
            data.extend_from_slice(bytes);
            Ok(())
        });
        assert_eq!(pages, Ok(2));
        assert!(data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(data.ends_with(b"\x1b*rC\x0c\x1bE\x1b%-12345X"));
        assert_eq!(form_feeds(&data), 2);
    }

    /// Two pages: a small mark on the first, nothing on the second.
    const PDF: &[u8] = b"%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R 5 0 R]/Count 2>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R>>endobj
4 0 obj<</Length 18>>stream
0 0 100 100 re f  
endstream endobj
5 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>endobj
trailer<</Root 1 0 R>>
%%EOF";

    #[test]
    fn file_prints_the_chosen_pages_per_copy() {
        let document = Document::open(PDF.to_vec()).unwrap();
        let settings = |pages: &str, copies| FileSettings {
            print: PrintSettings {
                quality: PrintQuality::Draft,
                copies,
                ..PrintSettings::default()
            },
            pages: pages.into(),
            ..FileSettings::default()
        };
        let print = |settings: &FileSettings| {
            let mut data = Vec::new();
            let pages = file(settings, &document, "ValPrinter - a.pdf", &mut |bytes| {
                data.extend_from_slice(bytes);
                Ok(())
            })?;
            assert_eq!(form_feeds(&data), pages as usize);
            Ok::<_, String>((pages, data))
        };
        let (pages, all) = print(&settings("", 2)).unwrap();
        assert_eq!(pages, 4);
        assert!(all.starts_with(b"\x1bE\x1b%-12345X@PJL"));

        // The mark is only on page 1.
        let (_, marked) = print(&settings("1", 1)).unwrap();
        let (_, blank) = print(&settings("2", 1)).unwrap();
        assert!(
            marked.len() > blank.len(),
            "{} {}",
            marked.len(),
            blank.len()
        );

        let err = print(&settings("3", 1)).unwrap_err();
        assert!(err.contains("halaman 3 tidak ada"), "{err}");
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
        let pages = copy(&settings, &half_dark_scan(), &mut |bytes| {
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
        let err = copy(&settings, &half_dark_scan(), &mut |_| {
            calls += 1;
            Err("spooler: antrean penuh".into())
        })
        .unwrap_err();
        assert_eq!(err, "spooler: antrean penuh");
        assert_eq!(calls, 1);
    }
}
