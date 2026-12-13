//! Turns the JPEG a scanner sends into the file the user asked for: the JPEG itself, a
//! one-page PDF around it, or a PNG.

pub mod jpeg;
pub mod pdf;

use crate::job::ScanFormat;
use crate::{Error, Result};

/// `jpeg` (scanned at `dpi`) as a file in `format`.
pub fn encode(jpeg: &[u8], dpi: u32, format: ScanFormat) -> Result<Vec<u8>> {
    let jpeg = jpeg::normalize(jpeg)?;
    match format {
        ScanFormat::Jpeg => Ok(jpeg.into_owned()),
        ScanFormat::Pdf => pdf::from_jpeg(&jpeg, jpeg::frame(&jpeg)?, dpi),
        ScanFormat::Png => png_from_jpeg(&jpeg, dpi),
    }
}

fn png_from_jpeg(jpeg: &[u8], dpi: u32) -> Result<Vec<u8>> {
    let image = jpeg::decode(jpeg)?;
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

    #[test]
    fn pdf_wraps_the_repaired_jpeg() {
        let pdf = encode(&color_with_dnl(), 300, ScanFormat::Pdf).unwrap();
        assert!(pdf.windows(COLOR.len()).any(|w| w == COLOR));
        assert!(pdf.windows(10).any(|w| w == b"/Height 48"));
    }
}
