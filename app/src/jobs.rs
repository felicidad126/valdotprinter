//! Platform-independent job building: pages in, printer bytes out.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use valprinter_core::copy::{CopyPage, ScanImage};
use valprinter_core::job::{FileSettings, PrintSettings, Progress};
use valprinter_core::pcl3gui::{Encoder, PageLayout};
use valprinter_core::testpage;
use valprinter_document::Document;

/// Encoded bytes are handed on in pieces about this big, so a job streams to the printer
/// instead of being held whole.
const CHUNK: usize = 256 * 1024;

/// Takes a job's bytes as they are encoded.
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), String>;

/// The error of a job the user stopped.
pub const CANCELLED: &str = "dibatalkan";

/// Shared between a running job and the screen: how far it is, and whether to stop.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    done: AtomicU32,
    total: AtomicU32,
}

impl Control {
    pub fn start(&self, total: u32) {
        self.cancelled.store(false, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn page_done(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    pub fn progress(&self) -> Progress {
        Progress {
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
        }
    }

    #[cfg(windows)]
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancelled
    }
}

/// Encodes some sheets of a print, as one complete job. A platform calls it for one sheet at
/// a time or for all of them at once.
pub type Sheets<'a> = dyn Fn(Range<usize>, &Control, Sink) -> Result<(), String> + 'a;

pub const TEST_PAGE: &str = "ValPrinter - halaman uji";
pub const COPY: &str = "ValPrinter - copy";

pub fn test_page(
    settings: &PrintSettings,
    sheets: Range<usize>,
    control: &Control,
    sink: Sink,
) -> Result<(), String> {
    let mut job = Job::start(settings, TEST_PAGE, control, sink)?;
    let layout = *job.encoder.layout();
    for _ in sheets {
        job.page(|y, row| testpage::render_row(&layout, y, row))?;
    }
    job.finish()
}

/// Pages of a file. `sides` holds the page for each sheet, or nothing for a sheet that only
/// passes through blank.
pub fn file(
    settings: &FileSettings,
    document: &Document,
    title: &str,
    sides: &[Option<u32>],
    control: &Control,
    sink: Sink,
) -> Result<(), String> {
    let mut job = Job::start(&settings.print, title, control, sink)?;
    let mut painter = document.painter(job.encoder.layout(), settings);
    for side in sides {
        match side {
            Some(number) => {
                let mut page = painter.page(*number).map_err(|e| e.to_string())?;
                job.page(|y, row| page.row(y, row))?;
            }
            None => job.page(|_, row| row.fill(0xFF))?,
        }
    }
    job.finish()
}

/// Pages among the first `done` sheets. One that only passed through is no page.
pub fn pages(sides: &[Option<u32>], done: u32) -> u32 {
    sides.iter().take(done as usize).flatten().count() as u32
}

/// A scanned page. A photo-like one is several megabytes at 600 dpi, hence the sink.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub fn copy(
    settings: &PrintSettings,
    scan: &ScanImage,
    sheets: Range<usize>,
    control: &Control,
    sink: Sink,
) -> Result<(), String> {
    let page = CopyPage::new(scan, &PageLayout::new(settings)).map_err(|e| e.to_string())?;
    let mut job = Job::start(settings, COPY, control, sink)?;
    for _ in sheets {
        job.page(|y, row| page.render_row(y, row))?;
    }
    job.finish()
}

/// Encodes pages drawn row by row and passes the job on in pieces of about [`CHUNK`] bytes.
struct Job<'a> {
    encoder: Encoder,
    out: Vec<u8>,
    row: Vec<u8>,
    control: &'a Control,
    sink: Sink<'a>,
}

impl<'a> Job<'a> {
    fn start(
        settings: &PrintSettings,
        title: &str,
        control: &'a Control,
        sink: Sink<'a>,
    ) -> Result<Self, String> {
        let encoder = Encoder::new(settings.clone(), title).map_err(|e| e.to_string())?;
        let row = vec![0u8; encoder.layout().row_bytes()];
        let mut out = Vec::with_capacity(CHUNK + row.len() * 2);
        encoder.start_job(&mut out);
        Ok(Self {
            encoder,
            out,
            row,
            control,
            sink,
        })
    }

