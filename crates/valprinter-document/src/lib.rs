//! Files the user wants to print. A [`Document`] is a PDF or an image; a [`Painter`] lays
//! its pages onto the printable area and hands out finished RGB rows for the PCL3 GUI
//! encoder, a band at a time, so a 600 dpi page never sits in memory whole.
//!
//! PDFs are drawn by [hayro](https://github.com/LaurenzV/hayro), which is plain Rust: the
//! same code runs on Windows and Android, with nothing to bundle.

mod pdf;
mod picture;
mod placement;

use std::sync::Arc;

use thiserror::Error;
use valprinter_core::job::{ColorMode, FileKind, FileSettings};
use valprinter_core::pcl3gui::PageLayout;
use valprinter_core::scan_file::Pixels;

use pdf::PdfFile;
use picture::Picture;
use placement::Placement;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("format file ini tidak didukung. Pilih PDF, JPG, atau PNG")]
    UnknownFormat,

    #[error("PDF ini dikunci kata sandi. Simpan salinan tanpa kata sandi, lalu buka salinannya")]
    Locked,

    #[error("PDF ini rusak atau tidak lengkap")]
    BrokenPdf,

    #[error("PDF ini tidak punya halaman")]
    NoPages,

    #[error("gambar ini tidak bisa dibaca: {0}")]
    BrokenImage(String),

    #[error("halaman {0} tidak ada di file ini")]
    NoSuchPage(u32),
}

/// An open file. Reading it does no I/O: the bytes come from the caller.
pub struct Document {
    content: Content,
}

enum Content {
    Pdf(PdfFile),
    Picture(Picture),
}

impl Document {
    pub fn open(bytes: Arc<Vec<u8>>) -> Result<Self> {
        // The PDF header may come after some junk; readers look for it in the first 1024
        // bytes.
        let head = &bytes[..bytes.len().min(1024)];
        let content = if head.windows(5).any(|w| w == b"%PDF-") {
            Content::Pdf(PdfFile::open(bytes)?)
        } else {
            Content::Picture(Picture::open(&bytes)?)
        };
        Ok(Self { content })
    }

    pub fn kind(&self) -> FileKind {
        match self.content {
            Content::Pdf(_) => FileKind::Pdf,
            Content::Picture(_) => FileKind::Image,
        }
    }

    pub fn pages(&self) -> u32 {
        match &self.content {
            Content::Pdf(pdf) => pdf.pages(),
            Content::Picture(_) => 1,
        }
    }

    /// Draws pages of this file for `layout`, sized and turned as `settings` says.
    pub fn painter<'a>(&'a self, layout: &PageLayout, settings: &FileSettings) -> Painter<'a> {
        Painter {
            source: match &self.content {
                Content::Pdf(pdf) => Source::Pdf(pdf.painter()),
                Content::Picture(picture) => Source::Picture(picture),
            },
            layout: *layout,
            settings: settings.clone(),
        }
    }

    /// Page `number` as it will come out: the whole sheet at `dpi`, margins included.
    pub fn preview(&self, number: u32, settings: &FileSettings, dpi: u32) -> Result<Pixels> {
        let layout = PageLayout::preview(&settings.print, dpi);
        let (width, height) = layout.sheet();
        let mut sheet = vec![0xFF; width as usize * height as usize * 3];
        let mut painter = self.painter(&layout, settings);
        let mut page = painter.page(number)?;
        let lines = sheet.chunks_exact_mut(width as usize * 3);
        for (y, line) in lines
            .skip(layout.top as usize)
            .take(layout.height as usize)
            .enumerate()
        {
            page.row(
                y as u32,
                &mut line[layout.left as usize * 3..][..layout.row_bytes()],
            );
        }
        drop(page);
        Ok(Pixels {
            width,
            height,
            components: 3,
            data: sheet,
        })
    }
}

/// Draws the pages of one document. Keep it for the whole job: PDF pages share fonts.
pub struct Painter<'a> {
    source: Source<'a>,
    layout: PageLayout,
    settings: FileSettings,
}

enum Source<'a> {
    Pdf(pdf::PdfPainter<'a>),
    Picture(&'a Picture),
}

impl<'a> Painter<'a> {
    /// Starts page `number`, counted from 1.
    pub fn page(&mut self, number: u32) -> Result<Page<'_>> {
        let gray = self.settings.print.color == ColorMode::Grayscale;
        let layout = self.layout;
        let rows = match &self.source {
            Source::Pdf(pdf) => {
                let page = pdf.page(number)?;
                let placement = Placement::new(page.size(), Some(72), &layout, &self.settings);
                Rows::Pdf(page.place(&placement, &layout))
            }
            Source::Picture(picture) => {
                if number != 1 {
                    return Err(Error::NoSuchPage(number));
                }
                let placement = Placement::new(picture.size(), None, &layout, &self.settings);
                Rows::Picture(picture.place(&placement, &layout))
            }
        };
        Ok(Page { rows, gray })
    }
}

/// One page laid onto the printable area. Ask for its rows from top to bottom.
pub struct Page<'a> {
    rows: Rows<'a>,
    gray: bool,
}

enum Rows<'a> {
    Pdf(pdf::PdfRows<'a>),
    Picture(picture::PictureRows<'a>),
}

impl Page<'_> {
    /// Fills `row` (RGB, as wide as the printable area) with printed row `y`.
    pub fn row(&mut self, y: u32, row: &mut [u8]) {
        match &mut self.rows {
            Rows::Pdf(pdf) => pdf.row(y, row),
            Rows::Picture(picture) => picture.row(y, row),
        }
        if self.gray {
            for pixel in row.as_chunks_mut::<3>().0 {
                *pixel = [luma(*pixel); 3];
            }
        }
    }
}

/// Rec. 601 brightness, in 1/1024ths. White stays exactly white, so blank paper stays blank.
fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((306 * u32::from(r) + 601 * u32::from(g) + 117 * u32::from(b)) >> 10) as u8
}

#[cfg(test)]
mod tests;
