//! The test page, drawn one row at a time so a 600 dpi page never sits in memory whole.
//!
//! It shows what a first print needs to show: a frame on the edge of the printable area
//! (all four sides should print), colour bars for each ink and their mixes, a gray ramp,
//! and a strip of fine lines to see the resolution.

use crate::pcl3gui::PageLayout;

const BARS: [[u8; 3]; 8] = [
    [0, 255, 255], // cyan
    [255, 0, 255], // magenta
    [255, 255, 0], // yellow
    [0, 0, 0],     // black
    [255, 0, 0],   // red
    [0, 160, 0],   // green
    [0, 0, 255],   // blue
    [128, 128, 128],
];

/// Fills `row` (RGB, `layout.width` pixels) with row `y` of the test page.
pub fn render_row(layout: &PageLayout, y: u32, row: &mut [u8]) {
    let (w, h, dpi) = (layout.width, layout.height, layout.dpi);
    debug_assert_eq!(row.len(), w as usize * 3);
    row.fill(0xFF);

    let mm = |n: u32| n * dpi * 10 / 254;
    let frame = mm(1).max(1);
    let set = |row: &mut [u8], x: u32, rgb: [u8; 3]| {
        let i = x as usize * 3;
        row[i..i + 3].copy_from_slice(&rgb);
    };

    // Frame on the printable edge.
    if y < frame || y >= h - frame {
        row.fill(0);
        return;
    }
    for x in (0..frame).chain(w - frame..w) {
        set(row, x, [0, 0, 0]);
    }

    let inner_left = mm(10);
    let inner_w = w.saturating_sub(2 * inner_left).max(1);
    let band = |top_mm: u32, height_mm: u32| (mm(top_mm)..mm(top_mm + height_mm)).contains(&y);

    if band(15, 15) {
        // Colour bars.
        for x in inner_left..inner_left + inner_w {
            let i = ((x - inner_left) * BARS.len() as u32 / inner_w) as usize;
            set(row, x, BARS[i]);
        }
    } else if band(35, 10) {
        // Gray ramp, white to black.
        for x in inner_left..inner_left + inner_w {
            let level = 255 - ((x - inner_left) * 255 / inner_w) as u8;
            set(row, x, [level; 3]);
        }
    } else if band(50, 10) {
        // Hue sweep: the full range of mixed colours.
        for x in inner_left..inner_left + inner_w {
            set(row, x, hue((x - inner_left) * 1536 / inner_w));
        }
    } else if band(65, 10) {
        // Lines one, two and four pixels wide, in black and in cyan.
        let third = inner_w / 3;
        for x in inner_left..inner_left + inner_w {
            let part = (x - inner_left) / third.max(1);
            let period = 2u32 << part.min(2);
            if (x - inner_left) % period < period / 2 {
                let rgb = if y % (mm(5).max(2)) < mm(5) / 2 {
                    [0, 0, 0]
                } else {
                    [0, 255, 255]
                };
                set(row, x, rgb);
            }
        }
    }
}

/// Fully saturated hue, `h` in 0..1536.
fn hue(h: u32) -> [u8; 3] {
    let f = (h % 256) as u8;
    match h / 256 {
        0 => [255, f, 0],
        1 => [255 - f, 255, 0],
        2 => [0, 255, f],
        3 => [0, 255 - f, 255],
        4 => [f, 0, 255],
        _ => [255, 0, 255 - f],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{PrintQuality, PrintSettings};

    fn layout() -> PageLayout {
        PageLayout::new(&PrintSettings {
            quality: PrintQuality::Draft,
            ..PrintSettings::default()
        })
    }

    fn row(y: u32) -> Vec<u8> {
        let l = layout();
        let mut row = vec![0; l.row_bytes()];
        render_row(&l, y, &mut row);
        row
    }

    #[test]
    fn frame_is_on_every_edge() {
        let l = layout();
        assert!(row(0).iter().all(|&b| b == 0));
        assert!(row(l.height - 1).iter().all(|&b| b == 0));
        let middle = row(l.height / 2);
        assert_eq!(&middle[..3], &[0, 0, 0]);
        assert_eq!(&middle[middle.len() - 3..], &[0, 0, 0]);
    }

    #[test]
    fn first_bar_is_cyan() {
        let l = layout();
        let y = 20 * l.dpi * 10 / 254;
        let x = (12 * l.dpi * 10 / 254) as usize;
        assert_eq!(&row(y)[x * 3..x * 3 + 3], &[0, 255, 255]);
    }
}
