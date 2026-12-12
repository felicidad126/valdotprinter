//! LEDM scan client for the DeskJet 2300 series.
//!
//! LEDM is HTTP/1.1 spoken over the printer's HP vendor USB interface (`ff/cc/00`). Requests
//! and responses follow HPLIP's `scan/sane/bb_ledm.c` (MIT, © Hewlett-Packard), including
//! its header quirks, so the first port behaves like a driver known to work. This module only
//! builds and parses bytes; `valprinter-usb` moves them.
//!
//! Flow: `POST /Scan/Jobs` with [`ScanJobRequest::to_xml`] → read `Location:` → poll that job
//! until a page is `ReadyToUpload` → `GET` its `<BinaryURL>` for JPEG data.

use crate::job::{ColorMode, ScanSettings};

pub const SCAN_NAMESPACE: &str = "http://www.hp.com/schemas/imaging/con/cnx/scan/2008/08/19";

pub mod path {
    pub const SCAN_CAPS: &str = "/Scan/ScanCaps";
    pub const SCAN_STATUS: &str = "/Scan/Status";
    pub const SCAN_JOBS: &str = "/Scan/Jobs";
}

/// Positions and sizes in LEDM are in 1/300 inch.
pub const UNITS_PER_INCH: u32 = 300;

/// Flatbed size in 1/300 inch (216 × 297 mm). The real limits come from `/Scan/ScanCaps`.
pub const PLATEN_MAX: (u32, u32) = (2551, 3508);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanJobRequest {
    pub resolution: u32,
    pub x_start: u32,
    pub y_start: u32,
    pub width: u32,
    pub height: u32,
    pub color: ColorMode,
    /// LEDM tone-map contrast. hplip passes the SANE contrast option through unchanged.
    pub contrast: u32,
}

impl ScanJobRequest {
    /// Whole page of the chosen media, clipped to the flatbed.
    pub fn from_settings(settings: &ScanSettings) -> Self {
        let (w, h) = settings.media.pixels(UNITS_PER_INCH);
        Self {
            resolution: settings.dpi,
            x_start: 0,
            y_start: 0,
            width: w.min(PLATEN_MAX.0),
            height: h.min(PLATEN_MAX.1),
            color: settings.color,
            contrast: 1000,
        }
    }

    /// Body for `POST /Scan/Jobs`, as `CREATE_SCAN_JOB_REQUEST` in bb_ledm.c (flatbed only;
    /// the 2335 has no document feeder).
    pub fn to_xml(&self) -> String {
        let color_space = match self.color {
            ColorMode::Color => "Color",
            ColorMode::Grayscale => "Gray",
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<ScanSettings xmlns=\"{SCAN_NAMESPACE}\">\
<XResolution>{res}</XResolution>\
<YResolution>{res}</YResolution>\
<XStart>{xs}</XStart>\
<Width>{w}</Width>\
<YStart>{ys}</YStart>\
<Height>{h}</Height>\
<Format>Jpeg</Format>\
<CompressionQFactor>15</CompressionQFactor>\
<ColorSpace>{color_space}</ColorSpace>\
<BitDepth>8</BitDepth>\
<InputSource>Platen</InputSource>\
<InputSourceType>Platen</InputSourceType>\
<GrayRendering>NTSC</GrayRendering>\
<ToneMap>\
<Gamma>0</Gamma>\
<Brightness>1000</Brightness>\
<Contrast>{contrast}</Contrast>\
<Highlite>0</Highlite>\
<Shadow>0</Shadow></ToneMap>\
<ContentType>Photo</ContentType></ScanSettings>",
            res = self.resolution,
            xs = self.x_start,
            w = self.width,
            ys = self.y_start,
            h = self.height,
            contrast = self.contrast,
        )
    }
}

/// `GET` request with the header set bb_ledm.c sends, including its trailing `0` line.
pub fn get_request(path: &str) -> Vec<u8> {
    format!(
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: hplip\r\nAccept: text/xml\r\n\
Accept-Language: en-us,en\r\nAccept-Charset:utf-8\r\nKeep-Alive: 20\r\n\
Proxy-Connection: keep-alive\r\nCookie: AccessCounter=new\r\n0\r\n\r\n"
    )
    .into_bytes()
}

