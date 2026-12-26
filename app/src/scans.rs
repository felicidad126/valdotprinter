//! Pages scanned but not saved yet, and the sides of a card on its way to a copy. They live
//! in memory as JPEGs, the way the printer sends them, so a stack of pages stays small.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use valprinter_core::copy::{self, ScanImage};
use valprinter_core::job::{CardSide, PageChoice, PageEdit, ScanFormat, ScannedPage};
use valprinter_core::media::MediaSize;
use valprinter_core::scan_file::{self, Pixels, edit, jpeg, pdf};

/// Longest side of the picture on the screen, in pixels.
const PREVIEW: u32 = 1200;
const MAX_PAGES: usize = 100;

const GONE: &str = "halaman scan ini sudah tidak ada. Scan lagi";

/// A page as the scanner sent it.
pub struct Scan {
    pub jpeg: Vec<u8>,
    pub dpi: u32,
}

struct Page {
    about: ScannedPage,
    jpeg: Vec<u8>,
    /// For the screen, so looking at a page does not decode it at full size every time.
    small: Pixels,
}

impl Page {
    fn image(&self, edit: &PageEdit, format: ScanFormat) -> valprinter_core::Result<Vec<u8>> {
        // An untouched page keeps the bytes the scanner sent.
        if *edit == PageEdit::default() {
            return scan_file::encode(&self.jpeg, self.about.dpi, format);
        }
        let pixels = edit::apply(jpeg::decode(&self.jpeg)?, edit);
        scan_file::encode_pixels(&pixels, self.about.dpi, format)
    }
}

#[derive(Default)]
struct Inner {
    last_id: u32,
    pages: Vec<Arc<Page>>,
    /// The sides of a card, upright, and their resolution.
    front: Option<(Pixels, u32)>,
    back: Option<(Pixels, u32)>,
}

impl Inner {
    fn side(&mut self, side: CardSide) -> &mut Option<(Pixels, u32)> {
        match side {
            CardSide::Front => &mut self.front,
            CardSide::Back => &mut self.back,
        }
    }
}

#[derive(Default)]
pub struct Scans(Mutex<Inner>);

impl Scans {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_full(&self) -> Result<(), String> {
        if self.inner().pages.len() < MAX_PAGES {
            Ok(())
        } else {
            Err(format!(
                "sudah {MAX_PAGES} halaman. Simpan dulu, lalu mulai scan baru"
            ))
        }
    }

    pub fn add(&self, scan: Scan) -> Result<ScannedPage, String> {
        let pixels = jpeg::decode(&scan.jpeg).map_err(|e| e.to_string())?;
        let small = edit::reduced(&pixels, PREVIEW);
        let mut inner = self.inner();
        inner.last_id += 1;
        let about = ScannedPage {
            id: inner.last_id,
            width: pixels.width,
            height: pixels.height,
            dpi: scan.dpi,
        };
        inner.pages.push(Arc::new(Page {
            about,
            jpeg: scan.jpeg,
            small,
        }));
        Ok(about)
    }

    fn page(&self, id: u32) -> Result<Arc<Page>, String> {
        let inner = self.inner();
        let page = inner.pages.iter().find(|page| page.about.id == id);
        page.cloned().ok_or_else(|| GONE.into())
    }

    /// The page as a `data:` URL, turned and cleared up. The screen draws the cut itself.
    pub fn preview(&self, id: u32, edit: &PageEdit) -> Result<String, String> {
        let page = self.page(id)?;
        let edit = PageEdit {
            crop: Default::default(),
            ..*edit
        };
        data_url(&edit::apply(page.small.clone(), &edit))
    }

    pub fn remove(&self, id: u32) {
        self.inner().pages.retain(|page| page.about.id != id);
    }

    pub fn clear(&self) {
        self.inner().pages.clear();
    }

    /// The chosen pages as files in `format`: one PDF, or an image for each page.
    pub fn files(
        &self,
        choices: &[PageChoice],
        format: ScanFormat,
    ) -> Result<Vec<Vec<u8>>, String> {
        if choices.is_empty() {
            return Err("belum ada halaman untuk disimpan".into());
        }
        // A PDF holds its pages as JPEGs.
        let image = match format {
            ScanFormat::Pdf => ScanFormat::Jpeg,
            image => image,
        };
        let mut pages = Vec::with_capacity(choices.len());
        for PageChoice { id, edit } in choices {
            let page = self.page(*id)?;
            pages.push((
                page.image(edit, image).map_err(|e| e.to_string())?,
                page.about.dpi,
            ));
        }
        if format == ScanFormat::Pdf {
            return Ok(vec![pdf::from_jpegs(&pages).map_err(|e| e.to_string())?]);
        }
        Ok(pages.into_iter().map(|(bytes, _)| bytes).collect())
    }

