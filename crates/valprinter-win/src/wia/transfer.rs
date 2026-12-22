//! The app's end of a WIA transfer. WIA asks for a stream per image and writes the file
//! into it from its own service process, on COM threads of this process.

use std::ffi::c_void;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use windows::Win32::Devices::ImageAcquisition::{
    IWiaTransferCallback, IWiaTransferCallback_Impl, WIA_TRANSFER_MSG_STATUS, WiaTransferParams,
};
use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, S_OK, STG_E_INVALIDFUNCTION};
use windows::Win32::System::Com::{
    ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM,
    STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
};
use windows::core::{BSTR, HRESULT, Ref, Result, implement};

type Buffer = Arc<Mutex<Cursor<Vec<u8>>>>;

/// Collects the images of one transfer.
#[derive(Default, Clone)]
pub struct Receiver {
    images: Arc<Mutex<Vec<Buffer>>>,
}

impl Receiver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn callback(&self) -> IWiaTransferCallback {
        Callback {
            receiver: self.clone(),
        }
        .into()
    }

    /// The first image that holds any data. A flatbed sends one.
    pub fn take_image(&self) -> Option<Vec<u8>> {
        lock(&self.images)
            .drain(..)
            .map(|image| std::mem::take(&mut *lock(&image)).into_inner())
            .find(|image| !image.is_empty())
    }
}

#[implement(IWiaTransferCallback)]
struct Callback {
    receiver: Receiver,
}

impl IWiaTransferCallback_Impl for Callback_Impl {
    fn TransferCallback(&self, _flags: i32, params: *const WiaTransferParams) -> Result<()> {
        if let Some(params) = unsafe { params.as_ref() } {
            // Progress messages come once per band; the rest are worth keeping.
            let level = if params.lMessage == WIA_TRANSFER_MSG_STATUS as i32 {
                log::Level::Debug
            } else {
                log::Level::Info
            };
            log::log!(
                level,
                "WIA message {}: {}%, {} bytes, status 0x{:08X}",
                params.lMessage,
                params.lPercentComplete,
                params.ulTransferredBytes,
                params.hrErrorStatus.0
            );
        }
        // Anything but S_OK cancels the scan.
        Ok(())
    }

    fn GetNextStream(&self, _flags: i32, item: &BSTR, _full_name: &BSTR) -> Result<IStream> {
        log::info!("WIA starts sending {}", String::from_utf16_lossy(item));
        let data = Buffer::default();
        lock(&self.receiver.images).push(data.clone());
        Ok(MemoryStream { data }.into())
    }
}

/// An `IStream` over a growing buffer. The ones Windows offers would need the page, up to
/// 100 MB, copied out again afterwards.
#[implement(IStream)]
struct MemoryStream {
    data: Buffer,
}

impl ISequentialStream_Impl for MemoryStream_Impl {
    fn Read(&self, out: *mut c_void, len: u32, read: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let out = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), len as usize) };
        // Reading from memory cannot fail, it only comes up short at the end.
        let count = lock(&self.data).read(out).unwrap_or(0);
        if let Some(read) = unsafe { read.as_mut() } {
            *read = count as u32;
        }
        S_OK
    }

    fn Write(&self, data: *const c_void, len: u32, written: *mut u32) -> HRESULT {
        if data.is_null() {
            return E_POINTER;
        }
        let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) };
        // Writing past the end grows the buffer.
        let count = lock(&self.data).write(data).unwrap_or(0);
        if let Some(written) = unsafe { written.as_mut() } {
            *written = count as u32;
        }
        S_OK
    }
}

impl IStream_Impl for MemoryStream_Impl {
    /// Drivers go back to the start to complete the header once they know the height.
    fn Seek(&self, offset: i64, origin: STREAM_SEEK, position: *mut u64) -> Result<()> {
        let target = match origin {
            STREAM_SEEK_SET => SeekFrom::Start(offset as u64),
            STREAM_SEEK_CUR => SeekFrom::Current(offset),
            STREAM_SEEK_END => SeekFrom::End(offset),
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let now = lock(&self.data)
            .seek(target)
            .map_err(|_| STG_E_INVALIDFUNCTION)?;
        if let Some(position) = unsafe { position.as_mut() } {
            *position = now;
        }
        Ok(())
    }

    fn SetSize(&self, size: u64) -> Result<()> {
        lock(&self.data).get_mut().resize(size as usize, 0);
        Ok(())
    }

    fn CopyTo(
        &self,
        _to: Ref<IStream>,
        _len: u64,
        _read: *mut u64,
        _written: *mut u64,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _flags: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _offset: u64, _len: u64, _kind: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn UnlockRegion(&self, _offset: u64, _len: u64, _kind: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn Stat(&self, stat: *mut STATSTG, _flags: &STATFLAG) -> Result<()> {
        if stat.is_null() {
            return Err(E_POINTER.into());
        }
        let info = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: lock(&self.data).get_ref().len() as u64,
            ..Default::default()
        };
        unsafe { stat.write(info) };
        Ok(())
    }

    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

/// A panic elsewhere must not turn into one on a COM thread, which would end the app.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
