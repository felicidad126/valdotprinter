//! PDF pages, drawn by hayro.

use std::sync::Arc;

use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use valprinter_core::pcl3gui::PageLayout;

use crate::placement::{Placement, Turn};
use crate::{Error, Result};

/// Rows drawn in one go. Taller bands go through the page's content fewer times, at 20 KB
/// of memory a row on A4 at 600 dpi.
const BAND: u32 = 1024;

pub struct PdfFile(Pdf);

impl PdfFile {
    pub fn open(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let pdf = Pdf::new(bytes).map_err(|err| match err {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::Locked,
            _ => Error::BrokenPdf,
        })?;
        if pdf.pages().is_empty() {
            return Err(Error::NoPages);
        }
        Ok(Self(pdf))
    }

    pub fn pages(&self) -> u32 {
        self.0.pages().len() as u32
    }

    pub fn painter(&self) -> PdfPainter<'_> {
        PdfPainter {
            pdf: &self.0,
            cache: RenderCache::new(),
        }
    }
}

pub struct PdfPainter<'a> {
    pdf: &'a Pdf,
    cache: RenderCache<'a>,
}

impl<'a> PdfPainter<'a> {
    pub fn page(&self, number: u32) -> Result<PdfPage<'_, 'a>> {
        let index = (number as usize).checked_sub(1);
        let page = index
            .and_then(|i| self.pdf.pages().get(i))
            .ok_or(Error::NoSuchPage(number))?;
        Ok(PdfPage {
            page,
            cache: &self.cache,
        })
    }
}

pub struct PdfPage<'p, 'a> {
    page: &'a Page<'a>,
    cache: &'p RenderCache<'a>,
}

impl<'p, 'a> PdfPage<'p, 'a> {
    /// Width and height in points, as the page is meant to be read.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.page.render_dimensions();
        (f64::from(width), f64::from(height))
    }

    pub fn place(self, placement: &Placement, layout: &PageLayout) -> PdfRows<'p>
    where
        'a: 'p,
    {
        let (page_width, page_height) = self.size();
        let turn = match placement.turn {
            Turn::None => Affine::IDENTITY,
            // (x, y) goes to (y, width - x).
            Turn::Left => Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, page_width]),
            // (x, y) goes to (height - y, x).
            Turn::Right => Affine::new([0.0, 1.0, -1.0, 0.0, page_height, 0.0]),
        };
        let transform = Affine::translate((placement.x, placement.y))
            * Affine::scale(placement.scale)
            * turn
            * self.page.initial_transform(true).to_kurbo();
        let (width, height) = (layout.width, layout.height);
        let Self { page, cache } = self;
        PdfRows {
            draw: Box::new(move |top| draw_band(page, cache, transform, width, height, top)),
            width: width as usize,
            band: None,
        }
    }
}

pub struct PdfRows<'p> {
    /// Draws the band that starts at a row.
    draw: Box<dyn Fn(u32) -> Pixmap + 'p>,
    width: usize,
    band: Option<(u32, Pixmap)>,
}

impl PdfRows<'_> {
    pub fn row(&mut self, y: u32, row: &mut [u8]) {
        let top = y - y % BAND;
        if self.band.as_ref().is_none_or(|(at, _)| *at != top) {
            self.band = None;
            self.band = Some((top, (self.draw)(top)));
        }
        let Some((_, band)) = &self.band else { return };
        let line = &band.data()[(y - top) as usize * self.width..][..self.width];
        for (out, pixel) in row.as_chunks_mut::<3>().0.iter_mut().zip(line) {
            *out = [pixel.r, pixel.g, pixel.b];
        }
    }
}

fn draw_band<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    transform: Affine,
    width: u32,
    height: u32,
    top: u32,
) -> Pixmap {
    // Printable areas are at most 4960 × 8260 pixels, well within u16.
    let (width, rows) = (width as u16, BAND.min(height - top) as u16);
    let settings = RenderSettings {
        // Hinting nudges glyphs onto the pixel grid, for screens.
        hinting: false,
        ..RenderSettings::default()
    };
    let mut context = RenderContext::new(width, rows);
    render_into(
        page,
        cache,
        &InterpreterSettings::default(),
        &settings,
        &mut context,
        Affine::translate((0.0, -f64::from(top))) * transform,
    );
    context.flush();
    let mut band = Pixmap::new(width, rows);
    context.render_with(
        &mut band,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..RasterizerSettings::default()
        },
    );
    band
}
