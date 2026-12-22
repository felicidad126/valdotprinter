use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
use windows::Win32::Graphics::Printing::{
    AbortPrinter, ClosePrinter, DOC_INFO_1W, DRIVER_INFO_8W, EndDocPrinter, EndPagePrinter,
    EnumPrintersW, GetJobW, GetPrinterDriverW, JOB_CONTROL_DELETE, JOB_INFO_1W,
    JOB_STATUS_BLOCKED_DEVQ, JOB_STATUS_COMPLETE, JOB_STATUS_DELETED, JOB_STATUS_DELETING,
    JOB_STATUS_ERROR, JOB_STATUS_OFFLINE, JOB_STATUS_PAPEROUT, JOB_STATUS_PAUSED,
    JOB_STATUS_PRINTED, JOB_STATUS_USER_INTERVENTION, OpenPrinterW, PRINTER_DRIVER_XPS,
    PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_2W, SetJobW,
    StartDocPrinterW, StartPagePrinter, WritePrinter,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use valprinter_core::device::is_windows_name;

use crate::{Error, Result, eventlog};

/// PRINTER_ATTRIBUTE_WORK_OFFLINE
const ATTRIBUTE_WORK_OFFLINE: u32 = 0x0000_0400;
/// PRINTER_STATUS_OFFLINE
const STATUS_OFFLINE: u32 = 0x0000_0080;
/// PRINTER_STATUS_PAUSED
const STATUS_PAUSED: u32 = 0x0000_0001;

/// A Windows print queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintQueue {
    pub name: String,
    /// `USB001` and so on for a USB printer.
    pub port: String,
    pub driver: String,
    pub status: u32,
    pub attributes: u32,
}

impl PrintQueue {
    pub fn is_deskjet_2300(&self) -> bool {
        is_windows_name(&self.driver) || is_windows_name(&self.name)
    }

    pub fn is_usb(&self) -> bool {
        self.port.starts_with("USB")
    }

    /// Whether Windows shows the printer as offline: unplugged, off, or set to work offline.
    pub fn is_offline(&self) -> bool {
        self.status & STATUS_OFFLINE != 0 || self.holds_jobs()
    }

    /// Whether the spooler keeps new jobs in the queue instead of printing them. Windows
    /// sets this by itself when a USB printer is unplugged.
    pub fn holds_jobs(&self) -> bool {
        self.attributes & ATTRIBUTE_WORK_OFFLINE != 0
    }

    /// Whether someone paused the queue in Windows. New jobs wait until it is resumed.
    pub fn is_paused(&self) -> bool {
        self.status & STATUS_PAUSED != 0
    }
}

/// All local and connected print queues.
pub fn list_queues() -> Result<Vec<PrintQueue>> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut needed, mut count) = (0u32, 0u32);
    // First call only reports the buffer size; it fails with ERROR_INSUFFICIENT_BUFFER.
    let _ = unsafe { EnumPrintersW(flags, None, 2, None, &mut needed, &mut count) };
    if needed == 0 {
        return Ok(Vec::new());
    }

    // PRINTER_INFO_2W holds pointers, so back the buffer with u64 to keep it aligned.
    let mut storage = vec![0u64; (needed as usize).div_ceil(8)];
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u8>(), storage.len() * 8)
    };
    unsafe { EnumPrintersW(flags, None, 2, Some(bytes), &mut needed, &mut count) }?;

    let infos = unsafe {
        std::slice::from_raw_parts(storage.as_ptr().cast::<PRINTER_INFO_2W>(), count as usize)
    };
    Ok(infos
        .iter()
        .map(|info| PrintQueue {
            name: wide(info.pPrinterName),
            port: wide(info.pPortName),
            driver: wide(info.pDriverName),
            status: info.Status,
            attributes: info.Attributes,
        })
        .collect())
}

/// The DeskJet 2300 queue to use, if one is installed.
pub fn find_deskjet_queue() -> Result<Option<PrintQueue>> {
    Ok(pick_deskjet(list_queues()?))
}

