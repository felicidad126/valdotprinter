//! LEDM scan client for the DeskJet 2300 series.
//!
//! LEDM is HTTP/1.1 spoken over the printer's HP vendor USB interface (`ff/cc/00`). Requests
//! and responses follow HPLIP's `scan/sane/bb_ledm.c` and `http.c` (MIT, © Hewlett-Packard),
//! including their header quirks, so the first port behaves like a driver known to work with
//! this model (`scan-type=7` in HPLIP's `models.dat`). This module builds and parses bytes;
//! [`client`] runs a scan over any [`client::Link`], and `valprinter-usb` provides the USB one.
//!
//! Flow: `GET /Scan/ScanCaps` → `GET /Scan/Status` (must be idle) → `POST /Scan/Jobs` with
//! [`ScanJobRequest::to_xml`] → read `Location:` → poll that job until its page is
//! `ReadyToUpload` → `GET` the page's `<BinaryURL>` for JPEG data.

pub mod client;
pub mod http;

use crate::job::{ColorMode, ScanSettings};

pub const SCAN_NAMESPACE: &str = "http://www.hp.com/schemas/imaging/con/cnx/scan/2008/08/19";

pub mod path {
    pub const SCAN_CAPS: &str = "/Scan/ScanCaps";
    pub const SCAN_STATUS: &str = "/Scan/Status";
    pub const SCAN_JOBS: &str = "/Scan/Jobs";
}

/// What hplip puts in `Host:` for a printer on USB.
const HOST: &str = "HPLIP";

/// Positions and sizes in LEDM are in 1/300 inch.
pub const UNITS_PER_INCH: u32 = 300;

/// Flatbed size in 1/300 inch (216 × 297 mm), used when `/Scan/ScanCaps` does not say.
pub const PLATEN_MAX: (u32, u32) = (2551, 3508);

/// hplip sends this after the `POST` body (counted in `Content-Length`) and after every
/// `GET` header block.
pub const ZERO_FOOTER: &[u8] = b"\r\n0\r\n\r\n";

/// What the scanner reports in `/Scan/ScanCaps` that a scan request depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanCaps {
    /// Largest platen area in 1/300 inch.
    pub max_size: (u32, u32),
    /// Platen resolutions in dpi, ascending. Empty if the scanner did not list any.
    pub resolutions: Vec<u32>,
}

impl Default for ScanCaps {
    fn default() -> Self {
        Self {
            max_size: PLATEN_MAX,
            resolutions: Vec::new(),
        }
    }
}

impl ScanCaps {
    /// Reads the platen section of a `/Scan/ScanCaps` document. Anything missing keeps its
    /// default, so an unexpected document still allows a scan within [`PLATEN_MAX`].
    pub fn parse(xml: &str) -> Self {
        let mut caps = Self::default();
        let Some(platen) = section(xml, "Platen") else {
            return caps;
        };
        let number = |name| element(platen, name).and_then(|v| v.parse::<u32>().ok());
        if let (Some(w), Some(h)) = (number("MaxWidth"), number("MaxHeight"))
            && w > 0
            && h > 0
        {
            caps.max_size = (w, h);
        }
        if let Some(list) = section(platen, "SupportedResolutions") {
            caps.resolutions = elements(list, "XResolution")
                .filter_map(|v| v.parse().ok())
                .filter(|&dpi| dpi > 0)
                .collect();
            caps.resolutions.sort_unstable();
            caps.resolutions.dedup();
        }
        caps
    }

