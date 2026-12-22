//! Just enough JPEG structure to wrap a scan in a PDF (frame size and colour components),
//! the repair of a frame whose height only arrives at the end in a DNL marker, and
//! decoding to and encoding from pixels.

use std::borrow::Cow;

use jpeg_encoder::{ColorType, Encoder, PixelDensity};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use super::Pixels;
use crate::{Error, Result};

/// JPEG quality for a scan that arrives as raw pixels: no visible loss on text edges, at
/// about 1 MB for an A4 page at 300 dpi.
const QUALITY: u8 = 90;

/// Size and colour components of a JPEG frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub components: u8,
}

struct Layout {
    frame: Frame,
    /// Offset of the frame's height field.
    height_at: usize,
    /// Offset and line count of a DNL segment.
    dnl: Option<(usize, u16)>,
}

/// The frame of `data`, with the height from a DNL marker if the frame left it at 0.
pub fn frame(data: &[u8]) -> Result<Frame> {
    let layout = layout(data)?;
    let mut frame = layout.frame;
    if frame.height == 0 {
        frame.height = layout.dnl.map(|(_, lines)| lines).unwrap_or(0);
    }
    if frame.width == 0 || frame.height == 0 {
        return Err(bad("tanpa ukuran gambar"));
    }
    Ok(frame)
}

/// A scanner that does not know the page length up front may write height 0 and send the
/// real height in a DNL marker after the image data. Few decoders or PDF viewers accept
/// that, so the height goes back into the frame and the DNL marker is dropped.
pub fn normalize(data: &[u8]) -> Result<Cow<'_, [u8]>> {
    let layout = layout(data)?;
    if layout.frame.height != 0 {
        return Ok(Cow::Borrowed(data));
    }
    let Some((at, lines)) = layout.dnl.filter(|&(_, lines)| lines > 0) else {
        return Err(bad("tanpa tinggi gambar"));
    };
    let mut fixed = data.to_vec();
    fixed[layout.height_at..layout.height_at + 2].copy_from_slice(&lines.to_be_bytes());
    fixed.drain(at..at + 6);
    Ok(Cow::Owned(fixed))
}

/// Decodes to 8-bit gray or RGB, whichever the JPEG holds.
pub fn decode(data: &[u8]) -> Result<Pixels> {
    decode_into(data, false)
}

/// Decodes to 8-bit RGB; a gray JPEG comes out with three equal channels.
pub fn decode_rgb(data: &[u8]) -> Result<Pixels> {
    decode_into(data, true)
}

fn decode_into(data: &[u8], always_rgb: bool) -> Result<Pixels> {
    let data = normalize(data)?;
    let frame = frame(&data)?;
    let gray = frame.components == 1 && !always_rgb;
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(if gray {
            ColorSpace::Luma
        } else {
            ColorSpace::RGB
        })
        .set_max_width(usize::from(u16::MAX))
        .set_max_height(usize::from(u16::MAX));
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&data[..]), options);
    let pixels = decoder
        .decode()
        .map_err(|e| bad(&format!("tidak bisa dibaca ({e:?})")))?;
    let info = decoder.info().ok_or_else(|| bad("tanpa header"))?;
    let components = if gray { 1 } else { 3 };
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if pixels.len() != width as usize * height as usize * usize::from(components) {
        return Err(bad("ukuran hasil decode tidak cocok"));
    }
    Ok(Pixels {
        width,
        height,
        components,
        data: pixels,
    })
}

/// Encodes a scan taken at `dpi`.
pub fn encode(pixels: &Pixels, dpi: u32) -> Result<Vec<u8>> {
    let size = |px: u32| u16::try_from(px).map_err(|_| bad("gambar terlalu besar"));
    let (width, height) = (size(pixels.width)?, size(pixels.height)?);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, QUALITY);
    if let Ok(dpi) = u16::try_from(dpi) {
        encoder.set_density(PixelDensity::dpi(dpi));
    }
    let color = if pixels.components == 1 {
        ColorType::Luma
    } else {
        ColorType::Rgb
    };
    encoder
        .encode(&pixels.data, width, height, color)
        .map_err(|e| bad(&format!("tidak bisa dibuat ({e})")))?;
    Ok(out)
}

