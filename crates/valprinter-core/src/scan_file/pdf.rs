//! A one-page PDF around a JPEG, as scan apps save a page: the JPEG goes in unchanged
//! (`/DCTDecode`, no re-encoding) and the page has the scanned area's physical size.

use std::io::Write;

use super::jpeg::Frame;
use crate::{Error, Result};

/// PDF for `jpeg`, whose frame is `frame`, scanned at `dpi`.
pub fn from_jpeg(jpeg: &[u8], frame: Frame, dpi: u32) -> Result<Vec<u8>> {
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

    let mut pdf = Writer::default();
    pdf.out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    pdf.object(b"<< /Type /Catalog /Pages 2 0 R >>");
    pdf.object(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    pdf.object(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] \
/Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .as_bytes(),
    );
    pdf.stream(
        &format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {color_space} \
/BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
            frame.width,
            frame.height,
            jpeg.len()
        ),
        jpeg,
    );
    let content = format!("q\n{w:.2} 0 0 {h:.2} 0 0 cm\n/Im0 Do\nQ\n");
    pdf.stream(
        &format!("<< /Length {} >>", content.len()),
        content.as_bytes(),
    );
    pdf.object(b"<< /Producer (ValPrinter) >>");
    Ok(pdf.finish(1, 6))
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    /// Byte offset of each object, numbered from 1.
    offsets: Vec<usize>,
}

impl Writer {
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
    use super::super::jpeg::{self, tests::COLOR};
    use super::*;

    fn pdf() -> Vec<u8> {
        from_jpeg(COLOR, jpeg::frame(COLOR).unwrap(), 300).unwrap()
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
        assert!(from_jpeg(COLOR, frame, 300).is_err());
    }
}
