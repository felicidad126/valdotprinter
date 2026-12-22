//! Photos and other images.

use std::collections::VecDeque;
use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};
use valprinter_core::pcl3gui::PageLayout;

use crate::placement::{Placement, Turn};
use crate::{Error, Result};

/// A decoded image: upright, 8-bit RGB, transparent parts on white.
pub struct Picture(RgbImage);

impl Picture {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let broken = |err: image::ImageError| Error::BrokenImage(err.to_string());
        let reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|err| Error::BrokenImage(err.to_string()))?;
        if reader.format().is_none() {
            return Err(Error::UnknownFormat);
        }
        let mut decoder = reader.into_decoder().map_err(broken)?;
        // Phones store photos as the sensor saw them and note which way is up.
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut image = DynamicImage::from_decoder(decoder).map_err(broken)?;
        image.apply_orientation(orientation);
        Ok(Self(on_white(image)))
    }

    pub fn size(&self) -> (f64, f64) {
        (f64::from(self.0.width()), f64::from(self.0.height()))
    }

    pub fn place(&self, placement: &Placement, layout: &PageLayout) -> PictureRows<'_> {
        let (w, h) = self.0.dimensions();
        let (w, h) = match placement.turn {
            Turn::None => (w, h),
            _ => (h, w),
        };
        PictureRows {
            picture: &self.0,
            turn: placement.turn,
            columns: Taps::all(layout.width, placement.x, placement.scale, w),
            y: placement.y,
            scale: placement.scale,
            height: h,
            lines: VecDeque::new(),
        }
    }
}

fn on_white(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        let over = |v: u8| {
            let (v, a) = (u32::from(v), u32::from(a));
            ((v * a + 255 * (255 - a) + 127) / 255) as u8
        };
        image::Rgb([r, g, b].map(over))
    })
}

/// The image resampled row by row with a triangle filter: smooth when enlarged, and
/// averaged rather than skipped when reduced.
pub struct PictureRows<'a> {
    picture: &'a RgbImage,
    turn: Turn,
    /// For each printed column, the image columns it mixes. `None` is blank paper.
    columns: Vec<Option<Taps>>,
    y: f64,
    scale: f64,
    /// Rows of the (turned) image.
    height: u32,
    /// Image rows already resampled to the printed width; neighbouring rows share them.
    lines: VecDeque<(u32, Vec<[f32; 3]>)>,
}

impl PictureRows<'_> {
    pub fn row(&mut self, y: u32, row: &mut [u8]) {
        let Some(rows) = Taps::new(y, self.y, self.scale, self.height) else {
            row.fill(0xFF);
            return;
        };
        while self.lines.front().is_some_and(|(at, _)| *at < rows.first) {
            self.lines.pop_front();
        }
        for (i, _) in rows.iter() {
            if self.lines.iter().all(|(at, _)| *at != i) {
                let line = self.line(i);
                self.lines.push_back((i, line));
            }
        }

        let mut mixed = vec![[0f32; 3]; self.columns.len()];
        for (i, weight) in rows.iter() {
            let Some((_, line)) = self.lines.iter().find(|(at, _)| *at == i) else {
                continue;
            };
            for (sum, pixel) in mixed.iter_mut().zip(line) {
                for (s, v) in sum.iter_mut().zip(pixel) {
                    *s += v * weight;
                }
            }
        }
        for (out, pixel) in row.as_chunks_mut::<3>().0.iter_mut().zip(&mixed) {
            *out = pixel.map(|v| (v + 0.5) as u8);
        }
    }

    /// Image row `y` at the printed width.
    fn line(&self, y: u32) -> Vec<[f32; 3]> {
        self.columns
            .iter()
            .map(|taps| {
                let Some(taps) = taps else {
                    return [255.0; 3];
                };
                let mut sum = [0f32; 3];
                for (x, weight) in taps.iter() {
                    let pixel = match self.turn {
                        Turn::None => self.picture.get_pixel(x, y),
                        Turn::Left => self.picture.get_pixel(self.picture.width() - 1 - y, x),
                        Turn::Right => self.picture.get_pixel(y, self.picture.height() - 1 - x),
                    };
                    for (s, v) in sum.iter_mut().zip(pixel.0) {
                        *s += f32::from(v) * weight;
                    }
                }
                sum
            })
            .collect()
    }
}

/// The image pixels one printed pixel is mixed from, along one axis. The weights add up
/// to 1.
struct Taps {
    first: u32,
    weights: Vec<f32>,
}

impl Taps {
    fn all(printed: u32, start: f64, scale: f64, length: u32) -> Vec<Option<Self>> {
        (0..printed)
            .map(|at| Self::new(at, start, scale, length))
            .collect()
    }

    /// For printed pixel `at` of an image of `length` pixels that starts at `start` and is
    /// enlarged by `scale`. `None` when that pixel lies outside the image.
    fn new(at: u32, start: f64, scale: f64, length: u32) -> Option<Self> {
        let center = (f64::from(at) + 0.5 - start) / scale;
        if center < 0.0 || center >= f64::from(length) {
            return None;
        }
        let reach = (1.0 / scale).max(1.0);
        let first = (center - reach).floor().max(0.0) as u32;
        let last = ((center + reach).ceil() as u32).min(length);
        let mut weights: Vec<f32> = (first..last)
            .map(|i| (1.0 - (f64::from(i) + 0.5 - center).abs() / reach).max(0.0) as f32)
            .collect();
        let total: f32 = weights.iter().sum();
        for weight in &mut weights {
            *weight /= total;
        }
        Some(Self { first, weights })
    }

    fn iter(&self) -> impl Iterator<Item = (u32, f32)> {
        (self.first..)
            .zip(self.weights.iter().copied())
            .filter(|(_, weight)| *weight > 0.0)
    }
}