    /// The scanner's resolution closest to `dpi`, preferring the finer one on a tie so a
    /// scan never comes out coarser than asked for when it can be avoided.
    pub fn resolution_for(&self, dpi: u32) -> u32 {
        self.resolutions
            .iter()
            .copied()
            .min_by_key(|&r| (r.abs_diff(dpi), std::cmp::Reverse(r)))
            .unwrap_or(dpi)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanJobRequest {
    pub resolution: u32,
    pub x_start: u32,
    pub y_start: u32,
    pub width: u32,
    pub height: u32,
    pub color: ColorMode,
    /// LEDM tone-map brightness and contrast; hplip's defaults are 1000 (range 0–2000).
    pub brightness: u32,
    pub contrast: u32,
}

impl ScanJobRequest {
    /// The chosen paper from the platen's origin corner, clipped to the platen, at the
    /// scanner's resolution nearest to the one asked for.
    pub fn new(settings: &ScanSettings, caps: &ScanCaps) -> Self {
        let (w, h) = settings.media.pixels(UNITS_PER_INCH);
        Self {
            resolution: caps.resolution_for(settings.dpi),
            x_start: 0,
            y_start: 0,
            width: w.min(caps.max_size.0),
            height: h.min(caps.max_size.1),
            color: settings.color,
            brightness: 1000,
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
<Brightness>{brightness}</Brightness>\
<Contrast>{contrast}</Contrast>\
<Highlite>0</Highlite>\
<Shadow>0</Shadow></ToneMap>\
<ContentType>Photo</ContentType></ScanSettings>",
            res = self.resolution,
            xs = self.x_start,
            w = self.width,
            ys = self.y_start,
            h = self.height,
            brightness = self.brightness,
            contrast = self.contrast,
        )
    }
}

/// `GET` for `/Scan/ScanCaps` and `/Scan/Status`, as `GET_SCANNER_ELEMENTS` and
/// `GET_SCANNER_STATUS` in bb_ledm.c, including their trailing `0` line.
pub fn get_request(path: &str) -> Vec<u8> {
    format!(
        "GET {path} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: hplip\r\nAccept: text/xml\r\n\
Accept-Language: en-us,en\r\nAccept-Charset:utf-8\r\nKeep-Alive: 20\r\n\
Proxy-Connection: keep-alive\r\nCookie: AccessCounter=new\r\n0\r\n\r\n"
    )
    .into_bytes()
}

/// `GET` for a job or its page data, as `GET_SCAN_JOB_URL` in bb_ledm.c.
pub fn job_get_request(path: &str) -> Vec<u8> {
    format!(
        "GET {path} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: hplip\r\nAccept: text/plain\r\n\
Accept-Language: en-us,en\r\nAccept-Charset:utf-8\r\nX-Requested-With: XMLHttpRequest\r\n\
Keep-Alive: 300\r\nProxy-Connection: keep-alive\r\nCookie: AccessCounter=new\r\n0\r\n\r\n"
    )
    .into_bytes()
}

/// Header for `POST /Scan/Jobs`, as `POST_HEADER` in bb_ledm.c. hplip counts the
/// [`ZERO_FOOTER`] it sends after the XML in `content_length`.
pub fn post_header(content_length: usize) -> Vec<u8> {
    format!(
        "POST {} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: hplip\r\n\
Accept: text/plain, */*\r\nAccept-Language: en-us,en\r\n\
Accept-Charset: ISO-8859-1,utf-8\r\nKeep-Alive: 1000\r\nProxy-Connection: keep-alive\r\n\
Content-Type: */*; charset=UTF-8\r\nX-Requested-With: XMLHttpRequest\r\n\
Content-Length: {content_length}\r\nCookie: AccessCounter=new\r\n\
Pragma: no-cache\r\nCache-Control: no-cache\r\n\r\n",
        path::SCAN_JOBS,
    )
    .into_bytes()
}

/// Body of the `PUT` that cancels a job, as `CANCEL_JOB_DATA` in bb_ledm.c.
pub const CANCEL_JOB_BODY: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<j:Job xmlns:j=\"http://www.hp.com/schemas/imaging/con/ledm/jobs/2009/04/30\" \
xmlns:dd=\"http://www.hp.com/schemas/imaging/con/dictionaries/1.0/\" \
xmlns:fax=\"http://www.hp.com/schemas/imaging/con/fax/2008/06/13\" \
xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
xsi:schemaLocation=\"http://www.hp.com/schemas/imaging/con/ledm/jobs/2009/04/30 ../schemas/Jobs.xsd\">\
<j:JobState>Canceled</j:JobState></j:Job>";

/// Header of the `PUT` that cancels the job at `path`, as `CANCEL_JOB_REQUEST`.
pub fn cancel_header(path: &str) -> Vec<u8> {
    format!(
        "PUT {path} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: hplip\r\n\
Accept: text/plain\r\nAccept-Language: en-us,en\r\nAccept-Charset:utf-8\r\nKeep-Alive: 10\r\n\
Content-Type: text/xml\r\nProxy-Connection: Keep-alive\r\nX-Requested-With: XMLHttpRequest\r\n\
Referer: localhost\r\nContent-Length: {}\r\nCookie: AccessCounter=new\r\n\r\n",
        CANCEL_JOB_BODY.len()
    )
    .into_bytes()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Processing,
    Canceled,
    Completed,
    Other,
}

/// Reads `<JobState>` from a job status response.
pub fn job_state(xml: &str) -> JobState {
    match element(xml, "JobState") {
        Some("Processing") => JobState::Processing,
        Some("Canceled") => JobState::Canceled,
        Some("Completed") => JobState::Completed,
        _ => JobState::Other,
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

/// `<ScannerState>` from a `/Scan/Status` response; `Idle` means a job can start.
pub fn scanner_state(xml: &str) -> Option<&str> {
    element(xml, "ScannerState")
}

/// Whether a job status lists the page being scanned. hplip takes its absence on a new
/// scan to mean there is nothing to scan.
pub fn has_prescan_page(xml: &str) -> bool {
    section(xml, "PreScanPage").is_some()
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
        None => Some(value).filter(|v| !v.is_empty()),
    }
}

/// `<BinaryURL>` of the page that is ready to upload.
pub fn binary_url(xml: &str) -> Option<&str> {
    element(xml, "BinaryURL").filter(|v| !v.is_empty())
}

/// Text of the first `<name>…</name>`, ignoring namespace prefixes on the tag.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    elements(xml, name).next()
}

/// Text of every `<name>…</name>` in order.
fn elements<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let mut rest = xml;
    std::iter::from_fn(move || {
        let (_, content) = open_tag(rest, name)?;
        let close = content.find("</")?;
        rest = &content[close..];
        Some(content[..close].trim())
    })
}

/// Everything between `<name>` and its `</name>` (or `</prefix:name>`).
fn section<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (prefix, content) = open_tag(xml, name)?;
    let close = match prefix {
        "" => format!("</{name}>"),
        p => format!("</{p}:{name}>"),
    };
    content.find(&close).map(|end| &content[..end])
}