    /// Keeps one side of a card and returns its picture for the screen.
    pub fn set_side(&self, side: CardSide, scan: Scan) -> Result<String, String> {
        let pixels = jpeg::decode_rgb(&scan.jpeg).map_err(|e| e.to_string())?;
        let pixels = edit::apply(pixels, &PageEdit::for_scan(MediaSize::Card));
        let url = side_url(&pixels)?;
        *self.inner().side(side) = Some((pixels, scan.dpi));
        Ok(url)
    }

    /// Turns a side that lay on the glass upside down, and returns its new picture.
    pub fn turn_side(&self, side: CardSide) -> Result<String, String> {
        let half = PageEdit {
            turns: 2,
            ..PageEdit::default()
        };
        let mut inner = self.inner();
        let slot = inner.side(side);
        let (pixels, dpi) = slot.take().ok_or("sisi kartu ini belum di-scan")?;
        let pixels = edit::apply(pixels, &half);
        let url = side_url(&pixels);
        *slot = Some((pixels, dpi));
        url
    }

    /// Both sides on one sheet of `media`.
    pub fn card_sheet(&self, media: MediaSize) -> Result<ScanImage, String> {
        let inner = self.inner();
        let (Some(front), Some(back)) = (&inner.front, &inner.back) else {
            return Err("scan kedua sisi kartu dulu".into());
        };
        let image = |(pixels, dpi): &(Pixels, u32)| ScanImage::from_pixels(pixels.clone(), *dpi);
        image(front)
            .and_then(|front| copy::card_sheet(&front, &image(back)?, media))
            .map_err(|e| e.to_string())
    }

    /// Forgets the card. ID cards are not something to keep around.
    pub fn clear_card(&self) {
        let mut inner = self.inner();
        inner.front = None;
        inner.back = None;
    }
}

fn side_url(pixels: &Pixels) -> Result<String, String> {
    data_url(&edit::reduced(pixels, PREVIEW / 2))
}

fn data_url(pixels: &Pixels) -> Result<String, String> {
    let jpeg = jpeg::encode(pixels, 100).map_err(|e| e.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)))
}

/// Endings the user may have typed along with the name.
const ENDINGS: [&str; 4] = [".pdf", ".jpg", ".jpeg", ".png"];

/// `name` as Windows and Android accept it for a file, without an ending.
pub fn file_stem(name: &str) -> String {
    let name = name.trim();
    let ending = ENDINGS.iter().find_map(|ending| {
        let at = name.len().checked_sub(ending.len())?;
        (name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(ending)).then_some(at)
    });
    let name = &name[..ending.unwrap_or(name.len())];
    let clean: String = name
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(120)
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    // Names of devices, with or without an ending, since DOS.
    let device = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered = device.len() == 4
        && (device.starts_with("COM") || device.starts_with("LPT"))
        && device.ends_with(|c: char| c.is_ascii_digit());
    if clean.is_empty() {
        "Scan".into()
    } else if numbered || matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        format!("Scan {clean}")
    } else {
        clean.to_string()
    }
}

