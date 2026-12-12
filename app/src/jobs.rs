//! Platform-independent job building: pages in, printer bytes out.

use valprinter_core::job::PrintSettings;
use valprinter_core::pcl3gui::{Encoder, RgbPage};

/// Builds the test page job: colour bars and a grey ramp near the top of a white page.
pub fn test_page(settings: &PrintSettings) -> Result<Vec<u8>, String> {
    let dpi = settings.quality.dpi();
    let (width, height) = settings.media.pixels(dpi);
    let pixels = test_pattern(width, height, dpi);
    let page = RgbPage {
        width,
        height,
        dpi,
        pixels: &pixels,
    };

    let mut encoder =
        Encoder::new(settings.clone(), "ValPrinter - halaman uji").map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    encoder.start_job(&mut out);
    encoder
        .encode_page(&page, &mut out)
        .map_err(|e| e.to_string())?;
    encoder.end_job(&mut out);
    Ok(out)
}

fn test_pattern(width: u32, height: u32, dpi: u32) -> Vec<u8> {
    const BARS: [[u8; 3]; 6] = [
        [0, 255, 255],
        [255, 0, 255],
        [255, 255, 0],
        [0, 0, 0],
        [255, 0, 0],
        [0, 0, 255],
    ];
    let (w, h) = (width as usize, height as usize);
    let mut pixels = vec![255u8; w * h * 3];
    let margin = dpi as usize / 2;
    let bar_h = dpi as usize / 2;
    let usable = w.saturating_sub(2 * margin).max(1);

    for y in margin..(margin + 2 * bar_h).min(h) {
        for x in margin..(w - margin).max(margin) {
            let rgb = if y < margin + bar_h {
                BARS[(x - margin) * BARS.len() / usable]
            } else {
                let level = 255 - ((x - margin) * 255 / usable) as u8;
                [level; 3]
            };
            let i = (y * w + x) * 3;
            pixels[i..i + 3].copy_from_slice(&rgb);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_has_page_size() {
        let px = test_pattern(100, 80, 20);
        assert_eq!(px.len(), 100 * 80 * 3);
        // First bar is cyan.
        let i = (10 * 100 + 10) * 3;
        assert_eq!(&px[i..i + 3], &[0, 255, 255]);
    }
}
