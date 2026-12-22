//! Where a page of the file lands on the printable area.

use valprinter_core::job::{FileSettings, Orientation, Scale};
use valprinter_core::pcl3gui::PageLayout;

/// Maps the page, in its own units with y going down, to pixels of the printable area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// A quarter turn counterclockwise: the page's right edge ends up at the top.
    pub turned: bool,
    /// Pixels per page unit.
    pub scale: f64,
    /// Where the (turned) page's top-left corner goes.
    pub x: f64,
    pub y: f64,
}

impl Placement {
    /// `units_per_inch` is how the page measures itself, or `None` if it has no real size.
    pub fn new(
        (width, height): (f64, f64),
        units_per_inch: Option<u32>,
        layout: &PageLayout,
        settings: &FileSettings,
    ) -> Self {
        let (area_w, area_h) = (f64::from(layout.width), f64::from(layout.height));
        let turned = match settings.orientation {
            Orientation::Auto => (width > height) != (area_w > area_h) && width != height,
            Orientation::Portrait => false,
            Orientation::Landscape => true,
        };
        let (w, h) = if turned {
            (height, width)
        } else {
            (width, height)
        };
        let fit = (area_w / w).min(area_h / h);
        let full = units_per_inch.map_or(fit, |units| f64::from(layout.dpi) / f64::from(units));
        let scale = match settings.scale {
            Scale::Fit => fit,
            Scale::Full => full,
            Scale::ThreeQuarters => full * 0.75,
            Scale::Half => full * 0.5,
        };
        // The margins are the same on every side, so the middle of the printable area is the
        // middle of the sheet.
        Self {
            turned,
            scale,
            x: (area_w - w * scale) / 2.0,
            y: (area_h - h * scale) / 2.0,
        }
    }
}