/// Windows adds a second queue ("Copy 1") when the printer moves to another USB port and
/// leaves the first one behind, offline. So an online queue comes first, then one on USB.
fn pick_deskjet(queues: Vec<PrintQueue>) -> Option<PrintQueue> {
    queues
        .into_iter()
        .filter(PrintQueue::is_deskjet_2300)
        .min_by_key(|q| (q.is_offline(), !q.is_usb()))
}

/// The spooler datatype that takes our bytes to the printer untouched.
///
/// An XPS-based driver (every v4 driver, and some v3 ones) puts RAW data through its
/// rendering filters, which expect XPS and fail on anything else. Windows only notes that in
/// its PrintService log (event 372), which is how a real DeskJet 2335 lost every job up to
/// v0.1.2. For those drivers `XPS_PASS` skips the filters.
/// <https://learn.microsoft.com/previous-versions/troubleshoot/windows/win32/v4-print-driver-raw-mode-pcl-postscript>
pub fn datatype(queue: &str) -> Result<&'static str> {
    pass_through_type(&OpenPrinter::open(queue)?)
}

fn pass_through_type(printer: &OpenPrinter) -> Result<&'static str> {
    let mut needed = 0u32;
    // First call only reports the buffer size.
    let _ = unsafe { GetPrinterDriverW(printer.0, PCWSTR::null(), 8, None, &mut needed) };
    if needed == 0 {
        return Err(last_error("GetPrinterDriver"));
    }
    let mut storage = vec![0u64; (needed as usize).div_ceil(8)];
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u8>(), storage.len() * 8)
    };
    unsafe { GetPrinterDriverW(printer.0, PCWSTR::null(), 8, Some(bytes), &mut needed) }
        .ok()
        .map_err(|_| last_error("GetPrinterDriver"))?;
    let driver = unsafe { &*storage.as_ptr().cast::<DRIVER_INFO_8W>() };
    let xps = driver.dwPrinterDriverAttributes & PRINTER_DRIVER_XPS != 0;
    log::debug!(
        "driver version {}, attributes {:#x}",
        driver.cVersion,
        driver.dwPrinterDriverAttributes
    );
    Ok(if xps { "XPS_PASS" } else { "RAW" })
}

/// Puts `data` into `queue` as one job of printer language, see [`RawJob`].
pub fn send_raw(queue: &str, doc_name: &str, data: &[u8]) -> Result<QueuedJob> {
    let mut job = RawJob::start(queue, doc_name)?;
    job.write(data)?;
    job.finish()
}

/// Bytes per `WritePrinter` call.
const WRITE_CHUNK: usize = 64 * 1024;

/// A job of ready-made printer language, written as it is produced, so a long job (a copy at 600 dpi) streams to the
/// spooler instead of sitting whole in memory. Dropping a job before [`RawJob::finish`]
/// deletes it from the queue, so a failed job does not print half a page.
pub struct RawJob {
    queue: String,
    id: u32,
    started: Instant,
    sent: u64,
    finished: bool,
    // Fields drop in order: the document ends before the printer handle closes.
    doc: OpenDoc,
    _printer: OpenPrinter,
}

impl RawJob {
    pub fn start(queue: &str, doc_name: &str) -> Result<Self> {
        let printer = OpenPrinter::open(queue)?;
        let datatype = pass_through_type(&printer)?;
        Self::start_as(printer, queue, doc_name, datatype)
    }