fn layout(data: &[u8]) -> Result<Layout> {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return Err(bad("bukan file JPEG"));
    }
    let mut frame = None;
    let mut dnl = None;
    let mut i = 2;
    while i + 1 < data.len() {
        if data[i] != 0xFF {
            return Err(bad("struktur marker rusak"));
        }
        let marker = data[i + 1];
        match marker {
            // Fill byte before a marker.
            0xFF => {
                i += 1;
                continue;
            }
            // Markers without a length.
            0x01 | 0xD0..=0xD8 => {
                i += 2;
                continue;
            }
            0xD9 => break,
            _ => {}
        }
        let len = data
            .get(i + 2..i + 4)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            .ok_or_else(|| bad("terpotong"))?;
        let segment = data
            .get(i + 4..i + 2 + len)
            .filter(|_| len >= 2)
            .ok_or_else(|| bad("terpotong"))?;
        match marker {
            // Start of frame (every coding process; C4, C8 and CC are other tables).
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if frame.is_none() => {
                if segment.len() < 6 {
                    return Err(bad("frame terpotong"));
                }
                frame = Some((
                    Frame {
                        height: u16::from_be_bytes([segment[1], segment[2]]),
                        width: u16::from_be_bytes([segment[3], segment[4]]),
                        components: segment[5],
                    },
                    i + 5,
                ));
            }
            0xDC if segment.len() >= 2 => {
                dnl = Some((i, u16::from_be_bytes([segment[0], segment[1]])));
            }
            _ => {}
        }
        i += 2 + len;
        if marker == 0xDA {
            // Entropy-coded data runs to the next marker that is neither a stuffed zero
            // nor a restart.
            while i + 1 < data.len()
                && !(data[i] == 0xFF
                    && data[i + 1] != 0x00
                    && !(0xD0..=0xD7).contains(&data[i + 1]))
            {
                i += 1;
            }
        }
    }
    let (frame, height_at) = frame.ok_or_else(|| bad("tanpa frame"))?;
    Ok(Layout {
        frame,
        height_at,
        dnl,
    })
}

fn bad(what: &str) -> Error {
    Error::InvalidRaster(format!("JPEG hasil scan {what}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const COLOR: &[u8] = include_bytes!("../../testdata/scan-color.jpg");
    pub(crate) const GRAY: &[u8] = include_bytes!("../../testdata/scan-gray.jpg");

    /// `COLOR` as a scanner that learns the height last would send it: height 0 in the
    /// frame, a DNL marker after the image data.
    pub(crate) fn color_with_dnl() -> Vec<u8> {
        let layout = layout(COLOR).unwrap();
        let mut data = COLOR.to_vec();
        data[layout.height_at..layout.height_at + 2].copy_from_slice(&[0, 0]);
        let eoi = data.len() - 2;
        assert_eq!(&data[eoi..], &[0xFF, 0xD9]);
        data.splice(eoi..eoi, [0xFF, 0xDC, 0x00, 0x04, 0x00, 48]);
        data
    }

    #[test]
    fn reads_frames() {
        let color = frame(COLOR).unwrap();
        assert_eq!((color.width, color.height, color.components), (64, 48, 3));
        assert_eq!(frame(GRAY).unwrap().components, 1);
        assert!(frame(b"\x89PNG").is_err());
        assert!(frame(&COLOR[..20]).is_err());
    }

    #[test]
    fn decodes_color_and_gray() {
        let color = decode(COLOR).unwrap();
        assert_eq!((color.width, color.height, color.components), (64, 48, 3));
        let px = |x: usize, y: usize| &color.data[(y * 64 + x) * 3..][..3];
        // Quadrant centres keep their colour through JPEG.
        let near = |a: &[u8], b: [u8; 3]| a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) < 12);
        assert!(near(px(10, 10), [200, 30, 30]), "{:?}", px(10, 10));
        assert!(near(px(50, 10), [30, 160, 60]));
        assert!(near(px(10, 40), [40, 60, 190]));
        assert!(near(px(50, 40), [255, 255, 255]));

        let gray = decode(GRAY).unwrap();
        assert_eq!((gray.components, gray.data.len()), (1, 64 * 48));
    }

    #[test]
    fn gray_decodes_to_rgb_on_request() {
        let gray = decode(GRAY).unwrap();
        let rgb = decode_rgb(GRAY).unwrap();
        assert_eq!((rgb.width, rgb.height, rgb.components), (64, 48, 3));
        for (px, &v) in rgb.data.as_chunks::<3>().0.iter().zip(&gray.data) {
            assert_eq!(*px, [v; 3]);
        }
        assert_eq!(decode_rgb(COLOR).unwrap(), decode(COLOR).unwrap());
    }

    #[test]
    fn dnl_height_goes_back_into_the_frame() {
        let dnl = color_with_dnl();
        assert_eq!(frame(&dnl).unwrap().height, 48);
        let fixed = normalize(&dnl).unwrap();
        assert_eq!(&fixed[..], COLOR);
        assert_eq!(decode(&dnl).unwrap(), decode(COLOR).unwrap());

        assert!(matches!(normalize(COLOR).unwrap(), Cow::Borrowed(_)));
        let mut no_height = COLOR.to_vec();
        let at = layout(COLOR).unwrap().height_at;
        no_height[at..at + 2].copy_from_slice(&[0, 0]);
        assert!(normalize(&no_height).is_err());
    }
}
