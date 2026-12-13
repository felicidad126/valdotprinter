//! One LEDM scan, start to finish, over any [`Link`]. Follows hplip's `bb_open`,
//! `bb_start_scan` and `bb_get_image_data`: every HTTP exchange gets its own channel
//! session, except that the job polls and the image download share one, as in hplip.

use std::io::{self, BufRead};
use std::time::Duration;

use super::http;
use super::{
    CANCEL_JOB_BODY, JobState, PageState, ScanCaps, ScanJobRequest, ZERO_FOOTER, binary_url,
    cancel_header, get_request, has_prescan_page, job_get_request, job_location, job_state,
    page_state, path, post_header, scanner_state,
};
use crate::job::ScanSettings;
use crate::{Error, Result};

/// The LEDM channel for one HTTP session: requests go out with [`Session::send`], the
/// answers come back through [`BufRead`].
pub trait Session: BufRead {
    /// Sends `data` as one write. hplip writes a request's header and body separately.
    fn send(&mut self, data: &[u8]) -> io::Result<()>;
    /// How long a read may wait for the printer.
    fn set_read_timeout(&mut self, timeout: Duration);
}

/// Opens LEDM sessions on one printer.
pub trait Link {
    type Session: Session;
    /// Opens the channel (hplip's `http_open`); dropping the session closes it again.
    fn open(&mut self) -> io::Result<Self::Session>;
    /// Waits between job polls.
    fn pause(&mut self, duration: Duration);
}

/// hplip's timeouts: 10 s for the scanner's XML, 5 s per job poll, 50 s per read while the
/// image streams in (five times that from 1200 dpi).
const XML_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_TIMEOUT: Duration = Duration::from_secs(5);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// About two minutes of polls: the lamp warms up and the head moves before a page is ready.
const MAX_POLLS: u32 = 240;
const XML_LIMIT: usize = 1 << 20;
const IMAGE_LIMIT: usize = 256 << 20;

fn image_timeout(dpi: u32) -> Duration {
    Duration::from_secs(if dpi >= 1200 { 250 } else { 50 })
}

/// A scanned page as the printer sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPage {
    pub jpeg: Vec<u8>,
    /// The request the printer ran, with the resolution it scanned at.
    pub job: ScanJobRequest,
}

/// Scans one page from the flatbed.
pub fn scan<L: Link>(link: &mut L, settings: &ScanSettings) -> Result<ScannedPage> {
    settings.validate()?;
    let caps = ScanCaps::parse(&get_xml(link, path::SCAN_CAPS)?);
    log::debug!("scan caps: {caps:?}");

    let status = get_xml(link, path::SCAN_STATUS)?;
    match scanner_state(&status) {
        Some("Idle") => {}
        other => {
            return Err(Error::ScannerBusy(
                other.unwrap_or("status tidak terbaca").to_string(),
            ));
        }
    }

    let job = ScanJobRequest::new(settings, &caps);
    let location = create_job(link, &job)?;
    log::info!(
        "scan job {location}: {} dpi, {}×{}/300 in",
        job.resolution,
        job.width,
        job.height
    );
    match fetch_page(link, &job, &location) {
        Ok(jpeg) => Ok(ScannedPage { jpeg, job }),
        Err(err) => {
            // Free the scanner for the next job, as hplip does when a scan is cancelled.
            if let Err(cancel_err) = cancel(link, &location) {
                log::warn!("could not cancel scan job {location}: {cancel_err}");
            }
            Err(err)
        }
    }
}

