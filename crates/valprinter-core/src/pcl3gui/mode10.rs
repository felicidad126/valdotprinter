//! Raster compression mode 10, the RGB delta-row format PCL3 GUI printers read.
//!
//! Ported from hpcups `Mode10.cpp` (HPLIP, BSD-3-Clause, © HP). Each row is coded against
//! the previous one (the seed row): runs copied from the seed, run-length repeats, and
//! literal pixels sent either as a 15-bit difference from the pixel above or as 23 bits
//! of colour. The lowest bit of blue never reaches the printer.
//!
//! The port keeps hpcups' control flow, so for the same rows it emits the same bytes; the
//! `hpcups-compare` tool in the repository checks that against the real filter.

/// `kWhite` in hpcups: white with the dropped blue bit cleared. Pixels are compared under
/// this mask.
const WHITE: u32 = 0x00FF_FFFE;

const LITERAL: u8 = 0x00;
const RLE: u8 = 0x80;

// Where the first pixel of a literal or run comes from.
const NEW_PIXEL: u8 = 0x00;
const WEST_PIXEL: u8 = 0x20;
const NORTH_EAST_PIXEL: u8 = 0x40;
const CACHED_COLOR: u8 = 0x60;

/// Mode 10 state for one page: the seed row the printer also keeps.
#[derive(Debug, Clone)]
pub(crate) struct Mode10 {
    seed: Vec<u8>,
    row: Vec<u8>,
    seeded: bool,
}

impl Mode10 {
    /// `width` is in pixels; rows are 3 bytes per pixel, R G B.
    pub(crate) fn new(width: usize) -> Self {
        Self {
            seed: vec![0xFF; width * 3],
            row: vec![0; width * 3],
            seeded: false,
        }
    }

    /// Back to a white seed row, as the printer does after a vertical move (`ESC*b#Y`) and
    /// at the end of a page. hpcups' `Mode10::Flush`.
    pub(crate) fn reset(&mut self) {
        if self.seeded {
            self.seed.fill(0xFF);
            self.seeded = false;
        }
    }

    /// Appends one compressed row to `out`. A row equal to the seed compresses to nothing.
    /// hpcups' `Mode10::Process`.
    pub(crate) fn compress(&mut self, input: &[u8], out: &mut Vec<u8>) {
        assert_eq!(input.len(), self.seed.len(), "row width changed mid-page");
        self.row.copy_from_slice(input);
        encode_row(&mut self.row, &self.seed, out);
        self.seed.copy_from_slice(input);
        self.seeded = true;
    }
}

