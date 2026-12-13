use std::io::{BufRead, Read, Write};
use std::time::Duration;

use nusb::MaybeFuture;
use nusb::descriptors::TransferType;
use nusb::io::{EndpointRead, EndpointWrite};
use nusb::transfer::{Bulk, Direction, In, Out};
use valprinter_core::device::{self, interface};

use crate::{Error, Result};

/// Size of each bulk transfer. 16 KiB keeps a page of compressed raster flowing without
/// holding much memory.
const TRANSFER_SIZE: usize = 16 * 1024;
/// A sleeping DeskJet can take a few seconds to accept data.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// An opened DeskJet 2300 series printer.
pub struct Printer {
    device: nusb::Device,
}

impl Printer {
    /// Finds the first supported printer on the bus and opens it. Linux and Windows; Android
    /// apps cannot enumerate USB themselves and use [`Printer::from_fd`].
    #[cfg(not(target_os = "android"))]
    pub fn find() -> Result<Self> {
        let info = nusb::list_devices()
            .wait()?
            .find(|d| device::is_supported(d.vendor_id(), d.product_id()))
            .ok_or(Error::NotFound)?;
        let device = info.open().wait()?;
        Ok(Self { device })
    }

    /// Wraps a usbfs file descriptor that is already open. On Android this comes from
    /// `UsbDeviceConnection.getFileDescriptor()`, duplicated so Rust owns its copy.
    #[cfg(any(target_os = "android", target_os = "linux"))]
    pub fn from_fd(fd: std::os::fd::OwnedFd) -> Result<Self> {
        let device = nusb::Device::from_fd(fd).wait()?;
        let desc = device.device_descriptor();
        if !device::is_supported(desc.vendor_id(), desc.product_id()) {
            return Err(Error::NotFound);
        }
        Ok(Self { device })
    }

    /// The print channel (USB printer class, bidirectional).
    pub fn print_channel(&self) -> Result<Channel> {
        self.open_channel(interface::PRINTER)
    }

    /// The HP vendor channel that carries LEDM requests for scanning.
    pub fn ledm_channel(&self) -> Result<Channel> {
        self.open_channel(interface::HP_LEDM)
    }

    fn open_channel(&self, wanted: (u8, u8, u8)) -> Result<Channel> {
        let config = self.device.active_configuration()?;
        let alt = config
            .interfaces()
            .flat_map(|group| group.alt_settings().collect::<Vec<_>>())
            .find(|alt| (alt.class(), alt.subclass(), alt.protocol()) == wanted)
            .ok_or(Error::MissingInterface(wanted))?;

        let bulk = |dir: Direction| {
            alt.endpoints()
                .find(|ep| ep.transfer_type() == TransferType::Bulk && ep.direction() == dir)
                .map(|ep| ep.address())
        };
        let out_addr =
            bulk(Direction::Out).ok_or(Error::MissingEndpoint(wanted.0, wanted.1, wanted.2))?;
        let in_addr = bulk(Direction::In);
        let number = alt.interface_number();
        let alt_setting = alt.alternate_setting();

        // On Linux the usblp driver may hold the printer interface; on Android no driver is
        // bound, and detaching is a no-op elsewhere.
        let iface = self.device.detach_and_claim_interface(number).wait()?;
        if alt_setting != 0 {
            iface.set_alt_setting(alt_setting).wait()?;
        }

        let writer = iface
            .endpoint::<Bulk, Out>(out_addr)?
            .writer(TRANSFER_SIZE)
            .with_write_timeout(WRITE_TIMEOUT);
        let reader = match in_addr {
            Some(addr) => Some(
                iface
                    .endpoint::<Bulk, In>(addr)?
                    .reader(TRANSFER_SIZE)
                    .with_read_timeout(READ_TIMEOUT),
            ),
            None => None,
        };
        log::debug!(
            "claimed interface {number} alt {alt_setting} ({:02x}/{:02x}/{:02x})",
            wanted.0,
            wanted.1,
            wanted.2
        );
        Ok(Channel {
            _interface: iface,
            writer,
            reader,
        })
    }
}

/// A claimed interface with its bulk endpoints. Dropping it releases the interface.
pub struct Channel {
    _interface: nusb::Interface,
    writer: EndpointWrite<Bulk>,
    reader: Option<EndpointRead<Bulk>>,
}

impl Channel {
    /// Sends `data` and waits until the printer has taken all of it.
    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        self.writer.write_all(data)?;
        self.writer.flush()?;
        Ok(())
    }

    /// Reads whatever the printer has sent back, up to `buf.len()` bytes.
    pub fn receive(&mut self, buf: &mut [u8]) -> Result<usize> {
        match self.reader.as_mut() {
            Some(reader) => Ok(reader.read(buf)?),
            None => Ok(0),
        }
    }

    /// How long a read waits for the printer before failing with `TimedOut`.
    pub fn set_read_timeout(&mut self, timeout: Duration) {
        if let Some(reader) = self.reader.as_mut() {
            reader.set_read_timeout(timeout);
        }
    }

    fn reader(&mut self) -> std::io::Result<&mut EndpointRead<Bulk>> {
        self.reader.as_mut().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "interface ini tidak punya endpoint bulk IN",
            )
        })
    }
}

/// Responses as a byte stream; USB packet boundaries are ignored, as in hplip.
impl Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reader()?.read(buf)
    }
}

impl BufRead for Channel {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.reader()?.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        if let Some(reader) = self.reader.as_mut() {
            reader.consume(amount);
        }
    }
}
