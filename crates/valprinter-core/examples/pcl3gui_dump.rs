//! Writes one job's pixels and its PCL3 GUI bytes, for `tools/hpcups-compare`.
//!
//!     pcl3gui_dump MEDIA QUALITY COLOR PATTERN PAGES OUT.rgb OUT.pcl
//!
//! MEDIA is a4, letter, f4, legal or 4r; QUALITY draft, normal or best; COLOR color or
//! grayscale; PATTERN one of the names in `pattern()`. The page layout is printed as
//! key=value lines. OUT.rgb receives the raw rows (it may be a FIFO).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::ExitCode;

use valprinter_core::job::{ColorMode, PrintQuality, PrintSettings};
use valprinter_core::media::MediaSize;
use valprinter_core::pcl3gui::{Encoder, PageLayout};
use valprinter_core::testpage;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 7 {
        eprintln!("usage: pcl3gui_dump MEDIA QUALITY COLOR PATTERN PAGES OUT.rgb OUT.pcl");
        return ExitCode::from(2);
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pcl3gui_dump: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let settings = PrintSettings {
        media: match args[0].as_str() {
            "a4" => MediaSize::A4,
            "letter" => MediaSize::Letter,
            "f4" => MediaSize::F4,
            "legal" => MediaSize::Legal,
            "4r" => MediaSize::Photo4R,
            other => return Err(format!("unknown media {other}").into()),
        },
        quality: match args[1].as_str() {
            "draft" => PrintQuality::Draft,
            "normal" => PrintQuality::Normal,
            "best" => PrintQuality::Best,
            other => return Err(format!("unknown quality {other}").into()),
        },
        color: match args[2].as_str() {
            "color" => ColorMode::Color,
            "grayscale" => ColorMode::Grayscale,
            other => return Err(format!("unknown color {other}").into()),
        },
        ..PrintSettings::default()
    };
    let pattern = args[3].as_str();
    let pages: u32 = args[4].parse()?;

    let mut encoder = Encoder::new(settings, "hpcups-compare")?;
    let layout = *encoder.layout();
    println!(
        "width={}\nheight={}\ndpi={}\nleft={}\ntop={}",
        layout.width, layout.height, layout.dpi, layout.left, layout.top
    );

    let mut rgb = BufWriter::with_capacity(1 << 20, File::create(&args[5])?);
    let mut pcl = Vec::new();
    let mut row = vec![0u8; layout.row_bytes()];
    encoder.start_job(&mut pcl);
    for page_index in 0..pages {
        let mut page = encoder.begin_page(&mut pcl);
        let mut pattern_rows = Pattern::new(pattern, page_index)?;
        for y in 0..layout.height {
            pattern_rows.row(&layout, y, &mut row);
            rgb.write_all(&row)?;
            page.push_row(&row, &mut pcl)?;
        }
        encoder.finish_page(page, &mut pcl)?;
    }
    encoder.end_job(&mut pcl);
    rgb.flush()?;
    std::fs::write(&args[6], &pcl)?;
    Ok(())
}

/// Deterministic page content. Each pattern aims at different parts of mode 10.
struct Pattern {
    kind: Kind,
    rng: u64,
    prev: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Kind {
    TestPage,
    Photo,
    Noise,
    Edges,
    Mixed,
    Blank,
}

impl Pattern {
    fn new(name: &str, page: u32) -> Result<Self, String> {
        let kind = match name {
            "testpage" => Kind::TestPage,
            "photo" => Kind::Photo,
            "noise" => Kind::Noise,
            "edges" => Kind::Edges,
            "mixed" => Kind::Mixed,
            "blank" => Kind::Blank,
            other => return Err(format!("unknown pattern {other}")),
        };
        Ok(Self {
            kind,
            rng: 0x2335 + u64::from(page) * 7919,
            prev: Vec::new(),
        })
    }

    fn next(&mut self) -> u32 {
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.rng >> 33) as u32
    }

    fn row(&mut self, layout: &PageLayout, y: u32, row: &mut [u8]) {
        let w = layout.width as usize;
        match self.kind {
            Kind::TestPage => testpage::render_row(layout, y, row),
            Kind::Blank => row.fill(0xFF),
            Kind::Photo => {
                // Smooth gradients with a little grain: small deltas and short runs.
                for x in 0..w {
                    let grain = (self.next() % 7) as i32 - 3;
                    let px = [
                        (x * 255 / w) as i32 + grain,
                        (y as usize * 255 / layout.height as usize) as i32 - grain,
                        ((x + y as usize) % 512) as i32 / 2,
                    ];
                    for c in 0..3 {
                        row[x * 3 + c] = px[c].clamp(0, 255) as u8;
                    }
                }
            }
            Kind::Noise => {
                // Every pixel new: long literals with count spills. Blue at the last
                // column stays off pure blue, where hpcups itself reads past the row.
                for b in row.iter_mut() {
                    *b = self.next() as u8;
                }
                row[w * 3 - 3] |= 0x10;
            }
            Kind::Edges => self.edges(w, y, row),
            Kind::Mixed => self.mixed(w, y, row),
        }
        self.prev.clear();
        self.prev.extend_from_slice(row);
    }

