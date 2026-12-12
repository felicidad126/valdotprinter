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
