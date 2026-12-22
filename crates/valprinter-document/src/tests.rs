use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use valprinter_core::job::{Orientation, PrintSettings, Scale, Side};

use super::*;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

fn open(bytes: Vec<u8>) -> Document {
    Document::open(Arc::new(bytes)).unwrap()
}

/// A PDF with one page per `(page attributes, content)`.
fn pdf(pages: &[(&str, &str)]) -> Vec<u8> {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 3 + 2 * i))
        .collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len()),
    ];
    for (i, (attributes, content)) in pages.iter().enumerate() {
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R{attributes}/Contents {} 0 R>>",
            4 + 2 * i
        ));
        objects.push(format!(
            "<</Length {}>>stream\n{content}\nendstream",
            content.len()
        ));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, object) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
    }
    let start = out.len();
    out.extend(xref.bytes());
    out.extend(
        format!(
            "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

fn png(image: impl Into<DynamicImage>) -> Vec<u8> {
    encoded(image, ImageFormat::Png)
}

fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.into().write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// The printable area of page `number`.
struct Printed {
    width: usize,
    rows: Vec<Vec<u8>>,
}

impl Printed {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.rows[y][x * 3..][..3].try_into().unwrap()
    }

    /// The box around everything that is not white: left, top, right, bottom.
    fn ink(&self) -> Option<[usize; 4]> {
        let mut ink: Option<[usize; 4]> = None;
        for y in 0..self.rows.len() {
            for x in (0..self.width).filter(|&x| self.at(x, y) != WHITE) {
                let [l, t, r, b] = ink.unwrap_or([x, y, x, y]);
                ink = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
        ink
    }
}

fn print(bytes: Vec<u8>, number: u32, dpi: u32, settings: &FileSettings) -> Printed {
    let document = open(bytes);
    let layout = PageLayout::preview(&settings.print, dpi);
    let mut painter = document.painter(&layout, settings);
    let mut page = painter.page(number).unwrap();
    let rows = (0..layout.height)
        .map(|y| {
            let mut row = vec![7; layout.row_bytes()];
            page.row(y, &mut row);
            row
        })
        .collect();
    Printed {
        width: layout.width as usize,
        rows,
    }
}

fn with(scale: Scale, orientation: Orientation) -> FileSettings {
    FileSettings {
        scale,
        orientation,
        ..FileSettings::default()
    }
}

/// A4 exactly as CUPS has it, so 100% lines up with the sheet.
const A4: &str = "/MediaBox[0 0 595.44 841.68]";

#[test]
fn full_size_pdf_lines_up_with_the_sheet() {
    // A one-inch square, one inch from the left and top edges of the sheet.
    let content = "1 0 0 rg 72 697.68 72 72 re f";
    let page = print(
        pdf(&[(A4, content)]),
        1,
        100,
        &with(Scale::Full, Orientation::Auto),
    );
    // The printable area starts 12 px into the sheet.
    let [left, top, right, bottom] = page.ink().unwrap();
    assert!(
        left.abs_diff(88) <= 1 && top.abs_diff(88) <= 1,
        "{left} {top}"
    );
    assert!((right - left).abs_diff(100) <= 1 && (bottom - top).abs_diff(100) <= 1);
    assert_eq!(page.at(130, 130), RED);
}

#[test]
fn fit_keeps_the_edges_of_the_page() {
    let frame = "0 0 1 RG 4 w 2 2 591.44 837.68 re S";
    let page = print(pdf(&[(A4, frame)]), 1, 100, &FileSettings::default());
    let [left, top, right, bottom] = page.ink().unwrap();
    // The margins take a bigger share of the width than of the height, so the width decides.
    assert_eq!((left, right), (0, page.width));
    assert!(top <= 5 && page.rows.len() - bottom <= 5, "{top} {bottom}");
}

#[test]
fn smaller_scales_stay_centred() {
    let fill = "1 0 0 rg 0 0 595.44 841.68 re f";
    let page = print(
        pdf(&[(A4, fill)]),
        1,
        100,
        &with(Scale::Half, Orientation::Auto),
    );
    let [left, top, right, bottom] = page.ink().unwrap();
    assert!((right - left).abs_diff(413) <= 2 && (bottom - top).abs_diff(585) <= 2);
    assert!(left.abs_diff(page.width - right) <= 1);
    assert!(top.abs_diff(page.rows.len() - bottom) <= 1);
}

/// A wide page with its left part red and its right part blue.
const WIDE: (&str, &str) = (
    "/MediaBox[0 0 400 200]",
    "1 0 0 rg 0 0 100 200 re f 0 0 1 rg 300 0 100 200 re f",
);

#[test]
fn wide_pages_are_turned_to_fit() {
    let page = print(pdf(&[WIDE]), 1, 50, &FileSettings::default());
    let [_, top, _, bottom] = page.ink().unwrap();
    let middle = page.width / 2;
    // A quarter turn counterclockwise: the right side ends up on top.
    assert_eq!(page.at(middle, top + 5), BLUE);
    assert_eq!(page.at(middle, bottom - 5), RED);
    assert_eq!((top, bottom), (0, page.rows.len()));

    let upright = print(
        pdf(&[WIDE]),
        1,
        50,
        &with(Scale::Fit, Orientation::Portrait),
    );
    let [left, top, right, bottom] = upright.ink().unwrap();
    assert_eq!((left, right), (0, upright.width));
    assert_eq!(upright.at(5, (top + bottom) / 2), RED);
    assert_eq!(upright.at(right - 5, (top + bottom) / 2), BLUE);
}

#[test]
fn pdf_and_image_turn_the_same_way() {
    let image = RgbImage::from_fn(400, 200, |x, _| {
        Rgb(match x {
            0..100 => RED,
            300.. => BLUE,
            _ => WHITE,
        })
    });
    for orientation in [
        Orientation::Auto,
        Orientation::Portrait,
        Orientation::Landscape,
    ] {
        for side in [Side::Front, Side::Back] {
            let settings = FileSettings {
                side,
                ..with(Scale::Fit, orientation)
            };
            let a = print(pdf(&[WIDE]), 1, 50, &settings);
            let b = print(png(image.clone()), 1, 50, &settings);
            let ([l, t, r, bottom], other) = (a.ink().unwrap(), b.ink().unwrap());
            assert!(
                [l, t, r, bottom]
                    .iter()
                    .zip(other)
                    .all(|(a, b)| a.abs_diff(b) <= 1),
                "{orientation:?}: {:?} {other:?}",
                [l, t, r, bottom]
            );
            assert_eq!(
                a.at(l + 5, t + 5),
                b.at(l + 5, t + 5),
                "{orientation:?} {side:?}"
            );
        }
    }
}

#[test]
fn backs_of_turned_pages_face_the_other_way() {
    let settings = FileSettings {
        side: Side::Back,
        ..FileSettings::default()
    };
    let page = print(pdf(&[WIDE]), 1, 50, &settings);
    let middle = page.width / 2;
    assert_eq!(page.at(middle, 5), RED);
    assert_eq!(page.at(middle, page.rows.len() - 5), BLUE);

    // Upright pages are not touched: the user already turns the stack the right way.
    let page = print(
        pdf(&[(A4, "1 0 0 rg 0 421 600 421 re f")]),
        1,
        20,
        &settings,
    );
    assert_eq!(page.at(80, 20), RED);
    assert_eq!(page.at(80, page.rows.len() - 20), WHITE);
}

#[test]
fn a_page_marked_as_rotated_prints_upright() {
    // Stored tall, shown wide after a clockwise quarter turn: its bottom is on the left.
    let tall = (
        "/MediaBox[0 0 200 400]/Rotate 90",
        "1 0 0 rg 0 0 200 100 re f",
    );
    let page = print(
        pdf(&[tall]),
        1,
        50,
        &with(Scale::Fit, Orientation::Portrait),
    );
    let [left, _, right, _] = page.ink().unwrap();
    assert_eq!(left, 0);
    assert!(right.abs_diff(page.width / 4) <= 1, "{right}");
}

#[test]
fn bands_join_without_a_seam() {
    // Slanted lines all over the page, across the band border at row 1024.
    let content: String = (0..80)
        .map(|i| format!("{} 0 m {} 842 l S ", i * 12 - 200, i * 12))
        .collect();
    let settings = FileSettings::default();
    let document = open(pdf(&[(A4, &content)]));
    let layout = PageLayout::preview(&settings.print, 120);
    assert!(layout.height > 1100);
    let mut painter = document.painter(&layout, &settings);
    let mut page = painter.page(1).unwrap();
    let mut row = |y| {
        let mut row = vec![0; layout.row_bytes()];
        page.row(y, &mut row);
        row
    };
    // Each row moves the slanted lines by the same small step, so neighbours differ as much
    // across the border as anywhere else.
    let mut change = |y| -> u64 {
        let (a, b) = (row(y), row(y + 1));
        a.iter().zip(b).map(|(a, b)| u64::from(a.abs_diff(b))).sum()
    };
    let (inside, border) = (change(1000), change(1023));
    assert!(
        border < inside * 3 / 2 && inside < border * 3 / 2,
        "{inside} {border}"
    );
}

#[test]
fn pages_are_counted_from_one() {
    let two = pdf(&[
        (A4, "1 0 0 rg 0 0 600 850 re f"),
        (A4, "0 0 1 rg 0 0 600 850 re f"),
    ]);
    let settings = FileSettings::default();
    assert_eq!(print(two.clone(), 1, 20, &settings).at(60, 90), RED);
    assert_eq!(print(two.clone(), 2, 20, &settings).at(60, 90), BLUE);

    let document = open(two);
    assert_eq!((document.kind(), document.pages()), (FileKind::Pdf, 2));
    for number in [0, 3] {
        assert_eq!(
            document.preview(number, &settings, 20).unwrap_err(),
            Error::NoSuchPage(number)
        );
    }
}

#[test]
fn preview_shows_the_whole_sheet() {
    let document = open(pdf(&[(A4, "1 0 0 rg 0 0 600 850 re f")]));
    let settings = with(Scale::Full, Orientation::Auto);
    let sheet = document.preview(1, &settings, 100).unwrap();
    assert_eq!((sheet.width, sheet.height), (828, 1170));
    let at = |x: usize, y: usize| &sheet.data[(y * 828 + x) * 3..][..3];
    // The printer leaves the margins blank even when the page reaches into them.
    assert_eq!((at(11, 500), at(12, 500)), (&WHITE[..], &RED[..]));
    assert_eq!((at(815, 1157), at(816, 1158)), (&RED[..], &WHITE[..]));
}

#[test]
fn grayscale_has_equal_channels_and_clean_paper() {
    let content = "1 0 0 rg 0 0 300 850 re f";
    let settings = FileSettings {
        print: PrintSettings {
            color: ColorMode::Grayscale,
            ..PrintSettings::default()
        },
        ..FileSettings::default()
    };
    let page = print(pdf(&[(A4, content)]), 1, 30, &settings);
    assert_eq!(page.at(20, 100), [76; 3]);
    assert_eq!(page.at(page.width - 20, 100), WHITE);
}

#[test]
fn transparent_images_print_on_white() {
    let image = RgbaImage::from_fn(100, 141, |x, _| {
        Rgba(if x < 50 {
            [255, 0, 0, 128]
        } else {
            [0, 0, 0, 0]
        })
    });
    let page = print(png(image), 1, 30, &FileSettings::default());
    assert_eq!(page.at(20, 100), [255, 127, 127]);
    assert_eq!(page.at(page.width - 20, 100), WHITE);
}

#[test]
fn reduced_images_are_averaged() {
    // One-pixel stripes: dropping pixels would leave them black or white.
    let stripes = RgbImage::from_fn(
        2000,
        2800,
        |x, _| Rgb([if x % 2 == 0 { 0 } else { 255 }; 3]),
    );
    let page = print(png(stripes), 1, 20, &FileSettings::default());
    let middle = page.at(page.width / 2, 100)[0];
    assert!((120..=135).contains(&middle), "{middle}");
}

#[test]
fn photos_follow_their_orientation_tag() {
    // The sensor's image is wide with red on its left; "rotate 90° clockwise to view" makes
    // it tall with red on top.
    let image = RgbImage::from_fn(160, 80, |x, _| Rgb(if x < 80 { RED } else { BLUE }));
    let jpeg = encoded(image, ImageFormat::Jpeg);
    let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut photo = jpeg[..2].to_vec();
    photo.extend_from_slice(exif);
    photo.extend_from_slice(&jpeg[2..]);

    let document = open(photo.clone());
    assert_eq!((document.kind(), document.pages()), (FileKind::Image, 1));
    let page = print(photo, 1, 30, &with(Scale::Fit, Orientation::Portrait));
    let [r, _, b] = page.at(page.width / 2, 40);
    assert!(r > 200 && b < 60);
    let [r, _, b] = page.at(page.width / 2, page.rows.len() - 40);
    assert!(b > 200 && r < 60);
}

#[test]
fn says_why_a_file_does_not_open() {
    let error = |bytes: &[u8]| Document::open(Arc::new(bytes.to_vec())).err().unwrap();
    assert_eq!(
        error(include_bytes!("../fixtures/locked.pdf")),
        Error::Locked
    );
    assert_eq!(error(b"%PDF-1.7\nnot really"), Error::BrokenPdf);
    // A Word file is a ZIP archive.
    assert_eq!(error(b"PK\x03\x04word/document.xml"), Error::UnknownFormat);
    assert_eq!(error(b""), Error::UnknownFormat);
    let half = png(RgbImage::new(50, 50));
    assert!(matches!(error(&half[..60]), Error::BrokenImage(_)));
}
