//! Reads the BMP a WIA scanner driver sends. BMP is the one format every flatbed driver has
//! to support, so asking for it leaves the file formats to this crate instead of to the
//! driver.

use super::Pixels;
use crate::{Error, Result};

const FILE_HEADER: usize = 14;
const INFO_HEADER: usize = 40;

/// Whether `data` starts like a BMP file, or like a bare DIB without the file header.
pub fn is_bmp(data: &[u8]) -> bool {
    data.starts_with(b"BM") || data.starts_with(&(INFO_HEADER as u32).to_le_bytes())
}

/// Decodes an uncompressed BMP to 8-bit gray or RGB, top row first. Works inside `data`,
/// because a 600 dpi colour page is already about 100 MB.
pub fn decode(mut data: Vec<u8>) -> Result<Pixels> {
    let info = if data.starts_with(b"BM") {
        FILE_HEADER
    } else {
        0
    };
    let header_len = u32_at(&data, info)? as usize;
    if header_len < INFO_HEADER {
        return Err(bad("header tidak dikenal"));
    }
    let width = u32_at(&data, info + 4)? as i32;
    let height = u32_at(&data, info + 8)? as i32;
    let bits = u16_at(&data, info + 14)?;
    let compression = u32_at(&data, info + 16)?;
    let colors_used = u32_at(&data, info + 32)? as usize;
    if width <= 0 {
        return Err(bad("tanpa lebar gambar"));
    }
    if compression != 0 {
        return Err(bad(&format!("kompresi {compression} tidak didukung")));
    }
    let bytes_per_pixel = match bits {
        8 => 1,
        24 => 3,
        32 => 4,
        _ => return Err(bad(&format!("{bits} bit per piksel tidak didukung"))),
    };
    let width = width as usize;
    let stride = (width * bytes_per_pixel).next_multiple_of(4);

    let palette_at = info + header_len;
    let colors = match (bits, colors_used) {
        (8, 0) => 256,
        (8, n) => n.min(256),
        _ => 0,
    };
    // The file header says where the pixels start; a bare DIB has them after the palette.
    let after_palette = palette_at + colors * 4;
    let start = match info {
        0 => after_palette,
        _ => match u32_at(&data, 10)? as usize {
            0 => after_palette,
            offset => offset,
        },
    };
    let available = data.len().saturating_sub(start) / stride;
    // A driver that streams the page may not know its height when it writes the header.
    let rows = match height.unsigned_abs() as usize {
        0 => available,
        rows => rows,
    };
    if rows == 0 {
        return Err(bad("tanpa isi gambar"));
    }
    if rows > available {
        return Err(bad(&format!(
            "terpotong, {available} dari {rows} baris diterima"
        )));
    }

    let palette = (bits == 8)
        .then(|| palette(&data, palette_at, colors))
        .transpose()?;

    // Pack the rows to the front, without the headers and the padding.
    let line = width * bytes_per_pixel;
    for y in 0..rows {
        let from = start + y * stride;
        data.copy_within(from..from + line, y * line);
    }
    data.truncate(rows * line);
    // Positive heights store the bottom row first.
    if height >= 0 {
        flip(&mut data, line);
    }

    let components = match (&palette, bits) {
        (Some(palette), _) if palette.iter().all(|c| c[0] == c[1] && c[1] == c[2]) => {
            for v in &mut data {
                *v = palette[usize::from(*v)][0];
            }
            1
        }
        (Some(palette), _) => {
            data = data.iter().flat_map(|&v| palette[usize::from(v)]).collect();
            3
        }
        (None, 32) => {
            for i in 0..width * rows {
                let [b, g, r] = [data[i * 4], data[i * 4 + 1], data[i * 4 + 2]];
                data[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
            }
            data.truncate(width * rows * 3);
            3
        }
        (None, _) => {
            for px in data.as_chunks_mut::<3>().0 {
                px.swap(0, 2);
            }
            3
        }
    };
    Ok(Pixels {
        width: width as u32,
        height: rows as u32,
        components,
        data,
    })
}

/// The colour table as RGB. Entries past its end are black, so any pixel value is safe.
fn palette(data: &[u8], at: usize, colors: usize) -> Result<[[u8; 3]; 256]> {
    let bytes = data
        .get(at..at + colors * 4)
        .ok_or_else(|| bad("palet terpotong"))?;
    let mut table = [[0; 3]; 256];
    for (out, [b, g, r, _]) in table.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *out = [*r, *g, *b];
    }
    Ok(table)
}

