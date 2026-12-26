//! One backend per platform, all with the same functions.

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(windows, target_os = "android")))]
mod other;
#[cfg(not(any(windows, target_os = "android")))]
pub use other::*;

/// Where saved scans went.
pub struct Saved {
    /// The first file, as the user finds it.
    pub path: String,
    /// What opens it, see `ScanOutcome::open`.
    pub open: Option<String>,
}