fn encode_row(cur: &mut [u8], seed: &[u8], out: &mut Vec<u8>) {
    let last = cur.len() / 3 - 1;

    // A sentinel in place of the last pixel, different from its west and north neighbours,
    // ends every scan below without bounds checks; the real pixel goes back before it is
    // coded. hpcups compares against the unmasked value but stores the masked one, so the
    // first loop is exactly theirs.
    let real_last = get(cur, last);
    let mut new_last = real_last;
    while (last > 0 && get(cur, last - 1) == new_last) || get(seed, last) == new_last {
        new_last = new_last.wrapping_add(0x100);
        put(cur, last, new_last);
    }
    // Once green carries past 24 bits the stored sentinel can match a neighbour after all,
    // and hpcups would read past the row. Only then does this loop run.
    while (last > 0 && get(cur, last - 1) == get(cur, last)) || get(seed, last) == get(cur, last) {
        let next = get(cur, last).wrapping_add(0x100);
        put(cur, last, next);
    }

    let mut cur_px = 0usize;
    let mut cached = WHITE;

    loop {
        let copy_start = cur_px;
        while get(seed, cur_px) == get(cur, cur_px) {
            cur_px += 1;
        }
        let seed_copy = cur_px - copy_start;

        let cmd;
        let source;
        let mut count: usize;

        if cur_px == last {
            put(cur, last, real_last);
            if get(seed, cur_px) == real_last {
                break;
            }
            cmd = LITERAL;
            source = NEW_PIXEL;
            count = 1;
            cur_px += 1;
        } else {
            let run_start = cur_px;
            let run = get(cur, cur_px);
            cur_px += 1;
            while run == get(cur, cur_px) {
                cur_px += 1;
            }
            cur_px -= 1;
            count = cur_px - run_start;

            let mut run_source = NEW_PIXEL;
            if count > 0 {
                cur_px += 1;
                count += 1;
                let start = cur_px - count;
                if cached == run {
                    run_source = CACHED_COLOR;
                } else if get(seed, start + 1) == run {
                    run_source = NORTH_EAST_PIXEL;
                } else if start > 0 && get(cur, start - 1) == run {
                    run_source = WEST_PIXEL;
                } else {
                    cached = run;
                }
            }

            if cur_px == last && real_last == run {
                put(cur, last, real_last);
                count += 1;
                cur_px += 1;
            }

            if count > 0 {
                cmd = RLE;
                source = run_source;
            } else {
                // Not a run, so a literal: it lasts until a pixel starts a run or matches
                // the seed.
                let first = get(cur, cur_px);
                cmd = LITERAL;
                source = if cached == first {
                    CACHED_COLOR
                } else if get(seed, cur_px + 1) == first {
                    NORTH_EAST_PIXEL
                } else if cur_px > 0 && get(cur, cur_px - 1) == first {
                    WEST_PIXEL
                } else {
                    cached = first;
                    NEW_PIXEL
                };

                let literal_start = cur_px;
                let mut next = get(cur, cur_px + 1);
                loop {
                    cur_px += 1;
                    if cur_px == last {
                        put(cur, last, real_last);
                        cur_px += 1;
                        break;
                    }
                    let this = next;
                    next = get(cur, cur_px + 1);
                    if this == next || this == get(seed, cur_px) {
                        break;
                    }
                }
                count = cur_px - literal_start;
            }
        }

        if cmd == LITERAL {
            out.push(cmd | source | (seed_copy.min(3) as u8) << 3 | (count - 1).min(7) as u8);
            if seed_copy >= 3 {
                push_vli(seed_copy - 3, out);
            }
            // The first pixel is implied when it comes from elsewhere, but still counts.
            let first_coded = if source == NEW_PIXEL { 1 } else { 2 };
            for n in first_coded..=count {
                let px = cur_px - count + n - 1;
                push_pixel(get(cur, px), get(seed, px), out);
                // Counts past 7 continue in a byte after the 8th pixel, then every 255.
                if n >= 8 && (n - 8) % 255 == 0 {
                    out.push((count - n).min(255) as u8);
                }
            }
        } else {
            out.push(cmd | source | (seed_copy.min(3) as u8) << 3 | (count - 2).min(7) as u8);
            if seed_copy >= 3 {
                push_vli(seed_copy - 3, out);
            }
            if source == NEW_PIXEL {
                let px = cur_px - count;
                push_pixel(get(cur, px), get(seed, px), out);
            }
            if count - 2 >= 7 {
                push_vli(count - 9, out);
            }
        }

        if cur_px > last {
            break;
        }
    }
}

/// A pixel as hpcups' `get3Pixel` reads it: `0x00RRGGBB` under the `WHITE` mask.
fn get(row: &[u8], px: usize) -> u32 {
    let i = px * 3;
    (u32::from(row[i]) << 16 | u32::from(row[i + 1]) << 8 | u32::from(row[i + 2])) & WHITE
}

fn put(row: &mut [u8], px: usize, pixel: u32) {
    let i = px * 3;
    let p = pixel & WHITE;
    row[i] = (p >> 16) as u8;
    row[i + 1] = (p >> 8) as u8;
    row[i + 2] = p as u8;
}

/// One literal pixel: two bytes for a small difference from the pixel above
/// (`1 rrrrr ggggg bbbbb`, blue halved), otherwise three bytes of colour shifted right by
/// one. hpcups' `ShortDelta` plus the fallback.
fn push_pixel(pixel: u32, above: u32, out: &mut Vec<u8>) {
    let channel = |p: u32, shift: u32| ((p >> shift) & 0xFF) as i32;
    let dr = channel(pixel, 16) - channel(above, 16);
    let dg = channel(pixel, 8) - channel(above, 8);
    let db = channel(pixel, 0) - channel(above, 0);

    if (-16..=15).contains(&dr) && (-16..=15).contains(&dg) && (-32..=30).contains(&db) {
        let delta = ((dr << 10) & 0x7C00) | ((dg << 5) & 0x03E0) | ((db >> 1) & 0x1F) | 0x8000;
        out.push((delta >> 8) as u8);
        out.push(delta as u8);
    } else {
        let packed = pixel >> 1;
        out.push((packed >> 16) as u8);
        out.push((packed >> 8) as u8);
        out.push(packed as u8);
    }
}

/// Counts that outgrow their bit field continue in bytes; 255 means "more follows", so a
/// remainder of exactly 255 is closed with a zero. hpcups' `outputVLIBytesConsecutively`.
fn push_vli(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let byte = n.min(255);
        out.push(byte as u8);
        if n == 255 {
            out.push(0);
        }
        n -= byte;
        if n == 0 {
            break;
        }
    }
}

