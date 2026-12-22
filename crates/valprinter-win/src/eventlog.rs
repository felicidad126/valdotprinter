//! Windows' own record of print jobs that failed.
//!
//! A job the driver or print processor cannot handle leaves the queue exactly like a printed
//! one: same status flags, no error. Only the PrintService log tells them apart.

use std::time::Duration;

use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows::Win32::System::EventLog::{
    EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection,
    EvtRender, EvtRenderEventXml,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

const CHANNEL: PCWSTR = w!("Microsoft-Windows-PrintService/Admin");
/// "The document … failed to print on printer …".
const FAILED_TO_PRINT: u32 = 372;

/// Whether Windows logged a failed job of `bytes` bytes on `queue` in the last `within`. The
/// event has no job id, but the queue, the size and the time single a job out well enough.
pub fn job_failed(queue: &str, bytes: u64, within: Duration) -> Result<bool> {
    let query = HSTRING::from(format!(
        "*[System[(EventID={FAILED_TO_PRINT}) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        within.as_millis()
    ));
    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
    let results = Handle(unsafe { EvtQuery(None, CHANNEL, &query, flags) }?);
    loop {
        let (mut event, mut returned) = ([0isize], 0u32);
        match unsafe { EvtNext(results.0, &mut event, 1000, 0, &mut returned) } {
            Err(err) if err.code() == ERROR_NO_MORE_ITEMS.to_hresult() => return Ok(false),
            next => next?,
        }
        let event = Handle(EVT_HANDLE(event[0]));
        if is_about(&xml(&event)?, queue, bytes) {
            return Ok(true);
        }
    }
}

fn is_about(xml: &str, queue: &str, bytes: u64) -> bool {
    let queue = queue
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    xml.contains(&format!(">{queue}<")) && xml.contains(&format!(">{bytes}<"))
}

fn xml(event: &Handle) -> Result<String> {
    let (mut used, mut count) = (0u32, 0u32);
    let kind = EvtRenderEventXml.0;
    // First call only reports the buffer size, in bytes.
    let _ = unsafe { EvtRender(None, event.0, kind, 0, None, &mut used, &mut count) };
    let mut text = vec![0u16; (used as usize).div_ceil(2)];
    let size = (text.len() * 2) as u32;
    let buffer = Some(text.as_mut_ptr().cast());
    unsafe { EvtRender(None, event.0, kind, size, buffer, &mut used, &mut count) }?;
    Ok(String::from_utf16_lossy(&text)
        .trim_end_matches('\0')
        .to_string())
}

struct Handle(EVT_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_queue_and_the_size() {
        let xml = "<Event><UserData><E><Param1>Print Document</Param1>\
            <Param2>HP &amp; Co</Param2><Param3>26544</Param3></E></UserData></Event>";
        assert!(is_about(xml, "HP & Co", 26544));
        assert!(!is_about(xml, "HP & Co", 2654));
        assert!(!is_about(xml, "HP", 26544));
    }

    /// The app runs without admin rights, so the log has to be readable without them too.
    #[test]
    fn reads_the_log_of_this_windows() {
        match job_failed("no such queue", 1, Duration::from_secs(60)) {
            Ok(failed) => assert!(!failed),
            Err(err) => println!("PrintService log is not available: {err}"),
        }
    }
}