    fn start_as(printer: OpenPrinter, queue: &str, doc_name: &str, datatype: &str) -> Result<Self> {
        log::info!("starting a {datatype} job on {queue}");
        let mut doc = to_wide(doc_name);
        let mut datatype = to_wide(datatype);
        let info = DOC_INFO_1W {
            pDocName: PWSTR(doc.as_mut_ptr()),
            pOutputFile: PWSTR::null(),
            pDatatype: PWSTR(datatype.as_mut_ptr()),
        };
        let id = unsafe { StartDocPrinterW(printer.0, 1, &info) };
        if id == 0 {
            return Err(last_error("StartDocPrinter"));
        }
        let job = Self {
            queue: queue.to_string(),
            id,
            started: Instant::now(),
            sent: 0,
            finished: false,
            doc: OpenDoc(printer.0),
            _printer: printer,
        };
        unsafe { StartPagePrinter(job.doc.0) }
            .ok()
            .map_err(|_| last_error("StartPagePrinter"))?;
        Ok(job)
    }

    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        for chunk in data.chunks(WRITE_CHUNK) {
            let mut written = 0u32;
            unsafe {
                WritePrinter(
                    self.doc.0,
                    chunk.as_ptr().cast(),
                    chunk.len() as u32,
                    &mut written,
                )
            }
            .ok()
            .map_err(|_| last_error("WritePrinter"))?;
            if written as usize != chunk.len() {
                return Err(Error::Spooler(format!(
                    "WritePrinter menerima {written} dari {} byte",
                    chunk.len()
                )));
            }
            self.sent += u64::from(written);
        }
        Ok(())
    }

    /// Ends the job. It is now in the Windows queue, which says nothing about the printer
    /// yet: see [`QueuedJob::wait`].
    pub fn finish(mut self) -> Result<QueuedJob> {
        unsafe { EndPagePrinter(self.doc.0) }
            .ok()
            .map_err(|_| last_error("EndPagePrinter"))?;
        self.finished = true;
        log::info!(
            "queued job {} on {}: {} bytes",
            self.id,
            self.queue,
            self.sent
        );
        Ok(QueuedJob {
            queue: self.queue.clone(),
            id: self.id,
            started: self.started,
            bytes: self.sent,
        })
    }
}

impl Drop for RawJob {
    fn drop(&mut self) {
        if !self.finished {
            log::warn!(
                "deleting the job on {} after {} bytes",
                self.queue,
                self.sent
            );
            let _ = unsafe { AbortPrinter(self.doc.0) };
        }
    }
}

/// A finished job in the Windows queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedJob {
    queue: String,
    id: u32,
    started: Instant,
    pub bytes: u64,
}

/// How often [`QueuedJob::wait`] looks at the job.
const POLL: Duration = Duration::from_millis(500);
/// How long a job may report a problem before it counts as stuck. Some pass by themselves.
const PROBLEM_GRACE: Duration = Duration::from_secs(10);
/// How long the printer gets to finish taking a sheet after a cancel.
const CANCEL_GRACE: Duration = Duration::from_secs(20);
/// How long Windows gets to log a failed job after it left the queue.
const LOG_DELAY: Duration = Duration::from_secs(2);

impl QueuedJob {
    /// Waits until the printer has taken the whole job, and makes sure Windows did not drop it.
    pub fn wait(&self, limit: Duration) -> Result<()> {
        self.leave_queue(limit, &AtomicBool::new(false))?;
        self.confirm()
    }

    /// Fails if Windows dropped the job without printing it. Gives the log time to say so.
    pub fn confirm(&self) -> Result<()> {
        let left = Instant::now();
        loop {
            if self.was_dropped() {
                return Err(Error::Dropped);
            }
            if left.elapsed() >= LOG_DELAY {
                return Ok(());
            }
            std::thread::sleep(POLL);
        }
    }

    /// Whether Windows has logged this job as failed by now.
    pub fn was_dropped(&self) -> bool {
        // A second extra, since the log and this clock need not agree exactly.
        let within = self.started.elapsed() + Duration::from_secs(1);
        match eventlog::job_failed(&self.queue, self.bytes, within) {
            Ok(dropped) => {
                if dropped {
                    log::error!("Windows logged job {} as failed", self.id);
                }
                dropped
            }
            Err(err) => {
                log::warn!("cannot tell whether job {} failed: {err}", self.id);
                false
            }
        }
    }

