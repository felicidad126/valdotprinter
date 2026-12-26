//! What the user can do to a scanned page before saving it: turn it, cut it, clear it up.

use super::Pixels;
use crate::job::{Crop, PageEdit};

/// Levels for [`PageEdit::clear`]: everything this dark becomes black, this bright white.
const BLACK: u32 = 25;
const WHITE: u32 = 225;

/// `pixels` with `edit` applied: cleared up, turned, then cut.
pub fn apply(mut pixels: Pixels, edit: &PageEdit) -> Pixels {
    if edit.clear {
        clear(&mut pixels);
    }
    let pixels = turned(pixels, edit.turns);
    if edit.crop == Crop::default() {
        pixels
    } else {
        cut(&pixels, &edit.crop)
    }
}

/// Makes the paper white and the print darker.
fn clear(pixels: &mut Pixels) {
    let levels: [u8; 256] = std::array::from_fn(|v| {
        let above = (v as u32).saturating_sub(BLACK) * 255 / (WHITE - BLACK);
        above.min(255) as u8
    });
    for value in &mut pixels.data {
        *value = levels[usize::from(*value)];
    }
}

/// Turned clockwise by `turns` quarters.
fn turned(pixels: Pixels, turns: u8) -> Pixels {
    let (w, h) = (pixels.width as usize, pixels.height as usize);
    // Where the pixel for (x, y) of the turned picture comes from.
    let source: fn(usize, usize, usize, usize) -> (usize, usize) = match turns % 4 {
        0 => return pixels,
        1 => |x, y, _, h| (y, h - 1 - x),
        2 => |x, y, w, h| (w - 1 - x, h - 1 - y),
        _ => |x, y, w, _| (w - 1 - y, x),
    };
    let (new_w, new_h) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let n = usize::from(pixels.components);
    let mut data = Vec::with_capacity(pixels.data.len());
    for y in 0..new_h {
        for x in 0..new_w {
            let (sx, sy) = source(x, y, w, h);
            data.extend_from_slice(&pixels.data[(sy * w + sx) * n..][..n]);
        }
    }
    Pixels {
        width: new_w as u32,
        height: new_h as u32,
        components: pixels.components,
        data,
    }
}

/// The part inside `crop`, at least one pixel of it.
fn cut(pixels: &Pixels, crop: &Crop) -> Pixels {
    let range = |from: f32, to: f32, length: u32| {
        let at = |share: f32| (share.clamp(0.0, 1.0) * length as f32).round() as u32;
        let start = at(from).min(length - 1);
        (start, at(to).clamp(start + 1, length))
    };
    let (left, right) = range(crop.left, crop.right, pixels.width);
    let (top, bottom) = range(crop.top, crop.bottom, pixels.height);
    let n = usize::from(pixels.components);
    let line = pixels.width as usize * n;
    let data = (top as usize..bottom as usize)
        .flat_map(|y| &pixels.data[y * line..][left as usize * n..right as usize * n])
        .copied()
        .collect();
    Pixels {
        width: right - left,
        height: bottom - top,
        components: pixels.components,
        data,
    }
}

/// A smaller copy for the screen, no side longer than `longest`. Averages whole blocks, so
/// thin lines fade instead of dropping out.
pub fn reduced(pixels: &Pixels, longest: u32) -> Pixels {
    let step = pixels.width.max(pixels.height).div_ceil(longest).max(1) as usize;
    if step == 1 {
        return pixels.clone();
    }
    let n = usize::from(pixels.components);
    let (w, h) = (pixels.width as usize, pixels.height as usize);
    let (new_w, new_h) = (w.div_ceil(step), h.div_ceil(step));
    let mut data = Vec::with_capacity(new_w * new_h * n);
    for y in 0..new_h {
        for x in 0..new_w {
            let (rows, columns) = (
                y * step..((y + 1) * step).min(h),
                x * step..((x + 1) * step).min(w),
            );
            let count = (rows.len() * columns.len()) as u32;
            for c in 0..n {
                let sum: u32 = rows
                    .clone()
                    .flat_map(|sy| columns.clone().map(move |sx| (sy * w + sx) * n + c))
                    .map(|i| u32::from(pixels.data[i]))
                    .sum();
                data.push((sum / count) as u8);
            }
        }
    }
    Pixels {
        width: new_w as u32,
        height: new_h as u32,
        components: pixels.components,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 × 2 gray pixels: 1 2 3 / 4 5 6.
    fn six() -> Pixels {
        Pixels {
            width: 3,
            height: 2,
            components: 1,
            data: vec![1, 2, 3, 4, 5, 6],
        }
    }

    fn edit(turns: u8, crop: Crop) -> PageEdit {
        PageEdit {
            turns,
            crop,
            clear: false,
        }
    }

    #[test]
    fn turns_clockwise() {
        let turn = |turns| {
            let p = apply(six(), &edit(turns, Crop::default()));
            (p.width, p.height, p.data)
        };
        assert_eq!(turn(0), (3, 2, vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(turn(1), (2, 3, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(turn(2), (3, 2, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(turn(3), (2, 3, vec![3, 6, 2, 5, 1, 4]));
        assert_eq!(turn(4), turn(0));
    }

    #[test]
    fn the_cut_turns_with_the_page() {
        // The right two thirds of the top row: 2 3.
        let crop = Crop {
            left: 1.0 / 3.0,
            top: 0.0,
            right: 1.0,
            bottom: 0.5,
        };
        let mut e = edit(0, crop);
        assert_eq!(apply(six(), &e).data, [2, 3]);
        for expected in [[2, 3], [3, 2], [3, 2], [2, 3]] {
            e.turn();
            let page = apply(six(), &e);
            assert_eq!(page.data, expected, "{e:?}");
        }
        assert_eq!(e.turns, 0);
    }

    #[test]
    fn a_cut_is_never_empty() {
        let nothing = Crop {
            left: 1.0,
            top: 0.9,
            right: 0.2,
            bottom: -3.0,
        };
        let page = apply(six(), &edit(0, nothing));
        assert_eq!((page.width, page.height, page.data.len()), (1, 1, 1));
    }

    #[test]
    fn clearing_whitens_paper_and_darkens_print() {
        let page = Pixels {
            data: vec![10, 60, 125, 200, 230, 255],
            ..six()
        };
        let e = PageEdit {
            clear: true,
            ..PageEdit::default()
        };
        assert_eq!(apply(page, &e).data, [0, 44, 127, 223, 255, 255]);
    }

    #[test]
    fn reducing_averages_colours() {
        let page = Pixels {
            width: 4,
            height: 2,
            components: 3,
            data: (0..8).flat_map(|i| [i * 10, 100, 0]).collect(),
        };
        let small = reduced(&page, 2);
        assert_eq!((small.width, small.height), (2, 1));
        // Pixels 0, 1, 4, 5 and 2, 3, 6, 7.
        assert_eq!(small.data, [25, 100, 0, 45, 100, 0]);
        assert_eq!(reduced(&page, 4), page);
    }
}
