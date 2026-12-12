//! Platform-independent job building: pages in, printer bytes out.

use valprinter_core::job::PrintSettings;
use valprinter_core::pcl3gui::Encoder;
use valprinter_core::testpage;

/// A job ready for the printer.
pub struct Job {
    pub data: Vec<u8>,
    pub pages: u32,
}

/// The test page, once per copy. Rows are drawn one at a time, so even at 600 dpi only the
/// compressed job is held in memory (about 50 KB a page).
pub fn test_page(settings: &PrintSettings) -> Result<Job, String> {
    let mut encoder =
        Encoder::new(settings.clone(), "ValPrinter - halaman uji").map_err(|e| e.to_string())?;
    let layout = *encoder.layout();
    let mut data = Vec::new();
    let mut row = vec![0u8; layout.row_bytes()];

    encoder.start_job(&mut data);
    for _ in 0..settings.copies {
        let mut page = encoder.begin_page(&mut data);
        for y in 0..layout.height {
            testpage::render_row(&layout, y, &mut row);
            page.push_row(&row, &mut data).map_err(|e| e.to_string())?;
        }
        encoder
            .finish_page(page, &mut data)
            .map_err(|e| e.to_string())?;
    }
    encoder.end_job(&mut data);

    Ok(Job {
        data,
        pages: encoder.pages(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use valprinter_core::job::PrintQuality;

    #[test]
    fn test_page_job_is_framed() {
        let settings = PrintSettings {
            quality: PrintQuality::Draft,
            copies: 2,
            ..PrintSettings::default()
        };
        let job = test_page(&settings).unwrap();
        assert_eq!(job.pages, 2);
        assert!(job.data.starts_with(b"\x1bE\x1b%-12345X@PJL"));
        assert!(job.data.ends_with(b"\x1b*rC\x0c\x1bE\x1b%-12345X"));
        let form_feeds = job.data.windows(5).filter(|w| w == b"\x1b*rC\x0c").count();
        assert_eq!(form_feeds, 2);
    }
}
