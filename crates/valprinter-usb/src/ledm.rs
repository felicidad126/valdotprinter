//! Scanning over LEDM: the HTTP exchanges of `valprinter_core::ledm::client` carried on the
//! printer's HP vendor interface (`ff/cc/00`), claimed afresh for every HTTP session and
//! released after it, as hplip's `http_open` and `http_close` do.

use std::io;
use std::time::Duration;

use valprinter_core::job::ScanSettings;
use valprinter_core::ledm::client::{self, Link, ScannedPage, Session};

use crate::{Channel, Printer};

impl Printer {
    /// Scans one page from the flatbed and returns the JPEG the printer sent. Blocks for
    /// the whole scan, typically 15–60 s.
    pub fn scan(&self, settings: &ScanSettings) -> valprinter_core::Result<ScannedPage> {
        client::scan(&mut UsbLink { printer: self }, settings)
    }
}

struct UsbLink<'a> {
    printer: &'a Printer,
}

impl Link for UsbLink<'_> {
    type Session = Channel;

    fn open(&mut self) -> io::Result<Channel> {
        self.printer.ledm_channel().map_err(io::Error::other)
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

impl Session for Channel {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        Channel::send(self, data).map_err(io::Error::other)
    }

    fn set_read_timeout(&mut self, timeout: Duration) {
        Channel::set_read_timeout(self, timeout);
    }
}
