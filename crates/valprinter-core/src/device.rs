//! USB identity of the supported printer.

use serde::{Deserialize, Serialize};

/// HP's USB vendor id.
pub const HP_VENDOR_ID: u16 = 0x03f0;

/// Product id reported by the DeskJet 2300 series, which includes the Ink Advantage 2335.
///
/// To confirm on real hardware during the M0 spike (`lsusb -v -d 03f0:`); listed as an open
/// question in the PRD.
pub const DESKJET_2300_PRODUCT_ID: u16 = 0x3654;

/// Whether Windows means the DeskJet 2300 by `name`. HP's driver package is not consistent:
/// on a real 2335 the print queue is "HP DeskJet 2300 series", its driver "HP DJ 2300 series
/// PCL-3" and the WIA scanner "HP DJ 2300 series (USB)".
pub fn is_windows_name(name: &str) -> bool {
    let name = name.to_uppercase();
    name.contains("2300") && (name.contains("DESKJET") || name.contains("DJ "))
}

/// USB interface triples (class, subclass, protocol) the printer exposes.
pub mod interface {
    /// Bidirectional printer class: the print channel.
    pub const PRINTER: (u8, u8, u8) = (0x07, 0x01, 0x02);
    /// HP vendor-specific interface carrying LEDM (HTTP-like) traffic, used for scanning.
    pub const HP_LEDM: (u8, u8, u8) = (0xff, 0xcc, 0x00);
}

/// Returns true for the printers this build supports.
pub fn is_supported(vendor_id: u16, product_id: u16) -> bool {
    vendor_id == HP_VENDOR_ID && product_id == DESKJET_2300_PRODUCT_ID
}

/// What the app knows about the printer right now. Sent to the UI as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrinterStatus {
    /// No supported printer is plugged in.
    NotFound,
    /// Plugged in, but Android has not granted USB access yet.
    NeedsPermission { device_name: String },
    /// Installed in Windows, but jobs would wait in its queue instead of printing: the
    /// printer is unplugged, switched off, set to work offline, or the queue is paused.
    /// `reason` is for the user.
    Offline { name: String, reason: String },
    /// Ready to print. `detail` says what the printer is connected through (the Windows port
    /// and driver), `scan` whether scanning is available on this device too, and
    /// `scan_problem` why it is not.
    Ready {
        name: String,
        connection: Connection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        scan: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scan_problem: Option<String>,
    },
    /// The platform cannot talk to the printer at all (for example a desktop OS other than
    /// Windows in Phase 1).
    Unsupported { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    /// Windows print queue fed with ready-made printer language; scanning through WIA.
    WindowsSpooler,
    /// Direct USB through Android's USB host API and `nusb`.
    AndroidUsbHost,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_deskjet_2300() {
        assert!(is_supported(0x03f0, 0x3654));
        assert!(!is_supported(0x03f0, 0x0001));
        assert!(!is_supported(0x04a9, 0x3654));
    }

    #[test]
    fn recognises_the_names_windows_uses() {
        for name in [
            "HP DeskJet 2300 series",
            "HP DeskJet 2300 series (Copy 1)",
            "HP DJ 2300 series PCL-3",
            "HP DJ 2300 series (USB)",
        ] {
            assert!(is_windows_name(name), "{name}");
        }
        for name in [
            "HP DeskJet 2700 series",
            "Canon LiDE 2300",
            "HP LaserJet 2300",
        ] {
            assert!(!is_windows_name(name), "{name}");
        }
    }

    #[test]
    fn status_serialises_with_state_tag() {
        let status = PrinterStatus::Ready {
            name: "DeskJet 2300 series".into(),
            connection: Connection::WindowsSpooler,
            detail: Some("Port USB001".into()),
            scan: true,
            scan_problem: None,
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["state"], "ready");
        assert_eq!(json["connection"], "windows_spooler");
        assert_eq!(
            serde_json::from_value::<PrinterStatus>(json).unwrap(),
            status
        );
    }
}
