//! Copy is scan, then print. The 2335's firmware does not expose its copy function to a
//! host, so the app chains the two jobs itself.

use crate::job::{CopySettings, PrintQuality, PrintSettings, ScanFormat, ScanSettings};

/// Splits a copy request into the scan and the print that carry it out.
pub fn plan(copy: &CopySettings) -> (ScanSettings, PrintSettings) {
    let scan = ScanSettings {
        // 300 dpi is the flatbed's detail for a copy; draft halves it to scan faster. The
        // print side scales the scan to its own resolution.
        dpi: match copy.quality {
            PrintQuality::Draft => 150,
            PrintQuality::Normal | PrintQuality::Best => 300,
        },
        color: copy.color,
        // Raw-ish pages go straight back to the printer; no PDF wrapping needed.
        format: ScanFormat::Png,
        media: copy.media,
    };
    let print = PrintSettings {
        media: copy.media,
        color: copy.color,
        quality: copy.quality,
        copies: copy.copies.max(1),
        ..PrintSettings::default()
    };
    (scan, print)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::ColorMode;
    use crate::media::MediaSize;

    #[test]
    fn copy_keeps_media_and_colour() {
        let copy = CopySettings {
            copies: 2,
            color: ColorMode::Grayscale,
            media: MediaSize::F4,
            quality: PrintQuality::Best,
        };
        let (scan, print) = plan(&copy);
        assert_eq!(scan.media, MediaSize::F4);
        assert_eq!(scan.dpi, 300);
        assert_eq!(print.color, ColorMode::Grayscale);
        assert_eq!(print.copies, 2);
    }

    #[test]
    fn zero_copies_becomes_one() {
        let (_, print) = plan(&CopySettings::default());
        assert_eq!(print.copies, 1);
    }
}