/// A mode 10 decoder written from the format, independent of the encoder above, so the
/// tests can check that every row comes back.
#[cfg(test)]
pub(crate) mod decode {
    use super::*;

    struct Reader<'a> {
        data: &'a [u8],
        pos: usize,
    }

    impl Reader<'_> {
        fn byte(&mut self) -> u8 {
            let b = self.data[self.pos];
            self.pos += 1;
            b
        }

        fn vli(&mut self) -> usize {
            let mut total = 0;
            loop {
                let b = self.byte();
                total += usize::from(b);
                if b != 255 {
                    return total;
                }
            }
        }

        fn pixel(&mut self, above: u32) -> u32 {
            let b0 = self.byte();
            let b1 = self.byte();
            if b0 & 0x80 != 0 {
                let delta = u32::from(b0) << 8 | u32::from(b1);
                let signed5 = |v: u32| ((v & 0x1F) as i32) << 27 >> 27;
                let add = |shift: u32, d: i32| {
                    ((((above >> shift) & 0xFF) as i32 + d) as u32 & 0xFF) << shift
                };
                (add(16, signed5(delta >> 10))
                    | add(8, signed5(delta >> 5))
                    | add(0, signed5(delta) * 2))
                    & WHITE
            } else {
                let b2 = self.byte();
                ((u32::from(b0) << 16 | u32::from(b1) << 8 | u32::from(b2)) << 1) & WHITE
            }
        }
    }

    pub(crate) fn row(data: &[u8], seed: &[u8]) -> Vec<u8> {
        let width = seed.len() / 3;
        let mut out = seed.to_vec();
        let mut r = Reader { data, pos: 0 };
        let mut px = 0usize;
        let mut cached = WHITE;

        while r.pos < data.len() {
            let cmd = r.byte();
            let mut seed_copy = usize::from((cmd >> 3) & 0x03);
            if seed_copy == 3 {
                seed_copy += r.vli();
            }
            px += seed_copy; // `out` starts as the seed.

            let source = cmd & 0x60;
            let borrowed = |out: &[u8], px: usize, cached: u32| match source {
                WEST_PIXEL => get(out, px - 1),
                NORTH_EAST_PIXEL => get(seed, px + 1),
                _ => cached,
            };

            if cmd & 0x80 == LITERAL {
                let mut count = usize::from(cmd & 0x07) + 1;
                let extended = count == 8;
                let mut n = 1;
                while n <= count {
                    let pixel = if n == 1 && source != NEW_PIXEL {
                        borrowed(&out, px, cached)
                    } else {
                        r.pixel(get(seed, px))
                    };
                    if n == 1 && source == NEW_PIXEL {
                        cached = pixel;
                    }
                    put(&mut out, px, pixel);
                    px += 1;
                    if extended && n >= 8 && (n - 8) % 255 == 0 {
                        count += usize::from(r.byte());
                    }
                    n += 1;
                }
            } else {
                let mut count = usize::from(cmd & 0x07) + 2;
                let pixel = if source == NEW_PIXEL {
                    let p = r.pixel(get(seed, px));
                    cached = p;
                    p
                } else {
                    borrowed(&out, px, cached)
                };
                if count == 9 {
                    count += r.vli();
                }
                for _ in 0..count {
                    put(&mut out, px, pixel);
                    px += 1;
                }
            }
            assert!(px <= width, "decoded past the end of the row");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic generator; the tests need varied rows, not good randomness.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as u32
        }
        fn below(&mut self, n: u32) -> u32 {
            self.next() % n
        }
    }

    fn masked(row: &[u8]) -> Vec<u8> {
        row.chunks(3)
            .flat_map(|p| [p[0], p[1], p[2] & 0xFE])
            .collect()
    }

    fn round_trip(rows: &[Vec<u8>]) {
        let width = rows[0].len() / 3;
        let mut enc = Mode10::new(width);
        let mut seed = vec![0xFF; width * 3];
        for (y, row) in rows.iter().enumerate() {
            let mut data = Vec::new();
            enc.compress(row, &mut data);
            let decoded = decode::row(&data, &masked(&seed));
            assert_eq!(decoded, masked(row), "row {y} does not round-trip");
            seed = row.clone();
        }
    }

    /// Rows built from runs, literal stretches, copies of the row above and near-copies,
    /// with lengths around every count boundary of the format.
    fn structured_rows(rng: &mut Lcg, width: usize, height: usize) -> Vec<Vec<u8>> {
        const LENGTHS: [usize; 14] = [1, 2, 3, 4, 7, 8, 9, 10, 257, 258, 263, 264, 518, 600];
        let palette: [[u8; 3]; 5] = [[255; 3], [0; 3], [0, 0, 255], [255, 0, 0], [12, 200, 90]];
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for y in 0..height {
            let above = rows.last().cloned().unwrap_or_else(|| vec![255; width * 3]);
            let mut row = Vec::with_capacity(width * 3);
            while row.len() < width * 3 {
                let len = LENGTHS[rng.below(LENGTHS.len() as u32) as usize];
                let x0 = row.len() / 3;
                match rng.below(5) {
                    0 => {
                        let c = palette[rng.below(5) as usize];
                        (0..len).for_each(|_| row.extend_from_slice(&c));
                    }
                    1 => (0..len).for_each(|_| {
                        row.extend_from_slice(&[
                            rng.next() as u8,
                            rng.next() as u8,
                            rng.next() as u8,
                        ])
                    }),
                    2 => (x0..x0 + len).take_while(|x| *x < width).for_each(|x| {
                        row.extend_from_slice(&above[x * 3..x * 3 + 3]);
                    }),
                    3 => (x0..x0 + len).take_while(|x| *x < width).for_each(|x| {
                        // Small changes exercise the two-byte form and its edges.
                        let d = [-17i32, -16, -1, 0, 1, 15, 16, 30, 31, 32, -32, -33];
                        for c in 0..3 {
                            let v = i32::from(above[x * 3 + c]) + d[rng.below(12) as usize];
                            row.push(v.clamp(0, 255) as u8);
                        }
                    }),
                    _ => {
                        // Alternating pairs: west and north-east sources.
                        let a = palette[rng.below(5) as usize];
                        let b = palette[rng.below(5) as usize];
                        (0..len)
                            .for_each(|i| row.extend_from_slice(if i % 2 == 0 { &a } else { &b }));
                    }
                }
            }
            row.truncate(width * 3);
            if y % 7 == 3 {
                row = above.clone();
            }
            rows.push(row);
        }
        rows
    }

    #[test]
    fn identical_row_compresses_to_nothing() {
        let mut enc = Mode10::new(4);
        let mut out = Vec::new();
        enc.compress(&[255; 12], &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn single_new_pixel_is_a_literal() {
        // Seed white, row = black then white: one literal, new pixel, 3-byte colour.
        let mut enc = Mode10::new(3);
        let mut out = Vec::new();
        enc.compress(&[0, 0, 0, 255, 255, 255, 255, 255, 255], &mut out);
        assert_eq!(out, [0x00, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn run_of_black_uses_rle() {
        let mut enc = Mode10::new(20);
        let mut out = Vec::new();
        enc.compress(&[0; 60], &mut out);
        // RLE, new pixel, count 20 = 2 + 7 + 11 more.
        assert_eq!(out, [0x87, 0x00, 0x00, 0x00, 11]);
    }

    #[test]
    fn vli_closes_exact_255() {
        let mut out = Vec::new();
        push_vli(255, &mut out);
        assert_eq!(out, [255, 0]);
        out.clear();
        push_vli(300, &mut out);
        assert_eq!(out, [255, 45]);
        out.clear();
        push_vli(0, &mut out);
        assert_eq!(out, [0]);
    }

    #[test]
    fn random_rows_round_trip() {
        let mut rng = Lcg(7);
        for width in [1usize, 2, 3, 9, 64, 1000] {
            let rows: Vec<Vec<u8>> = (0..40)
                .map(|_| (0..width * 3).map(|_| rng.next() as u8).collect())
                .collect();
            round_trip(&rows);
        }
    }

    #[test]
    fn structured_rows_round_trip() {
        let mut rng = Lcg(2335);
        for width in [2usize, 5, 17, 300, 2411] {
            round_trip(&structured_rows(&mut rng, width, 60));
        }
    }

    #[test]
    fn sentinel_overflow_stays_in_the_row() {
        // White last pixels over a pure blue one: the case where hpcups' sentinel wraps.
        let width = 6;
        let mut above = vec![255u8; width * 3];
        above[(width - 1) * 3..].copy_from_slice(&[0, 0, 255]);
        let row = vec![255u8; width * 3];
        round_trip(&[above.clone(), row.clone()]);
        let mut left_blue = vec![255u8; width * 3];
        left_blue[(width - 2) * 3..(width - 1) * 3].copy_from_slice(&[0, 0, 254]);
        round_trip(&[vec![255; width * 3], left_blue]);
    }
}