    /// Hand-made boundaries: run and literal lengths around every count limit, seed copies
    /// of 0 to 600 pixels, blank rows between data, rows equal to the one above, and the
    /// last pixel equal to, or different from, its neighbours.
    fn edges(&mut self, w: usize, y: u32, row: &mut [u8]) {
        const LENGTHS: [usize; 16] = [
            1, 2, 3, 4, 7, 8, 9, 10, 255, 257, 258, 262, 263, 264, 518, 600,
        ];
        let band = y / 8;
        if band % 5 == 4 || y < 3 {
            row.fill(0xFF);
            return;
        }
        if y % 8 == 5 && !self.prev.is_empty() && self.prev.len() == row.len() {
            row.copy_from_slice(&self.prev);
            return;
        }
        row.fill(0xFF);
        let mut x = (band as usize * 37) % 700;
        let mut i = y as usize;
        while x < w {
            let len = LENGTHS[i % LENGTHS.len()].min(w - x);
            let colour = [
                (i * 40) as u8,
                (255 - i * 13) as u8,
                (i * 90 + y as usize) as u8,
            ];
            for k in 0..len {
                let p = &mut row[(x + k) * 3..(x + k) * 3 + 3];
                match i % 4 {
                    0 => p.copy_from_slice(&colour),
                    1 => {
                        p[0] = self.next() as u8;
                        p[1] = self.next() as u8;
                        p[2] = self.next() as u8 | 1;
                    }
                    2 => {
                        // Near the row above: two-byte deltas and their limits.
                        if let Some(up) = self.prev.get((x + k) * 3..(x + k) * 3 + 3) {
                            let d = [16i32, -17, 15, -16, 30, -32, 31, 0];
                            for c in 0..3 {
                                let v = i32::from(up[c]) + d[(k + c + i) % d.len()];
                                p[c] = v.clamp(0, 255) as u8;
                            }
                        }
                    }
                    _ => p.copy_from_slice(if k % 2 == 0 { &colour } else { &[0, 0, 0] }),
                }
            }
            x += len + LENGTHS[(i * 7) % LENGTHS.len()];
            i += 1;
        }
        // Vary how the row ends.
        let last = w - 1;
        match y % 4 {
            0 => {
                let c = [row[last * 3 - 3], row[last * 3 - 2], row[last * 3 - 1]];
                row[last * 3..].copy_from_slice(&c);
            }
            1 => row[last * 3..].copy_from_slice(&[10, 20, 30]),
            2 => row[last * 3..].copy_from_slice(&[255, 255, 255]),
            _ => {}
        }
    }

    /// Rectangles, text-like strokes and photo patches over white, changing every few rows.
    fn mixed(&mut self, w: usize, y: u32, row: &mut [u8]) {
        if self.prev.len() != row.len() || y.is_multiple_of(97) {
            row.fill(0xFF);
        } else {
            row.copy_from_slice(&self.prev);
        }
        if y.is_multiple_of(13) {
            return;
        }
        for _ in 0..(self.next() % 6) {
            let x0 = self.next() as usize % w;
            let len = (self.next() as usize % 400 + 1).min(w - x0);
            let kind = self.next() % 4;
            let colour = [self.next() as u8, self.next() as u8, self.next() as u8];
            for x in x0..x0 + len {
                let p = &mut row[x * 3..x * 3 + 3];
                match kind {
                    0 => p.copy_from_slice(&colour),
                    1 => p.copy_from_slice(if (x / 3) % 2 == 0 {
                        &[0, 0, 0]
                    } else {
                        &[255; 3]
                    }),
                    2 => {
                        for c in p.iter_mut() {
                            *c = c.saturating_add((self.next() % 9) as u8).saturating_sub(4);
                        }
                    }
                    _ => p.copy_from_slice(&[255; 3]),
                }
            }
        }
        let last = w - 1;
        if row[last * 3..] == [0, 0, 255] || row[last * 3..] == [0, 0, 254] {
            row[last * 3] = 1;
        }
    }
}