fn flip(data: &mut [u8], line: usize) {
    let rows = data.len() / line;
    let (top, bottom) = data.split_at_mut(rows / 2 * line);
    for (a, b) in top
        .chunks_exact_mut(line)
        .zip(bottom.rchunks_exact_mut(line))
    {
        a.swap_with_slice(b);
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or_else(|| bad("terpotong"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let bytes = data.get(at..at + 4).ok_or_else(|| bad("terpotong"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn bad(what: &str) -> Error {
    Error::InvalidRaster(format!("BMP dari scanner: {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything in front of the pixel rows.
    fn header(width: i32, height: i32, bits: u16, palette: &[[u8; 4]]) -> Vec<u8> {
        let offset = FILE_HEADER + INFO_HEADER + palette.len() * 4;
        let mut out = b"BM".to_vec();
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        out.extend((INFO_HEADER as u32).to_le_bytes());
        out.extend(width.to_le_bytes());
        out.extend(height.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend([0; 16]);
        out.extend((palette.len() as u32).to_le_bytes());
        out.extend([0; 4]);
        for color in palette {
            out.extend(color);
        }
        out
    }

    /// Two rows of three pixels, bottom row first, each padded from 9 to 12 bytes.
    fn color_rows() -> [Vec<u8>; 2] {
        [
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0, 0],
            vec![11, 12, 13, 14, 15, 16, 17, 18, 19, 0, 0, 0],
        ]
    }

    fn raw(header: Vec<u8>, rows: &[Vec<u8>]) -> Vec<u8> {
        rows.iter().fold(header, |mut out, row| {
            out.extend(row);
            out
        })
    }

    const TOP_FIRST: [u8; 18] = [
        13, 12, 11, 16, 15, 14, 19, 18, 17, 3, 2, 1, 6, 5, 4, 9, 8, 7,
    ];

    #[test]
    fn color_rows_turn_top_first_and_rgb() {
        let pixels = decode(raw(header(3, 2, 24, &[]), &color_rows())).unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.components), (3, 2, 3));
        assert_eq!(pixels.data, TOP_FIRST);
    }

    #[test]
    fn negative_height_is_already_top_first() {
        let [bottom, top] = color_rows();
        let pixels = decode(raw(header(3, -2, 24, &[]), &[top, bottom])).unwrap();
        assert_eq!(pixels.data, TOP_FIRST);
    }

    #[test]
    fn height_zero_comes_from_the_data() {
        let pixels = decode(raw(header(3, 0, 24, &[]), &color_rows())).unwrap();
        assert_eq!(pixels.height, 2);
        assert_eq!(pixels.data, TOP_FIRST);
    }

    #[test]
    fn bare_dib_without_file_header() {
        let file = raw(header(3, 2, 24, &[]), &color_rows());
        assert!(is_bmp(&file));
        let dib = file[FILE_HEADER..].to_vec();
        assert!(is_bmp(&dib));
        assert_eq!(decode(dib).unwrap().data, TOP_FIRST);
    }

    #[test]
    fn odd_row_count_keeps_the_middle_row() {
        let rows: Vec<Vec<u8>> = [1u8, 2, 3].iter().map(|&v| vec![v, v, v, 0]).collect();
        let pixels = decode(raw(header(1, 3, 24, &[]), &rows)).unwrap();
        assert_eq!(pixels.data, [3, 3, 3, 2, 2, 2, 1, 1, 1]);
    }

    #[test]
    fn four_byte_pixels_drop_the_spare_byte() {
        let rows = [vec![1, 2, 3, 99, 4, 5, 6, 99]];
        let pixels = decode(raw(header(2, 1, 32, &[]), &rows)).unwrap();
        assert_eq!((pixels.components, pixels.data.len()), (3, 6));
        assert_eq!(pixels.data, [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn gray_palette_stays_one_component() {
        // An inverted ramp shows the palette is looked up, not assumed.
        let ramp: Vec<[u8; 4]> = (0..=255u8)
            .map(|v| [255 - v, 255 - v, 255 - v, 0])
            .collect();
        let rows = [vec![0, 10, 255, 0]];
        let pixels = decode(raw(header(3, 1, 8, &ramp), &rows)).unwrap();
        assert_eq!(pixels.components, 1);
        assert_eq!(pixels.data, [255, 245, 0]);
    }

    #[test]
    fn color_palette_expands_to_rgb() {
        let palette = [[30, 20, 10, 0], [3, 2, 1, 0]];
        let rows = [vec![1, 0, 0, 0]];
        let pixels = decode(raw(header(2, 1, 8, &palette), &rows)).unwrap();
        assert_eq!(pixels.components, 3);
        assert_eq!(pixels.data, [1, 2, 3, 10, 20, 30]);
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        let short = raw(header(3, 5, 24, &[]), &color_rows());
        let err = decode(short).unwrap_err().to_string();
        assert!(err.contains("2 dari 5 baris"), "{err}");
        assert!(decode(header(3, 0, 24, &[])).is_err());
        assert!(decode(header(0, 1, 24, &[])).is_err());
        assert!(decode(raw(header(3, 2, 16, &[]), &color_rows())).is_err());
        assert!(decode(b"BM".to_vec()).is_err());
        assert!(decode(Vec::new()).is_err());
    }
}