    /// Waits until the job is out of the queue. Fails, leaving the job there, when it reports
    /// a problem that does not pass or is still there after `limit`.
    ///
    /// Once `cancelled` is set, a job the printer is taking gets to finish: cut off halfway,
    /// the printer would wait for the rest. A job that is stuck is deleted.
    pub fn leave_queue(&self, limit: Duration, cancelled: &AtomicBool) -> Result<()> {
        let printer = OpenPrinter::open(&self.queue)?;
        let started = Instant::now();
        let mut last = JobView::default();
        let mut problem_since = None;
        let mut cancelled_since = None;
        loop {
            let Some(view) = job_view(&printer, self.id)? else {
                // The spooler drops a job once it is through, and also when it is deleted.
                if last.is_deleted() {
                    return Err(Error::Deleted);
                }
                log::info!(
                    "job {} left the queue after {:?}",
                    self.id,
                    started.elapsed()
                );
                return Ok(());
            };
            if view != last {
                log::info!("job {}: {view:?}", self.id);
            }
            if view.is_done() {
                return Ok(());
            }
            problem_since = view
                .problem()
                .map(|_| problem_since.unwrap_or_else(Instant::now));
            if cancelled.load(Ordering::Relaxed) {
                let since: Instant = *cancelled_since.get_or_insert_with(Instant::now);
                if problem_since.is_some() || since.elapsed() >= CANCEL_GRACE {
                    log::info!("deleting job {} after a cancel ({view:?})", self.id);
                    unsafe { SetJobW(printer.0, self.id, 0, None, JOB_CONTROL_DELETE) }
                        .ok()
                        .map_err(|_| last_error("SetJob"))?;
                    return Err(Error::Cancelled);
                }
            }
            let blocked = problem_since.is_some_and(|since| since.elapsed() >= PROBLEM_GRACE);
            if blocked || started.elapsed() >= limit {
                let reason = view.problem().unwrap_or_else(|| {
                    format!(
                        "printer tidak menerimanya selama {} detik",
                        started.elapsed().as_secs()
                    )
                });
                log::error!("job {} is stuck: {reason} ({view:?})", self.id);
                return Err(Error::Stuck(reason));
            }
            last = view;
            std::thread::sleep(POLL);
        }
    }
}

/// A job as the spooler describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct JobView {
    status: u32,
    /// The driver's own words. They go before `status` when there are any.
    text: String,
}

impl JobView {
    fn is_deleted(&self) -> bool {
        self.status & (JOB_STATUS_DELETING | JOB_STATUS_DELETED) != 0
    }

    fn is_done(&self) -> bool {
        self.status & (JOB_STATUS_PRINTED | JOB_STATUS_COMPLETE) != 0
    }

    /// What keeps the job from printing, for the user.
    fn problem(&self) -> Option<String> {
        let reason = [
            (JOB_STATUS_OFFLINE, "printer offline"),
            (JOB_STATUS_PAPEROUT, "kertas habis"),
            (
                JOB_STATUS_USER_INTERVENTION,
                "printer minta ditangani, cek lampu dan kertasnya",
            ),
            (JOB_STATUS_BLOCKED_DEVQ, "driver tidak bisa mencetaknya"),
            (JOB_STATUS_PAUSED, "job dijeda"),
            (JOB_STATUS_ERROR, "Windows gagal mengirimnya ke printer"),
        ]
        .into_iter()
        .find(|(flag, _)| self.status & flag != 0)?
        .1;
        Some(match self.text.as_str() {
            "" => reason.to_string(),
            text => format!("{reason} ({text})"),
        })
    }
}

/// Reads a job. `None` when the queue no longer has it.
fn job_view(printer: &OpenPrinter, id: u32) -> Result<Option<JobView>> {
    let mut needed = 0u32;
    // First call only reports the buffer size, or that the job is gone.
    let _ = unsafe { GetJobW(printer.0, id, 1, None, &mut needed) };
    if needed == 0 {
        return job_gone();
    }
    // The strings can grow between the two calls, so leave some room. Backed by u64 because
    // JOB_INFO_1W holds pointers.
    let mut storage = vec![0u64; (needed as usize + 512).div_ceil(8)];
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u8>(), storage.len() * 8)
    };
    if !unsafe { GetJobW(printer.0, id, 1, Some(bytes), &mut needed) }.as_bool() {
        return job_gone();
    }
    let info = unsafe { &*storage.as_ptr().cast::<JOB_INFO_1W>() };
    Ok(Some(JobView {
        status: info.Status,
        text: wide(info.pStatus),
    }))
}