    fn page(&mut self, mut render_row: impl FnMut(u32, &mut [u8])) -> Result<(), String> {
        if self.control.is_cancelled() {
            self.encoder.end_job(&mut self.out);
            (self.sink)(&self.out)?;
            return Err(CANCELLED.into());
        }
        let height = self.encoder.layout().height;
        let mut page = self.encoder.begin_page(&mut self.out);
        for y in 0..height {
            // Between rows, so the printer sees a complete, if short, page and ejects it.
            if self.control.is_cancelled() {
                self.encoder.abort_page(&mut self.out);
                (self.sink)(&self.out)?;
                return Err(CANCELLED.into());
            }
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
            .map_err(|e| e.to_string())?;
        (self.sink)(&self.out)?;
        self.out.clear();
        self.control.page_done();
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        self.encoder.end_job(&mut self.out);
        (self.sink)(&self.out)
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

    /// Runs `make` and returns how it ended, the bytes, and the pages reported as done.
    fn collect(
        control: &Control,
        make: impl FnOnce(&Control, Sink) -> Result<(), String>,
    ) -> (Result<(), String>, Vec<u8>, u32) {
        let mut data = Vec::new();
        let ending = make(control, &mut |bytes| {
            data.extend_from_slice(bytes);
            Ok(())
        });
        (ending, data, control.progress().done)
    }

    const TRAILER: &[u8] = b"\x1b*rC\x0c\x1bE\x1b%-12345X";

    #[test]
    fn test_page_job_is_framed() {
        let (ending, data, done) = collect(&Control::default(), |control, sink| {
            test_page(&draft(), 0..2, control, sink)
        });
        assert_eq!((ending, done), (Ok(()), 2));
        assert!(data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(data.ends_with(TRAILER));
        assert_eq!(form_feeds(&data), 2);
    }

    fn draft() -> PrintSettings {
        PrintSettings {
            quality: PrintQuality::Draft,
            ..PrintSettings::default()
        }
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
    fn file_prints_one_page_per_side() {
        let document = Document::open(PDF.to_vec().into()).unwrap();
        let settings = FileSettings {
            print: draft(),
            ..FileSettings::default()
        };
        let print = |sides: &[Option<u32>]| {
            collect(&Control::default(), |control, sink| {
                file(
                    &settings,
                    &document,
                    "ValPrinter - a.pdf",
                    sides,
                    control,
                    sink,
                )
            })
        };
        let (ending, all, done) = print(&[Some(1), None, Some(2)]);
        assert_eq!((ending, done, form_feeds(&all)), (Ok(()), 3, 3));
        let sides = [Some(1), None, Some(2)];
        assert_eq!([1, 2, 3].map(|done| pages(&sides, done)), [1, 1, 2]);

        // The mark is only on page 1. A side without a page prints like an empty one.
        let (_, marked, _) = print(&[Some(1)]);
        let (_, empty, _) = print(&[Some(2)]);
        let (_, passed, _) = print(&[None]);
        assert!(marked.len() > empty.len());
        assert_eq!(empty, passed);
        assert!(print(&[Some(3)]).0.is_err());
    }

    #[test]
    fn a_cancelled_job_still_ends_properly() {
        // In the middle of the first page.
        let control = Control::default();
        control.start(3);
        let mut data = Vec::new();
        let ending = copy(&draft(), &half_dark_scan(), 0..3, &control, &mut |bytes| {
            data.extend_from_slice(bytes);
            control.cancel();
            Ok(())
        });
        assert_eq!(ending.unwrap_err(), CANCELLED);
        assert_eq!(control.progress(), Progress { done: 0, total: 3 });
        assert!(data.ends_with(TRAILER));
        assert_eq!(form_feeds(&data), 1);

        // Before the first page: no paper is touched.
        let control = Control::default();
        control.cancel();
        let (ending, data, _) = collect(&control, |control, sink| {
            test_page(&draft(), 0..1, control, sink)
        });
        assert_eq!(ending.unwrap_err(), CANCELLED);
        assert_eq!(form_feeds(&data), 0);
        assert!(data.ends_with(b"\x1bE\x1b%-12345X"));
        // The next job starts clean.
        control.start(1);
        assert!(!control.is_cancelled());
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
        let mut pieces = Vec::new();
        let control = Control::default();
        copy(&draft(), &half_dark_scan(), 0..2, &control, &mut |bytes| {
            pieces.push(bytes.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(control.progress().done, 2);
        assert!(pieces.len() > 2, "{} pieces", pieces.len());
        assert!(pieces.iter().all(|p| p.len() < CHUNK * 2));

        let data = pieces.concat();
        assert!(data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(data.ends_with(TRAILER));
        assert_eq!(form_feeds(&data), 2);
        // Scanner-white prints as no ink, so the top half is one vertical move a page.
        assert!(has_long_skip(&data));
    }

    #[test]
    fn copy_stops_when_the_printer_does() {
        let mut calls = 0;
        let control = Control::default();
        let err = copy(&draft(), &half_dark_scan(), 0..1, &control, &mut |_| {
            calls += 1;
            Err("spooler: antrean penuh".into())
        })
        .unwrap_err();
        assert_eq!(err, "spooler: antrean penuh");
        assert_eq!(calls, 1);
    }
}