/// Finds the first opening tag whose local name is `name` (attributes allowed) and returns
/// its namespace prefix and the text after it.
fn open_tag<'a>(xml: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let mut search = xml;
    while let Some(open) = search.find('<') {
        let after = &search[open + 1..];
        let tag_end = after.find('>')?;
        let tag = &after[..tag_end];
        let qname = tag.split_whitespace().next().unwrap_or("");
        let (prefix, local) = qname.rsplit_once(':').unwrap_or(("", qname));
        if local == name && !tag.ends_with('/') {
            return Some((prefix, &after[tag_end + 1..]));
        }
        search = &after[tag_end + 1..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaSize;

    /// Platen part of a ScanCaps document in the order hplip's positional parser expects.
    pub(crate) const SCAN_CAPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<ScanCaps xmlns=\"http://www.hp.com/schemas/imaging/con/cnx/scan/2008/08/19\">\
<ColorEntries><ColorEntry><ColorType>K1</ColorType></ColorEntry>\
<ColorEntry><ColorType>Gray8</ColorType></ColorEntry>\
<ColorEntry><ColorType>Color8</ColorType></ColorEntry></ColorEntries>\
<Platen><InputSourceCaps><MinWidth>8</MinWidth><MinHeight>8</MinHeight>\
<MaxWidth>2550</MaxWidth><MaxHeight>3507</MaxHeight>\
<RiskyLeftMargin>0</RiskyLeftMargin><RiskyRightMargin>0</RiskyRightMargin>\
<RiskyTopMargin>0</RiskyTopMargin><RiskyBottomMargin>0</RiskyBottomMargin>\
<MinResolution>75</MinResolution><MaxOpticalXResolution>1200</MaxOpticalXResolution>\
<MaxOpticalYResolution>1200</MaxOpticalYResolution>\
<SupportedResolutions>\
<Resolution><XResolution>75</XResolution><YResolution>75</YResolution></Resolution>\
<Resolution><XResolution>100</XResolution><YResolution>100</YResolution></Resolution>\
<Resolution><XResolution>200</XResolution><YResolution>200</YResolution></Resolution>\
<Resolution><XResolution>300</XResolution><YResolution>300</YResolution></Resolution>\
<Resolution><XResolution>600</XResolution><YResolution>600</YResolution></Resolution>\
<Resolution><XResolution>1200</XResolution><YResolution>1200</YResolution></Resolution>\
</SupportedResolutions></InputSourceCaps></Platen></ScanCaps>";

    #[test]
    fn reads_platen_caps() {
        let caps = ScanCaps::parse(SCAN_CAPS);
        assert_eq!(caps.max_size, (2550, 3507));
        assert_eq!(caps.resolutions, vec![75, 100, 200, 300, 600, 1200]);
        assert_eq!(caps.resolution_for(300), 300);
        // 150 is half-way between 100 and 200: take the finer one.
        assert_eq!(caps.resolution_for(150), 200);
        assert_eq!(caps.resolution_for(5000), 1200);
    }

    #[test]
    fn missing_caps_fall_back() {
        let caps = ScanCaps::parse("<ScanCaps><Adf/></ScanCaps>");
        assert_eq!(caps, ScanCaps::default());
        assert_eq!(caps.resolution_for(150), 150);
    }

    #[test]
    fn job_fits_the_platen() {
        let caps = ScanCaps::parse(SCAN_CAPS);
        let job = ScanJobRequest::new(&ScanSettings::default(), &caps);
        assert_eq!((job.width, job.height), (2480, 3507));
        let tall = ScanJobRequest::new(
            &ScanSettings {
                media: MediaSize::F4,
                dpi: 150,
                ..Default::default()
            },
            &caps,
        );
        assert_eq!((tall.height, tall.resolution), (3507, 200));
        let fallback = ScanJobRequest::new(&ScanSettings::default(), &ScanCaps::default());
        assert_eq!(fallback.height, PLATEN_MAX.1);
    }

    #[test]
    fn scan_xml_has_fields_in_bb_ledm_order() {
        let xml = ScanJobRequest::new(
            &ScanSettings {
                color: ColorMode::Grayscale,
                ..Default::default()
            },
            &ScanCaps::default(),
        )
        .to_xml();
        let order = [
            "<XResolution>300",
            "<Width>2480",
            "<Format>Jpeg",
            "<ColorSpace>Gray",
            "<InputSourceType>Platen</InputSourceType><GrayRendering>",
            "<Brightness>1000",
            "<Contrast>1000",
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
    fn requests_match_hplip_headers() {
        let post = String::from_utf8(post_header(1234)).unwrap();
        assert!(post.starts_with("POST /Scan/Jobs HTTP/1.1\r\nHost: HPLIP\r\n"));
        assert!(post.contains("\r\nContent-Length: 1234\r\n"));
        assert!(post.ends_with("Cache-Control: no-cache\r\n\r\n"));

        let get = get_request(path::SCAN_STATUS);
        assert!(get.starts_with(b"GET /Scan/Status HTTP/1.1\r\nHost: HPLIP\r\n"));
        assert!(get.ends_with(b"Cookie: AccessCounter=new\r\n0\r\n\r\n"));

        let job = String::from_utf8(job_get_request("/Jobs/JobList/2")).unwrap();
        assert!(job.contains("Accept: text/plain\r\n"));
        assert!(job.contains("Keep-Alive: 300\r\n"));
        assert!(job.ends_with("\r\n0\r\n\r\n"));

        let cancel = String::from_utf8(cancel_header("/Jobs/JobList/2")).unwrap();
        assert!(cancel.starts_with("PUT /Jobs/JobList/2 HTTP/1.1\r\n"));
        assert!(cancel.contains(&format!("Content-Length: {}\r\n", CANCEL_JOB_BODY.len())));
    }

    #[test]
    fn parses_status_and_pages() {
        let status = "<ScanStatus><ScannerState>Idle</ScannerState></ScanStatus>";
        assert_eq!(scanner_state(status), Some("Idle"));
        let job = "<j:Job><j:JobState>Processing</j:JobState><ScanJob><PreScanPage>\
<PageState>ReadyToUpload</PageState><BinaryURL>/Scan/Jobs/2/Pages/1</BinaryURL>\
</PreScanPage></ScanJob></j:Job>";
        assert_eq!(job_state(job), JobState::Processing);
        assert_eq!(page_state(job), PageState::ReadyToUpload);
        assert_eq!(binary_url(job), Some("/Scan/Jobs/2/Pages/1"));
        assert!(has_prescan_page(job));
        assert!(!has_prescan_page("<j:Job><ScanJob/></j:Job>"));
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
        assert_eq!(job_location("HTTP/1.1 201\r\nLocation: \r\n"), None);
    }
}
