use serde::de::DeserializeOwned;
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

use crate::models::{DeviceArgs, DeviceList, Granted, MaybeShared, OpenArgs, OpenedFd, SaveArgs};
use crate::{Error, Result, Saved, SharedFile, UsbDevice};

pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<UsbHost<R>> {
    #[cfg(target_os = "android")]
    let handle =
        api.register_android_plugin("io.github.felicidad126.valprinter.usb", "UsbHostPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = {
        let _ = api;
        return Err(Error::Unsupported);
    };
    Ok(UsbHost(handle))
}

/// Android USB host API. Every call blocks until Android answers; the permission request
/// waits for the user, so call it from a worker thread.
pub struct UsbHost<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> UsbHost<R> {
    pub fn list_devices(&self) -> Result<Vec<UsbDevice>> {
        let list: DeviceList = self.0.run_mobile_plugin("listDevices", ())?;
        Ok(list.devices)
    }

    /// Shows Android's "Allow ValPrinter to access…" dialog if needed. Returns whether access
    /// was granted.
    pub fn request_permission(&self, device_name: &str) -> Result<bool> {
        let answer: Granted = self
            .0
            .run_mobile_plugin("requestPermission", DeviceArgs { device_name })?;
        Ok(answer.granted)
    }

    /// Opens the device and returns a duplicate of its usbfs file descriptor, owned by Rust.
    /// The Kotlin side keeps its connection open until [`UsbHost::close`].
    #[cfg(target_os = "android")]
    pub fn open_fd(&self, device_name: &str) -> Result<std::os::fd::OwnedFd> {
        use std::os::fd::BorrowedFd;

        let opened: OpenedFd = self
            .0
            .run_mobile_plugin("openDevice", DeviceArgs { device_name })?;
        if opened.fd < 0 {
            return Err(Error::PermissionDenied(device_name.to_string()));
        }
        // SAFETY: the fd belongs to a UsbDeviceConnection that stays open until `close`;
        // we only borrow it long enough to duplicate it.
        let borrowed = unsafe { BorrowedFd::borrow_raw(opened.fd) };
        Ok(borrowed.try_clone_to_owned()?)
    }

    /// Moves `file` into shared storage (`Pictures/ValPrinter` for images,
    /// `Download/ValPrinter` otherwise) under a name with the local date and time, and
    /// returns where the user will find it. `file` is deleted either way.
    pub fn save_to_shared(
        &self,
        file: &std::path::Path,
        extension: &str,
        mime_type: &str,
    ) -> Result<Saved> {
        Ok(self.0.run_mobile_plugin(
            "saveToShared",
            SaveArgs {
                path: &file.to_string_lossy(),
                extension,
                mime_type,
            },
        )?)
    }

    /// Shows a file from [`Saved::uri`] in another app.
    pub fn open_uri(&self, uri: &str) -> Result<()> {
        let _: serde::de::IgnoredAny = self.0.run_mobile_plugin("openUri", OpenArgs { uri })?;
        Ok(())
    }

    /// The file another app shared with this one, once.
    pub fn take_shared_file(&self) -> Result<Option<SharedFile>> {
        let shared: MaybeShared = self.0.run_mobile_plugin("takeSharedFile", ())?;
        Ok(shared
            .path
            .zip(shared.name)
            .map(|(path, name)| SharedFile { name, path }))
    }

    pub fn close(&self, device_name: &str) -> Result<()> {
        let _: serde::de::IgnoredAny = self
            .0
            .run_mobile_plugin("closeDevice", DeviceArgs { device_name })?;
        Ok(())
    }
}