/// `GET` of one of the scanner's XML documents.
fn get_xml<L: Link>(link: &mut L, path: &str) -> Result<String> {
    let mut session = link.open()?;
    session.set_read_timeout(XML_TIMEOUT);
    session.send(&get_request(path))?;
    let head = http::read_head(&mut session)?;
    let body = http::read_body(&mut session, &head, XML_LIMIT)?;
    if !head.is_success() {
        return Err(Error::Scan(format!(
            "printer menjawab {path} dengan HTTP {}",
            head.status
        )));
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// `POST /Scan/Jobs`; returns the new job's path.
fn create_job<L: Link>(link: &mut L, job: &ScanJobRequest) -> Result<String> {
    let xml = job.to_xml();
    let mut session = link.open()?;
    session.set_read_timeout(XML_TIMEOUT);
    session.send(&post_header(xml.len() + ZERO_FOOTER.len()))?;
    session.send(xml.as_bytes())?;
    session.send(ZERO_FOOTER)?;
    let head = http::read_head(&mut session)?;
    job_location(&head.text).map(str::to_owned).ok_or_else(|| {
        Error::Scan(format!(
            "printer tidak membuat job scan (HTTP {})",
            head.status
        ))
    })
}

/// Polls the job until its page is ready, then downloads the page.
fn fetch_page<L: Link>(link: &mut L, job: &ScanJobRequest, location: &str) -> Result<Vec<u8>> {
    let mut session = link.open()?;
    session.set_read_timeout(POLL_TIMEOUT);
    let mut polls = 0;
    let url = loop {
        session.send(&job_get_request(location))?;
        let head = http::read_head(&mut session)?;
        let body = http::read_body(&mut session, &head, XML_LIMIT)?;
        let xml = String::from_utf8_lossy(&body);
        if !has_prescan_page(&xml) {
            return Err(Error::Scan(
                "printer tidak menyiapkan halaman untuk di-scan".into(),
            ));
        }
        let page = page_state(&xml);
        if job_state(&xml) == JobState::Canceled
            || matches!(
                page,
                PageState::CanceledByDevice | PageState::CanceledByClient
            )
        {
            return Err(Error::Scan("scan dibatalkan di printer".into()));
        }
        if page == PageState::ReadyToUpload {
            break binary_url(&xml)
                .map(str::to_owned)
                .ok_or_else(|| Error::Scan("printer tidak memberi alamat data halaman".into()))?;
        }
        if job_state(&xml) == JobState::Completed {
            return Err(Error::Scan("job scan selesai tanpa gambar".into()));
        }
        polls += 1;
        if polls >= MAX_POLLS {
            return Err(Error::Scan("scanner belum siap setelah dua menit".into()));
        }
        link.pause(POLL_INTERVAL);
    };

    session.set_read_timeout(image_timeout(job.resolution));
    session.send(&job_get_request(&url))?;
    let mut head = http::read_head(&mut session)?;
    // hplip reads a second header when the first answer is `400 Bad Request`.
    if head.status == 400 {
        head = http::read_head(&mut session)?;
    }
    if !head.is_success() {
        return Err(Error::Scan(format!(
            "printer tidak mengirim gambar (HTTP {})",
            head.status
        )));
    }
    let jpeg = http::read_body(&mut session, &head, IMAGE_LIMIT)?;
    if jpeg.is_empty() {
        return Err(Error::Scan("printer mengirim gambar kosong".into()));
    }
    log::info!("scan job {location}: {} bytes of JPEG", jpeg.len());
    Ok(jpeg)
}

/// `PUT` that cancels the job, as hplip's `cancel_job`.
fn cancel<L: Link>(link: &mut L, location: &str) -> Result<()> {
    let mut session = link.open()?;
    session.set_read_timeout(CANCEL_TIMEOUT);
    session.send(&cancel_header(location))?;
    session.send(CANCEL_JOB_BODY.as_bytes())?;
    http::read_head(&mut session)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::ColorMode;
    use crate::ledm::tests::SCAN_CAPS;
    use std::cell::RefCell;
    use std::io::Read;
    use std::rc::Rc;

    const JOB: &str = "/Jobs/JobList/2";
    const PAGE: &str = "/Scan/Jobs/2/Pages/1";

    /// What the fake printer does at each step.
    struct Script {
        scanner_state: &'static str,
        polls_before_ready: u32,
        /// Page state reported once the polls are used up.
        final_page_state: &'static str,
        prescan_page: bool,
        bad_request_first: bool,
        /// Stop sending the image after this many bytes.
        cut_image_at: Option<usize>,
        jpeg: Vec<u8>,
    }

    impl Default for Script {
        fn default() -> Self {
            Self {
                scanner_state: "Idle",
                polls_before_ready: 3,
                final_page_state: "ReadyToUpload",
                prescan_page: true,
                bad_request_first: false,
                cut_image_at: None,
                jpeg: (0..70_000u32).map(|i| (i * 7 % 251) as u8).collect(),
            }
        }
    }

    #[derive(Default)]
    struct Printer {
        script: Script,
        sessions: u32,
        /// Request lines, with the session they arrived on.
        requests: Vec<(u32, String)>,
        posted_xml: String,
        polls: u32,
        pauses: u32,
    }

    #[derive(Clone)]
    struct FakeLink(Rc<RefCell<Printer>>);

    struct FakeSession {
        printer: Rc<RefCell<Printer>>,
        id: u32,
        inbox: Vec<u8>,
        outbox: Vec<u8>,
        read: usize,
    }

    impl Link for FakeLink {
        type Session = FakeSession;

        fn open(&mut self) -> io::Result<FakeSession> {
            let mut printer = self.0.borrow_mut();
            printer.sessions += 1;
            Ok(FakeSession {
                printer: self.0.clone(),
                id: printer.sessions,
                inbox: Vec::new(),
                outbox: Vec::new(),
                read: 0,
            })
        }

        fn pause(&mut self, _: Duration) {
            self.0.borrow_mut().pauses += 1;
        }
    }

    impl Session for FakeSession {
        fn send(&mut self, data: &[u8]) -> io::Result<()> {
            self.inbox.extend_from_slice(data);
            while let Some(request) = self.take_request() {
                let reply = self.printer.borrow_mut().answer(self.id, &request);
                self.outbox.extend_from_slice(&reply);
            }
            Ok(())
        }

        fn set_read_timeout(&mut self, _: Duration) {}
    }

    impl FakeSession {
        /// One whole request from `inbox`: header block, then `Content-Length` bytes.
        fn take_request(&mut self) -> Option<Vec<u8>> {
            let end = self.inbox.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
            let head = String::from_utf8_lossy(&self.inbox[..end]).into_owned();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .map_or(0, |v| v.parse::<usize>().unwrap());
            if self.inbox.len() < end + length {
                return None;
            }
            Some(self.inbox.drain(..end + length).collect())
        }
    }

    impl Read for FakeSession {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let available = self.fill_buf()?;
            let n = available.len().min(buf.len());
            buf[..n].copy_from_slice(&available[..n]);
            self.consume(n);
            Ok(n)
        }
    }

    impl BufRead for FakeSession {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.read == self.outbox.len() {
                // A real printer that has nothing to say lets the read time out.
                return Err(io::Error::new(io::ErrorKind::TimedOut, "no answer"));
            }
            Ok(&self.outbox[self.read..])
        }

        fn consume(&mut self, n: usize) {
            self.read += n;
        }
    }

    fn chunked(status: &str, body: &[u8], chunk: usize) -> Vec<u8> {
        let mut out =
            format!("HTTP/1.1 {status}\r\nTransfer-Encoding: chunked\r\n\r\n").into_bytes();
        for part in body.chunks(chunk) {
            out.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
            out.extend_from_slice(part);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
        out
    }

    fn sized(status: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    impl Printer {
        fn answer(&mut self, session: u32, request: &[u8]) -> Vec<u8> {
            let text = String::from_utf8_lossy(request).into_owned();
            let line = text.lines().next().unwrap().to_string();
            self.requests.push((session, line.clone()));
            let s = &self.script;
            match line.as_str() {
                "GET /Scan/ScanCaps HTTP/1.1" => {
                    assert!(text.ends_with("Cookie: AccessCounter=new\r\n0\r\n\r\n"));
                    chunked("200 OK", SCAN_CAPS.as_bytes(), 300)
                }
                "GET /Scan/Status HTTP/1.1" => sized(
                    "200 OK",
                    &format!(
                        "<ScanStatus><ScannerState>{}</ScannerState></ScanStatus>",
                        s.scanner_state
                    ),
                ),
                "POST /Scan/Jobs HTTP/1.1" => {
                    let (_, body) = text.split_once("\r\n\r\n").unwrap();
                    // hplip's footer is part of the body and of its length.
                    let xml = body.strip_suffix("\r\n0\r\n\r\n").expect("zero footer");
                    self.posted_xml = xml.to_string();
                    b"HTTP/1.1 201 Created\r\nLocation: http://HPLIP/Jobs/JobList/2\r\nContent-Length: 0\r\n\r\n".to_vec()
                }
                l if l == format!("GET {JOB} HTTP/1.1") => {
                    self.polls += 1;
                    let state = if self.polls > s.polls_before_ready {
                        s.final_page_state
                    } else {
                        "PreparingScan"
                    };
                    let page = if s.prescan_page {
                        format!(
                            "<PreScanPage><PageState>{state}</PageState><BinaryURL>{PAGE}</BinaryURL></PreScanPage>"
                        )
                    } else {
                        String::new()
                    };
                    chunked(
                        "200 OK",
                        format!("<j:Job xmlns:j=\"x\"><j:JobState>Processing</j:JobState><ScanJob>{page}</ScanJob></j:Job>").as_bytes(),
                        64,
                    )
                }
                l if l == format!("GET {PAGE} HTTP/1.1") => {
                    let mut out = Vec::new();
                    if s.bad_request_first {
                        out.extend_from_slice(b"HTTP/1.1 400 Bad Request\r\n\r\n");
                    }
                    out.extend_from_slice(&chunked("200 OK", &s.jpeg, 16 * 1024));
                    if let Some(cut) = s.cut_image_at {
                        out.truncate(cut);
                    }
                    out
                }
                l if l == format!("PUT {JOB} HTTP/1.1") => {
                    assert!(text.ends_with("<j:JobState>Canceled</j:JobState></j:Job>"));
                    sized("200 OK", "")
                }
                other => panic!("unexpected request {other}"),
            }
        }
    }

    fn run(script: Script, settings: &ScanSettings) -> (Result<ScannedPage>, Printer) {
        let printer = Rc::new(RefCell::new(Printer {
            script,
            ..Printer::default()
        }));
        let mut link = FakeLink(printer.clone());
        let result = scan(&mut link, settings);
        drop(link);
        let printer = Rc::try_unwrap(printer).ok().unwrap().into_inner();
        (result, printer)
    }

    fn lines(printer: &Printer) -> Vec<(u32, &str)> {
        printer
            .requests
            .iter()
            .map(|(s, l)| (*s, l.trim_end_matches(" HTTP/1.1")))
            .collect()
    }

    #[test]
    fn scans_a_page_like_hplip() {
        let settings = ScanSettings {
            dpi: 150,
            color: ColorMode::Grayscale,
            ..ScanSettings::default()
        };
        let (result, printer) = run(Script::default(), &settings);
        let page = result.unwrap();
        assert_eq!(page.jpeg, printer.script.jpeg);
        // 150 dpi is not in the scanner's list; the nearest finer one is.
        assert_eq!(page.job.resolution, 200);
        assert!(
            printer
                .posted_xml
                .contains("<XResolution>200</XResolution>")
        );
        assert!(printer.posted_xml.contains("<ColorSpace>Gray</ColorSpace>"));
        assert!(printer.posted_xml.contains("<Height>3507</Height>"));

        // Own session per exchange; the polls and the download share the fourth.
        let mut expected = vec![
            (1, "GET /Scan/ScanCaps"),
            (2, "GET /Scan/Status"),
            (3, "POST /Scan/Jobs"),
        ];
        expected.extend([(4, "GET /Jobs/JobList/2"); 4]);
        expected.push((4, "GET /Scan/Jobs/2/Pages/1"));
        assert_eq!(lines(&printer), expected);
        assert_eq!(printer.pauses, 3);
    }

    #[test]
    fn busy_scanner_gets_no_job() {
        let (result, printer) = run(
            Script {
                scanner_state: "BusyWithScanJob",
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert!(matches!(result, Err(Error::ScannerBusy(s)) if s == "BusyWithScanJob"));
        assert_eq!(printer.requests.len(), 2);
    }

    #[test]
    fn page_cancelled_on_the_printer_cancels_the_job() {
        let (result, printer) = run(
            Script {
                final_page_state: "CanceledByDevice",
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert!(matches!(result, Err(Error::Scan(_))));
        assert_eq!(lines(&printer).last(), Some(&(5, "PUT /Jobs/JobList/2")));
    }

    #[test]
    fn job_without_a_page_is_an_error() {
        let (result, printer) = run(
            Script {
                prescan_page: false,
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert!(matches!(result, Err(Error::Scan(m)) if m.contains("halaman")));
        assert_eq!(printer.polls, 1);
    }

    #[test]
    fn skips_a_bad_request_before_the_image() {
        let (result, printer) = run(
            Script {
                bad_request_first: true,
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert_eq!(result.unwrap().jpeg, printer.script.jpeg);
    }

    #[test]
    fn image_cut_short_cancels_the_job() {
        let (result, printer) = run(
            Script {
                cut_image_at: Some(20_000),
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert!(matches!(result, Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut));
        assert_eq!(lines(&printer).last(), Some(&(5, "PUT /Jobs/JobList/2")));
    }

    #[test]
    fn gives_up_when_the_page_never_gets_ready() {
        let (result, printer) = run(
            Script {
                polls_before_ready: u32::MAX,
                ..Script::default()
            },
            &ScanSettings::default(),
        );
        assert!(matches!(result, Err(Error::Scan(m)) if m.contains("dua menit")));
        assert_eq!(printer.polls, MAX_POLLS);
        assert_eq!(lines(&printer).last(), Some(&(5, "PUT /Jobs/JobList/2")));
    }
}
