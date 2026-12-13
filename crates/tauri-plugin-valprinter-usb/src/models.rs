// Internal argument types are only used by the Android half.
#![cfg_attr(desktop, allow(dead_code))]

use serde::{Deserialize, Serialize};

/// A USB device as Android's `UsbManager` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbDevice {
    /// Path-like name, for example `/dev/bus/usb/001/004`. Stable while plugged in.
    pub device_name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub has_permission: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DeviceList {
    pub devices: Vec<UsbDevice>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceArgs<'a> {
    pub device_name: &'a str,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Granted {
    pub granted: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OpenedFd {
    pub fd: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveArgs<'a> {
    pub path: &'a str,
    pub extension: &'a str,
    pub mime_type: &'a str,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Saved {
    pub location: String,
}
