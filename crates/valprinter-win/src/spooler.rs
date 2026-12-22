use windows::Win32::Graphics::Printing::{
    AbortPrinter, ClosePrinter, DOC_INFO_1W, EndDocPrinter, EndPagePrinter, EnumPrintersW,
    OpenPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_2W,
    StartDocPrinterW, StartPagePrinter, WritePrinter,
};
use windows::core::{HSTRING, PWSTR};

use valprinter_core::device::WINDOWS_MODEL_NAME;

use crate::{Error, Result};

/// PRINTER_ATTRIBUTE_WORK_OFFLINE
const ATTRIBUTE_WORK_OFFLINE: u32 = 0x0000_0400;
/// PRINTER_STATUS_OFFLINE
const STATUS_OFFLINE: u32 = 0x0000_0080;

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
        self.driver.contains(WINDOWS_MODEL_NAME) || self.name.contains(WINDOWS_MODEL_NAME)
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

/// Sends `data` to `queue` as one RAW job. Returns the number of bytes the spooler took.
pub fn send_raw(queue: &str, doc_name: &str, data: &[u8]) -> Result<u64> {
    let mut job = RawJob::start(queue, doc_name)?;
    job.write(data)?;
    job.finish()
}

/// Bytes per `WritePrinter` call.
const WRITE_CHUNK: usize = 64 * 1024;

/// A RAW job written as it is produced, so a long job (a copy at 600 dpi) streams to the
/// spooler instead of sitting whole in memory. Dropping a job before [`RawJob::finish`]
/// deletes it from the queue, so a failed job does not print half a page.
pub struct RawJob {
    queue: String,
    sent: u64,
    finished: bool,
    // Fields drop in order: the document ends before the printer handle closes.
    doc: OpenDoc,
    _printer: OpenPrinter,
}

impl RawJob {
    pub fn start(queue: &str, doc_name: &str) -> Result<Self> {
        let name = HSTRING::from(queue);
        let mut handle = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(&name, &mut handle, None) }
            .map_err(|_| Error::NoQueue(queue.to_string()))?;
        let printer = OpenPrinter(handle);

        let mut doc = to_wide(doc_name);
        let mut datatype = to_wide("RAW");
        let info = DOC_INFO_1W {
            pDocName: PWSTR(doc.as_mut_ptr()),
            pOutputFile: PWSTR::null(),
            pDatatype: PWSTR(datatype.as_mut_ptr()),
        };
        if unsafe { StartDocPrinterW(printer.0, 1, &info) } == 0 {
            return Err(last_error("StartDocPrinter"));
        }
        let job = Self {
            queue: queue.to_string(),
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

    /// Ends the job and hands it to the printer. Returns the bytes the spooler took.
    pub fn finish(mut self) -> Result<u64> {
        unsafe { EndPagePrinter(self.doc.0) }
            .ok()
            .map_err(|_| last_error("EndPagePrinter"))?;
        self.finished = true;
        log::info!("sent {} bytes to {} as RAW", self.sent, self.queue);
        Ok(self.sent)
    }
}

impl Drop for RawJob {
    fn drop(&mut self) {
        if !self.finished {
            log::warn!(
                "deleting the RAW job on {} after {} bytes",
                self.queue,
                self.sent
            );
            let _ = unsafe { AbortPrinter(self.doc.0) };
        }
    }
}

/// Closes the printer handle on every exit path.
struct OpenPrinter(PRINTER_HANDLE);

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
    use super::*;

    fn queue(name: &str, port: &str, attributes: u32) -> PrintQueue {
        PrintQueue {
            name: name.into(),
            port: port.into(),
            driver: "HP DeskJet 2300 series".into(),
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
    fn lists_the_queues_of_this_windows() {
        for queue in list_queues().unwrap() {
            println!("{queue:?}");
        }
    }
}
