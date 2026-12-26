//! Paper sizes and their pixel dimensions at a given resolution.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaSize {
    #[default]
    A4,
    Letter,
    /// Folio, 215 × 330 mm, common in Indonesian offices.
    F4,
    Legal,
    /// 4 × 6 in photo paper, sold as 4R.
    #[serde(rename = "photo_4r")]
    Photo4R,
    /// An ID card on the glass. Only for scanning; no printer paper has this size.
    Card,
}

impl MediaSize {
    pub const ALL: [MediaSize; 5] = [Self::A4, Self::F4, Self::Letter, Self::Legal, Self::Photo4R];
    /// What can lie on the scanner's glass.
    pub const SCANS: [MediaSize; 6] = [
        Self::A4,
        Self::F4,
        Self::Letter,
        Self::Legal,
        Self::Photo4R,
        Self::Card,
    ];
    /// What fits an office copier's job: everything but photo paper.
    pub const DOCUMENTS: [MediaSize; 4] = [Self::A4, Self::F4, Self::Letter, Self::Legal];

    /// Size in tenths of a millimetre (width, height), portrait.
    pub const fn tenth_mm(self) -> (u32, u32) {
        match self {
            Self::A4 => (2100, 2970),
            Self::Letter => (2159, 2794),
            Self::F4 => (2150, 3300),
            Self::Legal => (2159, 3556),
            Self::Photo4R => (1016, 1524),
            // 54 × 85.6 mm, and some room for a card that does not lie exactly in the corner.
            // Like every document it lies with its long side along the front of the glass, so
            // the scanner sees it on its side: see `PageEdit::for_scan`.
            Self::Card => (580, 900),
        }
    }

    /// Size in pixels at `dpi`, rounded to the nearest pixel.
    pub fn pixels(self, dpi: u32) -> (u32, u32) {
        let (w, h) = self.tenth_mm();
        (to_pixels(w, dpi), to_pixels(h, dpi))
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "Letter",
            Self::F4 => "F4",
            Self::Legal => "Legal",
            Self::Photo4R => "Foto 4R",
            Self::Card => "Kartu ID",
        }
    }
}

/// One inch is 254 tenths of a millimetre.
fn to_pixels(tenth_mm: u32, dpi: u32) -> u32 {
    (tenth_mm * dpi + 127) / 254
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_at_300_dpi() {
        assert_eq!(MediaSize::A4.pixels(300), (2480, 3508));
    }

    #[test]
    fn letter_at_600_dpi() {
        assert_eq!(MediaSize::Letter.pixels(600), (5100, 6600));
    }

    #[test]
    fn f4_at_300_dpi() {
        assert_eq!(MediaSize::F4.pixels(300), (2539, 3898));
    }
}
