use serde::de::DeserializeOwned;
use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::{Error, Result, UsbDevice};

pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<UsbHost<R>> {
    Ok(UsbHost(std::marker::PhantomData))
}

/// Desktop stand-in: Windows uses the spooler and WIA instead.
pub struct UsbHost<R: Runtime>(std::marker::PhantomData<fn() -> R>);

impl<R: Runtime> UsbHost<R> {
    pub fn list_devices(&self) -> Result<Vec<UsbDevice>> {
        Err(Error::Unsupported)
    }

    pub fn request_permission(&self, _device_name: &str) -> Result<bool> {
        Err(Error::Unsupported)
    }

    pub fn save_to_shared(
        &self,
        _file: &std::path::Path,
        _extension: &str,
        _mime_type: &str,
    ) -> Result<String> {
        Err(Error::Unsupported)
    }

    pub fn close(&self, _device_name: &str) -> Result<()> {
        Err(Error::Unsupported)
    }
}