/// `POST /Scan/Jobs` request: headers as `POST_HEADER` in bb_ledm.c, then the XML body.
pub fn create_job_request(job: &ScanJobRequest) -> Vec<u8> {
    let body = job.to_xml();
    let mut out = format!(
        "POST {} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: hplip\r\n\
Accept: text/plain, */*\r\nAccept-Language: en-us,en\r\n\
Accept-Charset: ISO-8859-1,utf-8\r\nKeep-Alive: 1000\r\nProxy-Connection: keep-alive\r\n\
Content-Type: */*; charset=UTF-8\r\nX-Requested-With: XMLHttpRequest\r\n\
Content-Length: {}\r\nCookie: AccessCounter=new\r\n\
Pragma: no-cache\r\nCache-Control: no-cache\r\n\r\n",
        path::SCAN_JOBS,
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScannerState {
    Idle,
    BusyWithScanJob,
    Other,
}

/// Reads `<ScannerState>` from a `/Scan/Status` response.
pub fn scanner_state(xml: &str) -> ScannerState {
    match element(xml, "ScannerState") {
        Some("Idle") => ScannerState::Idle,
        Some("BusyWithScanJob") => ScannerState::BusyWithScanJob,
        _ => ScannerState::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageState {
    ReadyToUpload,
    CanceledByDevice,
    CanceledByClient,
    Other,
}

/// Reads `<PageState>` from a job status response.
pub fn page_state(xml: &str) -> PageState {
    match element(xml, "PageState") {
        Some("ReadyToUpload") => PageState::ReadyToUpload,
        Some("CanceledByDevice") => PageState::CanceledByDevice,
        Some("CanceledByClient") => PageState::CanceledByClient,
        _ => PageState::Other,
    }
}

/// Job URL from the `Location:` header of the `POST /Scan/Jobs` response, as a path.
pub fn job_location(headers: &str) -> Option<&str> {
    let line = headers.lines().find(|l| {
        l.get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("location:"))
    })?;
    let value = line[9..].trim();
    // The printer answers with an absolute URL; keep only the path.
    match value.find("://") {
        Some(scheme_end) => {
            let rest = &value[scheme_end + 3..];
            rest.find('/').map(|i| &rest[i..])
        }
        None => Some(value),
    }
}

/// `<BinaryURL>` of the page that is ready to upload.
pub fn binary_url(xml: &str) -> Option<&str> {
    element(xml, "BinaryURL")
}

/// Text of the first `<name>…</name>`, ignoring namespace prefixes on the tag.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut search = xml;
    while let Some(open) = search.find('<') {
        let after = &search[open + 1..];
        let tag_end = after.find('>')?;
        let tag = &after[..tag_end];
        let local = tag.rsplit(':').next().unwrap_or(tag);
        if local == name {
            let content = &after[tag_end + 1..];
            let close = content.find("</")?;
            return Some(content[..close].trim());
        }
        search = &after[tag_end + 1..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaSize;

    #[test]
    fn a4_scan_job_fits_platen() {
        let job = ScanJobRequest::from_settings(&ScanSettings::default());
        assert_eq!((job.width, job.height), (2480, 3508));
        let tall = ScanJobRequest::from_settings(&ScanSettings {
            media: MediaSize::F4,
            ..Default::default()
        });
        assert_eq!(tall.height, PLATEN_MAX.1);
    }

    #[test]
    fn scan_xml_has_fields_in_bb_ledm_order() {
        let xml = ScanJobRequest::from_settings(&ScanSettings {
            color: ColorMode::Grayscale,
            ..Default::default()
        })
        .to_xml();
        let order = [
            "<XResolution>300",
            "<Width>2480",
            "<Format>Jpeg",
            "<ColorSpace>Gray",
        ];
        let mut last = 0;
        for needle in order {
            let at = xml
                .find(needle)
                .unwrap_or_else(|| panic!("missing {needle}"));
            assert!(at > last, "{needle} out of order");
            last = at;
        }
    }

    #[test]
    fn post_request_has_matching_content_length() {
        let job = ScanJobRequest::from_settings(&ScanSettings::default());
        let req = String::from_utf8(create_job_request(&job)).unwrap();
        let (head, body) = req.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /Scan/Jobs HTTP/1.1\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", body.len())));
    }

    #[test]
    fn get_request_keeps_hplip_trailer() {
        let req = get_request(path::SCAN_STATUS);
        assert!(req.starts_with(b"GET /Scan/Status HTTP/1.1\r\n"));
        assert!(req.ends_with(b"\r\n0\r\n\r\n"));
    }

    #[test]
    fn parses_status_and_pages() {
        let status = "<ScanStatus><ScannerState>Idle</ScannerState></ScanStatus>";
        assert_eq!(scanner_state(status), ScannerState::Idle);
        let job = "<j:Job><ScanJob><PreScanPage><PageState>ReadyToUpload</PageState>\
<BinaryURL>/Scan/Jobs/2/Pages/1</BinaryURL></PreScanPage></ScanJob></j:Job>";
        assert_eq!(page_state(job), PageState::ReadyToUpload);
        assert_eq!(binary_url(job), Some("/Scan/Jobs/2/Pages/1"));
        assert_eq!(page_state("<x/>"), PageState::Other);
    }

    #[test]
    fn location_becomes_a_path() {
        let headers = "HTTP/1.1 201 Created\r\nLocation: http://localhost/Jobs/JobList/2\r\n";
        assert_eq!(job_location(headers), Some("/Jobs/JobList/2"));
        assert_eq!(
            job_location("location: /Jobs/JobList/3"),
            Some("/Jobs/JobList/3")
        );
        assert_eq!(job_location("HTTP/1.1 500\r\n"), None);
    }
}