/// Names for `count` files, without endings: the name itself, or numbered.
pub fn file_names(stem: &str, count: usize) -> Vec<String> {
    if count == 1 {
        return vec![stem.to_string()];
    }
    (1..=count).map(|n| format!("{stem}-{n}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use valprinter_core::job::Crop;
    use valprinter_document::Document;

    /// A page with a dark left half.
    fn scan(width: u32, height: u32) -> Scan {
        let row = (0..width).map(|x| if x < width / 2 { 40 } else { 240 });
        let pixels = Pixels {
            width,
            height,
            components: 1,
            data: row.collect::<Vec<u8>>().repeat(height as usize),
        };
        Scan {
            jpeg: jpeg::encode(&pixels, 150).unwrap(),
            dpi: 150,
        }
    }

    fn choice(id: u32, edit: PageEdit) -> PageChoice {
        PageChoice { id, edit }
    }

    #[test]
    fn pages_become_one_pdf_or_many_images() {
        let scans = Scans::default();
        let sent = scan(300, 200);
        let jpeg = sent.jpeg.clone();
        let a = scans.add(sent).unwrap();
        let b = scans.add(scan(100, 400)).unwrap();
        assert_eq!((a.id, a.width, a.height, b.id), (1, 300, 200, 2));

        // In the order chosen, and one of them turned and cut in half.
        let half = PageEdit {
            turns: 1,
            crop: Crop {
                bottom: 0.5,
                ..Crop::default()
            },
            clear: false,
        };
        let choices = [choice(b.id, half), choice(a.id, PageEdit::default())];
        let pdf = scans.files(&choices, ScanFormat::Pdf).unwrap();
        assert_eq!(pdf.len(), 1);
        assert_eq!(Document::open(pdf[0].clone().into()).unwrap().pages(), 2);
        let text = String::from_utf8_lossy(&pdf[0]);
        assert!(text.contains("/Width 400 /Height 50"), "the edited page");
        assert!(text.contains("/Width 300 /Height 200"));

        let images = scans.files(&choices, ScanFormat::Jpeg).unwrap();
        assert_eq!(images.len(), 2);
        assert_eq!(images[1], jpeg, "an untouched page is not encoded again");
        let pngs = scans.files(&choices, ScanFormat::Png).unwrap();
        assert!(pngs.iter().all(|png| png.starts_with(b"\x89PNG")));

        scans.remove(a.id);
        assert_eq!(scans.files(&choices, ScanFormat::Pdf).unwrap_err(), GONE);
        scans.clear();
        assert!(scans.preview(b.id, &PageEdit::default()).is_err());
        assert!(scans.files(&[], ScanFormat::Pdf).is_err());
    }

    #[test]
    fn preview_is_small_and_ignores_the_cut() {
        let scans = Scans::default();
        let page = scans.add(scan(2600, 1300)).unwrap();
        let edit = PageEdit {
            turns: 1,
            crop: Crop {
                right: 0.1,
                ..Crop::default()
            },
            clear: true,
        };
        let url = scans.preview(page.id, &edit).unwrap();
        let bytes = STANDARD
            .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let shown = jpeg::decode(&bytes).unwrap();
        assert_eq!((shown.width, shown.height), (434, 867));
        // Turned clockwise the dark half is on top, and clearing made the rest white.
        assert!(shown.data[..434].iter().all(|&v| v < 40));
        assert!(shown.data[434 * 860..434 * 861].iter().all(|&v| v > 250));
    }

    #[test]
    fn a_card_needs_both_sides_and_is_forgotten() {
        let scans = Scans::default();
        let (width, height) = MediaSize::Card.pixels(150);
        let side = |side| scans.set_side(side, scan(width, height));
        side(CardSide::Front).unwrap();
        assert!(scans.card_sheet(MediaSize::A4).is_err());
        let shown = |url: String| {
            let bytes = STANDARD.decode(url.split_once(',').unwrap().1).unwrap();
            jpeg::decode(&bytes).unwrap()
        };
        // It lay on its side, with the dark half along the front of the glass. Upright, that
        // is the bottom.
        let picture = shown(side(CardSide::Back).unwrap());
        assert!(picture.width > picture.height);
        let ends = |p: &Pixels| (p.data[0] > 200, *p.data.last().unwrap() > 200);
        assert_eq!(ends(&picture), (true, false));
        let picture = shown(scans.turn_side(CardSide::Back).unwrap());
        assert_eq!(ends(&picture), (false, true));
        let sheet = scans.card_sheet(MediaSize::A4).unwrap();
        assert_eq!((sheet.width, sheet.height), MediaSize::A4.pixels(150));
        scans.clear_card();
        assert!(scans.card_sheet(MediaSize::A4).is_err());
        assert!(scans.turn_side(CardSide::Front).is_err());
    }

    #[test]
    fn file_names_are_safe() {
        for (typed, name) in [
            ("Kwitansi Desember", "Kwitansi Desember"),
            ("Kwitansi.PDF", "Kwitansi"),
            ("Foto.jpeg", "Foto"),
            ("a/b\\c:d*e?\"f<g>h|i", "a-b-c-d-e--f-g-h-i"),
            ("..\\..\\rahasia", "-..-rahasia"),
            ("  .  ", "Scan"),
            (".pdf", "Scan"),
            ("nul", "Scan nul"),
            ("COM1.txt", "Scan COM1.txt"),
            ("Computer", "Computer"),
            ("é.pdf", "é"),
        ] {
            assert_eq!(file_stem(typed), name, "{typed:?}");
        }
        assert_eq!(file_stem(&"x".repeat(500)).len(), 120);
        assert_eq!(file_names("a", 1), ["a"]);
        assert_eq!(file_names("a", 3), ["a-1", "a-2", "a-3"]);
    }
}
