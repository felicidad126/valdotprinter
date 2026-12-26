//! A PDF around JPEGs, one a page, as scan apps save documents: the JPEGs go in unchanged
//! (`/DCTDecode`, no re-encoding) and every page has the scanned area's physical size.

use std::io::Write;

use super::jpeg::{self, Frame};
use crate::{Error, Result};

/// PDF with a page for each JPEG, given with the resolution it was scanned at.
pub fn from_jpegs(pages: &[(impl AsRef<[u8]>, u32)]) -> Result<Vec<u8>> {
    let mut pdf = Writer::default();
    pdf.out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    pdf.object(b"<< /Type /Catalog /Pages 2 0 R >>");
    // Each page takes three objects, from number 3 on: the page, its picture, its content.
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 3 + 3 * i))
        .collect();
    pdf.object(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.trim_end(),
            pages.len()
        )
        .as_bytes(),
    );
    for (at, (jpeg, dpi)) in pages.iter().enumerate() {
        let jpeg = jpeg.as_ref();
        pdf.page(3 + 3 * at, jpeg, jpeg::frame(jpeg)?, *dpi)?;
    }
    pdf.object(b"<< /Producer (ValPrinter) >>");
    Ok(pdf.finish(1, 3 + 3 * pages.len()))
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    /// Byte offset of each object, numbered from 1.
    offsets: Vec<usize>,
}

impl Writer {
    /// A page as object `number`, filled by `jpeg`.
    fn page(&mut self, number: usize, jpeg: &[u8], frame: Frame, dpi: u32) -> Result<()> {
        let color_space = match frame.components {
            1 => "/DeviceGray",
            3 => "/DeviceRGB",
            n => {
                return Err(Error::InvalidRaster(format!(
                    "JPEG hasil scan punya {n} komponen warna"
                )));
            }
        };
        if dpi == 0 {
            return Err(Error::InvalidRaster("resolusi scan 0 dpi".into()));
        }
        // Page size in points (1/72 inch).
        let points = |px: u16| f64::from(px) * 72.0 / f64::from(dpi);
        let (w, h) = (points(frame.width), points(frame.height));
        let (picture, content) = (number + 1, number + 2);
        self.object(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] \
/Resources << /XObject << /Im0 {picture} 0 R >> >> /Contents {content} 0 R >>"
            )
            .as_bytes(),
        );
        self.stream(
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {color_space} \
/BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
                frame.width,
                frame.height,
                jpeg.len()
            ),
            jpeg,
        );
        let draw = format!("q\n{w:.2} 0 0 {h:.2} 0 0 cm\n/Im0 Do\nQ\n");
        self.stream(&format!("<< /Length {} >>", draw.len()), draw.as_bytes());
        Ok(())
    }

    fn object(&mut self, body: &[u8]) {
        self.begin();
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn stream(&mut self, dict: &str, data: &[u8]) {
        self.begin();
        self.out.extend_from_slice(dict.as_bytes());
        self.out.extend_from_slice(b"\nstream\n");
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    fn begin(&mut self) {
        self.offsets.push(self.out.len());
        let _ = writeln!(self.out, "{} 0 obj", self.offsets.len());
    }

    /// Cross-reference table and trailer. Each xref entry is exactly 20 bytes.
    fn finish(mut self, root: usize, info: usize) -> Vec<u8> {
        let xref = self.out.len();
        let count = self.offsets.len() + 1;
        let _ = write!(self.out, "xref\n0 {count}\n0000000000 65535 f \n");
        for offset in &self.offsets {
            let _ = writeln!(self.out, "{offset:010} 00000 n ");
        }
        let _ = write!(
            self.out,
            "trailer\n<< /Size {count} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        );
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::super::jpeg::tests::{COLOR, GRAY};
    use super::*;

    fn pdf() -> Vec<u8> {
        from_jpegs(&[(COLOR, 300)]).unwrap()
    }

    #[test]
    fn page_is_the_scanned_size() {
        let pdf = String::from_utf8_lossy(&pdf()).into_owned();
        // 64 × 48 px at 300 dpi is 15.36 × 11.52 pt.
        assert!(pdf.contains("/MediaBox [0 0 15.36 11.52]"));
        assert!(pdf.contains("/Width 64 /Height 48 /ColorSpace /DeviceRGB"));
        assert!(pdf.ends_with("%%EOF\n"));
    }

    #[test]
    fn jpeg_goes_in_unchanged() {
        let pdf = pdf();
        let start = pdf
            .windows(COLOR.len())
            .position(|w| w == COLOR)
            .expect("JPEG bytes in the PDF");
        assert!(pdf[..start].ends_with(b"stream\n"));
    }

    #[test]
    fn every_page_has_its_own_size_and_picture() {
        let pdf = from_jpegs(&[(COLOR, 300), (GRAY, 150), (COLOR, 75)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Kids [3 0 R 6 0 R 9 0 R] /Count 3"));
        for size in ["15.36 11.52", "30.72 23.04", "61.44 46.08"] {
            assert!(text.contains(&format!("/MediaBox [0 0 {size}]")), "{size}");
        }
        assert!(text.contains("/Im0 7 0 R >> >> /Contents 8 0 R"));
        assert_eq!(text.matches("/ColorSpace /DeviceGray").count(), 1);
        assert!(text.contains("/Size 13 /Root 1 0 R /Info 12 0 R"));
    }

    #[test]
    fn xref_points_at_every_object() {
        let pdf = pdf();
        let text = String::from_utf8_lossy(&pdf);
        let xref: usize = text
            .rsplit("startxref\n")
            .next()
            .and_then(|t| t.lines().next())
            .unwrap()
            .parse()
            .unwrap();
        assert!(pdf[xref..].starts_with(b"xref\n0 7\n"));
        let entries = &pdf[xref + 9..];
        for n in 1..=6 {
            let entry = &entries[n * 20..(n + 1) * 20];
            let offset: usize = std::str::from_utf8(&entry[..10]).unwrap().parse().unwrap();
            assert!(
                pdf[offset..].starts_with(format!("{n} 0 obj\n").as_bytes()),
                "object {n}"
            );
        }
    }

    #[test]
    fn rejects_cmyk() {
        let frame = Frame {
            width: 1,
            height: 1,
            components: 4,
        };
        assert!(Writer::default().page(3, COLOR, frame, 300).is_err());
    }
}
