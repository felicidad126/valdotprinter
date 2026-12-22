//! Android USB host access for ValPrinter.
//!
//! Android apps cannot open `/dev/bus/usb` themselves. The Kotlin half of this plugin asks
//! `UsbManager` for permission and opens the device; the Rust half receives the file
//! descriptor and hands it to `nusb`. On desktop every call returns [`Error::Unsupported`].

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;

mod error;
mod models;

pub use error::{Error, Result};
pub use models::{Saved, SharedFile, UsbDevice};

#[cfg(desktop)]
pub use desktop::UsbHost;
#[cfg(mobile)]
pub use mobile::UsbHost;

/// Access to the plugin from an `App`, `AppHandle` or window.
pub trait UsbHostExt<R: Runtime> {
    fn usb_host(&self) -> &UsbHost<R>;
}

impl<R: Runtime, T: Manager<R>> UsbHostExt<R> for T {
    fn usb_host(&self) -> &UsbHost<R> {
        self.state::<UsbHost<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("valprinter-usb")
        .setup(|app, api| {
            #[cfg(mobile)]
            let usb = mobile::init(app, api)?;
            #[cfg(desktop)]
            let usb = desktop::init(app, api)?;
            app.manage(usb);
            Ok(())
        })
        .build()
}
