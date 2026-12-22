//! Turns what a scanner sends into the file the user asked for: a JPEG, a one-page PDF
//! around it, or a PNG. LEDM sends a JPEG ([`encode`]), WIA raw pixels ([`encode_pixels`]).

pub mod bmp;
pub mod jpeg;
pub mod pdf;

use crate::job::ScanFormat;
use crate::{Error, Result};

/// A scanned page as 8-bit gray (one component) or RGB, row by row from the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub data: Vec<u8>,
}

impl Pixels {
    /// The same picture in one component, for a scanner that only sends colour.
    pub fn into_gray(self) -> Self {
        if self.components == 1 {
            return self;
        }
        // Rec. 601 luma, as JPEG uses, in 1/256ths.
        let data = self
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| {
                ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8
            })
            .collect();
        Self {
            components: 1,
            data,
            ..self
        }
    }
}

/// `jpeg` (scanned at `dpi`) as a file in `format`.
pub fn encode(jpeg: &[u8], dpi: u32, format: ScanFormat) -> Result<Vec<u8>> {
    let jpeg = jpeg::normalize(jpeg)?;
    match format {
        ScanFormat::Jpeg => Ok(jpeg.into_owned()),
        ScanFormat::Pdf => pdf::from_jpeg(&jpeg, jpeg::frame(&jpeg)?, dpi),
        ScanFormat::Png => png(&jpeg::decode(&jpeg)?, dpi),
    }
}

/// `pixels` (scanned at `dpi`) as a file in `format`.
pub fn encode_pixels(pixels: &Pixels, dpi: u32, format: ScanFormat) -> Result<Vec<u8>> {
    match format {
        ScanFormat::Png => png(pixels, dpi),
        ScanFormat::Jpeg => jpeg::encode(pixels, dpi),
        ScanFormat::Pdf => {
            let jpeg = jpeg::encode(pixels, dpi)?;
            pdf::from_jpeg(&jpeg, jpeg::frame(&jpeg)?, dpi)
        }
    }
}

fn png(image: &Pixels, dpi: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(if image.components == 1 {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Eight);
    // Scans are mostly paper white; fast deflate already shrinks them well.
    encoder.set_compression(png::Compression::Fast);
    // pHYs in pixels per metre, so viewers and printing apps know the physical size.
    let per_metre = (f64::from(dpi) / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: per_metre,
        yppu: per_metre,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(png_err)?;
    writer.write_image_data(&image.data).map_err(png_err)?;
    writer.finish().map_err(png_err)?;
    Ok(out)
}

fn png_err(err: png::EncodingError) -> Error {
    Error::InvalidRaster(format!("PNG: {err}"))
}

#[cfg(test)]
mod tests {
    use super::jpeg::tests::{COLOR, GRAY, color_with_dnl};
    use super::*;

    #[test]
    fn jpeg_stays_as_sent() {
        assert_eq!(encode(COLOR, 300, ScanFormat::Jpeg).unwrap(), COLOR);
        // Unless its height had to be repaired.
        assert_eq!(
            encode(&color_with_dnl(), 300, ScanFormat::Jpeg).unwrap(),
            COLOR
        );
    }

    #[test]
    fn png_keeps_pixels_and_resolution() {
        for (jpeg, color) in [
            (COLOR, png::ColorType::Rgb),
            (GRAY, png::ColorType::Grayscale),
        ] {
            let bytes = encode(jpeg, 300, ScanFormat::Png).unwrap();
            let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
            let mut reader = decoder.read_info().unwrap();
            let info = reader.info();
            assert_eq!((info.width, info.height, info.color_type), (64, 48, color));
            let dims = info.pixel_dims.unwrap();
            assert_eq!((dims.xppu, dims.unit), (11811, png::Unit::Meter));
            let mut data = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut data).unwrap();
            assert_eq!(data, jpeg::decode(jpeg).unwrap().data);
        }
    }

    /// A page with a soft gradient, which JPEG keeps close to the original.
    fn page(components: u8) -> Pixels {
        let (width, height) = (40u32, 24u32);
        let data = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x * 4 + y * 2) as u8))
            .flat_map(|v| [v, 255 - v, 128].into_iter().take(usize::from(components)))
            .collect();
        Pixels {
            width,
            height,
            components,
            data,
        }
    }

    #[test]
    fn pixels_become_a_jpeg_with_the_same_picture() {
        for components in [1, 3] {
            let page = page(components);
            let bytes = encode_pixels(&page, 300, ScanFormat::Jpeg).unwrap();
            // JFIF density: dots per inch, 300 × 300.
            assert_eq!(bytes[6..11], *b"JFIF\0");
            assert_eq!(bytes[13..18], [1, 1, 44, 1, 44]);
            let back = jpeg::decode(&bytes).unwrap();
            assert_eq!(
                (back.width, back.height, back.components),
                (page.width, page.height, components)
            );
            let worst = back
                .data
                .iter()
                .zip(&page.data)
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            assert!(worst < Some(8), "off by {worst:?}");
        }
    }

    #[test]
    fn gray_keeps_black_white_and_brightness() {
        let pixels = Pixels {
            width: 4,
            height: 1,
            components: 3,
            data: vec![0, 0, 0, 255, 255, 255, 0, 255, 0, 80, 80, 80],
        };
        let gray = pixels.into_gray();
        assert_eq!(
            (gray.components, &gray.data[..]),
            (1, &[0, 255, 149, 80][..])
        );
        assert_eq!(gray.clone().into_gray(), gray);
    }

    #[test]
    fn pixels_become_a_png_without_loss() {
        for components in [1, 3] {
            let page = page(components);
            let bytes = encode_pixels(&page, 300, ScanFormat::Png).unwrap();
            let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
            let mut reader = decoder.read_info().unwrap();
            let mut data = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut data).unwrap();
            assert_eq!(data, page.data);
        }
    }

    #[test]
    fn pixels_become_a_pdf_page() {
        let pdf = encode_pixels(&page(3), 300, ScanFormat::Pdf).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.windows(9).any(|w| w == b"/Width 40"));
        assert!(pdf.windows(10).any(|w| w == b"/Height 24"));
    }

    #[test]
    fn pdf_wraps_the_repaired_jpeg() {
        let pdf = encode(&color_with_dnl(), 300, ScanFormat::Pdf).unwrap();
        assert!(pdf.windows(COLOR.len()).any(|w| w == COLOR));
        assert!(pdf.windows(10).any(|w| w == b"/Height 48"));
    }
}