/// `GetJob` calls the id of a job that has left the queue an invalid parameter.
fn job_gone() -> Result<Option<JobView>> {
    if windows::core::Error::from_thread().code() == ERROR_INVALID_PARAMETER.to_hresult() {
        Ok(None)
    } else {
        Err(last_error("GetJob"))
    }
}

/// Closes the printer handle on every exit path.
struct OpenPrinter(PRINTER_HANDLE);

impl OpenPrinter {
    fn open(queue: &str) -> Result<Self> {
        let mut handle = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(&HSTRING::from(queue), &mut handle, None) }
            .map_err(|_| Error::NoQueue(queue.to_string()))?;
        Ok(Self(handle))
    }
}

impl Drop for OpenPrinter {
    fn drop(&mut self) {
        let _ = unsafe { ClosePrinter(self.0) };
    }
}

/// Ends the document on every exit path, so a failed job does not stay stuck in the queue.
struct OpenDoc(PRINTER_HANDLE);

impl Drop for OpenDoc {
    fn drop(&mut self) {
        let _ = unsafe { EndDocPrinter(self.0) };
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide(p: PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { p.to_string() }.unwrap_or_default()
    }
}

fn last_error(call: &str) -> Error {
    Error::Spooler(format!(
        "{call}: {}",
        windows::core::Error::from_thread().message()
    ))
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Printing::{
        PRINTER_ALL_ACCESS, PRINTER_CONTROL_PAUSE, PRINTER_CONTROL_RESUME, PRINTER_DEFAULTSW,
        SetPrinterW,
    };

    use super::*;

    fn queue(name: &str, port: &str, attributes: u32) -> PrintQueue {
        PrintQueue {
            name: name.into(),
            port: port.into(),
            driver: "HP DJ 2300 series PCL-3".into(),
            status: 0,
            attributes,
        }
    }

    #[test]
    fn a_plugged_in_queue_wins_over_the_one_left_behind() {
        let left_behind = queue("HP", "USB001", ATTRIBUTE_WORK_OFFLINE);
        let current = queue("HP (Copy 1)", "USB002", 0);
        let network = queue("HP di jaringan", "WSD-1", 0);
        let other = PrintQueue {
            driver: "Microsoft Print To PDF".into(),
            ..queue("Microsoft Print to PDF", "PORTPROMPT:", 0)
        };

        let picked = pick_deskjet(vec![
            other.clone(),
            left_behind.clone(),
            network,
            current.clone(),
        ]);
        assert_eq!(picked, Some(current));
        // Unplugged altogether: still found, so the app can say it is offline.
        let picked = pick_deskjet(vec![other.clone(), left_behind.clone()]).unwrap();
        assert!(picked.is_offline() && picked.holds_jobs());
        assert_eq!(pick_deskjet(vec![other]), None);
    }

    #[test]
    fn a_stuck_job_says_why() {
        let view = |status, text: &str| JobView {
            status,
            text: text.into(),
        };
        // Spooling and printing are not problems.
        assert_eq!(view(0x08 | 0x10, "").problem(), None);
        assert_eq!(view(0x10 | 0x40, "").problem().unwrap(), "kertas habis");
        // A job on an unplugged printer is both in error and offline; offline says more.
        assert_eq!(view(0x02 | 0x20, "").problem().unwrap(), "printer offline");
        assert_eq!(
            view(0x02, "Error 0x4F").problem().unwrap(),
            "Windows gagal mengirimnya ke printer (Error 0x4F)"
        );
        assert!(view(0x80, "").is_done() && view(0x1000, "").is_done());
        assert!(view(0x04, "").is_deleted() && !view(0x10, "").is_done());
    }

    /// Needs a queue that throws its jobs away. CI makes one; see ci.yml.
    #[test]
    #[ignore = "needs the queue in VALPRINTER_TEST_QUEUE"]
    fn follows_a_job_through_a_real_queue() {
        let name = std::env::var("VALPRINTER_TEST_QUEUE").unwrap();
        let find = || {
            list_queues()
                .unwrap()
                .into_iter()
                .find(|q| q.name == name)
                .unwrap()
        };
        println!("{:?}", find());

        let job = send_raw(&name, "ValPrinter - tes", &[0u8; 100_000]).unwrap();
        assert_eq!(job.bytes, 100_000);
        job.wait(Duration::from_secs(60)).unwrap();

        control(&name, PRINTER_CONTROL_PAUSE);
        assert!(find().is_paused());
        let job = send_raw(&name, "ValPrinter - tes", b"x").unwrap();
        let stuck = job.wait(Duration::from_secs(3)).unwrap_err().to_string();
        println!("{stuck}");
        assert!(stuck.contains("antrean Windows"), "{stuck}");

        // Cancelled while nothing moves: the job goes, and only that one.
        let other = send_raw(&name, "ValPrinter - tes", b"xy").unwrap();
        let cancelled = other.leave_queue(Duration::from_secs(60), &AtomicBool::new(true));
        assert!(matches!(cancelled, Err(Error::Cancelled)), "{cancelled:?}");

        control(&name, PRINTER_CONTROL_RESUME);
        job.wait(Duration::from_secs(60)).unwrap();
        assert!(!find().is_paused());
    }

    /// Needs two queues that print into files: `VALPRINTER_TEST_V3` on a GDI driver and
    /// `VALPRINTER_TEST_V4` on an XPS one, as `queue name|file`. CI makes them; see ci.yml.
    #[test]
    #[ignore = "needs the queues in VALPRINTER_TEST_V3 and VALPRINTER_TEST_V4"]
    fn bytes_reach_the_port_untouched() {
        // Starts like a real job. Later bytes cover every value.
        let mut data = b"\x1bE\x1b%-12345X@PJL ENTER LANGUAGE=PCL3GUI\n".to_vec();
        data.extend((0..200_000u32).map(|i| (i * 7 + i / 256) as u8));

        for (variable, expected) in [
            ("VALPRINTER_TEST_V3", "RAW"),
            ("VALPRINTER_TEST_V4", "XPS_PASS"),
        ] {
            let value = std::env::var(variable).unwrap();
            let (queue, file) = value.split_once('|').unwrap();

            // What v0.1.2 and older did. The XPS driver drops the job, and `wait` says so.
            let mut job = RawJob::start_as(
                OpenPrinter::open(queue).unwrap(),
                queue,
                "ValPrinter - tes RAW",
                "RAW",
            )
            .unwrap();
            job.write(&data).unwrap();
            let outcome = job.finish().unwrap().wait(Duration::from_secs(30));
            println!(
                "{queue}: sent {} bytes as RAW: {outcome:?}, {} arrived",
                data.len(),
                arrived(file).len()
            );
            if expected == "RAW" {
                outcome.unwrap();
            } else {
                assert!(matches!(outcome, Err(Error::Dropped)), "{outcome:?}");
            }
            let _ = std::fs::remove_file(file);

            assert_eq!(datatype(queue).unwrap(), expected, "{queue}");
            let job = send_raw(queue, "ValPrinter - tes", &data).unwrap();
            job.wait(Duration::from_secs(60)).unwrap();
            let received = arrived(file);
            println!("{queue}: sent as {expected}: {} arrived", received.len());
            assert!(received == data, "{queue}: the bytes changed on the way");
        }
    }

    /// The port's output file, once it has stopped growing.
    fn arrived(file: &str) -> Vec<u8> {
        let mut last = Vec::new();
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(500));
            let now = std::fs::read(file).unwrap_or_default();
            if !now.is_empty() && now == last {
                break;
            }
            last = now;
        }
        last
    }

    fn control(queue: &str, command: u32) {
        let access = PRINTER_DEFAULTSW {
            pDatatype: PWSTR::null(),
            pDevMode: std::ptr::null_mut(),
            DesiredAccess: PRINTER_ALL_ACCESS,
        };
        let mut handle = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(&HSTRING::from(queue), &mut handle, Some(&access)) }.unwrap();
        let printer = OpenPrinter(handle);
        unsafe { SetPrinterW(printer.0, 0, None, command) }.unwrap();
    }

    #[test]
    fn lists_the_queues_of_this_windows() {
        for queue in list_queues().unwrap() {
            println!("{queue:?}");
        }
    }
}
