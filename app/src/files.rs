//! The file picked for printing. The webview reads it and sends it over in pieces, because
//! the system's file picker hands files to the page, not to Rust, and on Android a big
//! message in one go is slow.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use valprinter_core::job::{FileInfo, FileSettings, ScanFormat};
use valprinter_core::scan_file;
use valprinter_document::Document;

/// Bigger files are more likely picked by mistake than meant for the printer.
const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Sharp enough for the preview on a high-density screen.
const PREVIEW_DPI: u32 = 110;

const REPLACED: &str = "file ini sudah ditutup. Pilih filenya lagi";

/// One file at a time: starting another drops the one before.
#[derive(Default)]
pub struct Files(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    last_id: u32,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Empty,
    Receiving {
        name: String,
        size: u64,
        bytes: Vec<u8>,
    },
    Open(Arc<OpenFile>),
}

pub struct OpenFile {
    pub name: String,
    pub document: Document,
    pub bytes: Arc<Vec<u8>>,
}

impl Files {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts receiving a file of `size` bytes and returns its id.
    pub fn start(&self, name: String, size: u64) -> Result<u32, String> {
        if size > MAX_BYTES {
            return Err(format!(
                "file ini terlalu besar ({} MB). Batasnya {} MB",
                size / (1024 * 1024),
                MAX_BYTES / (1024 * 1024)
            ));
        }
        let mut slot = self.slot();
        slot.last_id += 1;
        slot.state = State::Receiving {
            name,
            size,
            bytes: Vec::with_capacity(size as usize),
        };
        Ok(slot.last_id)
    }

    /// Adds the next piece, in base64.
    pub fn add(&self, id: u32, piece: &str) -> Result<(), String> {
        let mut slot = self.slot();
        let current = slot.last_id == id;
        match &mut slot.state {
            State::Receiving { size, bytes, .. } if current => {
                STANDARD
                    .decode_vec(piece, bytes)
                    .map_err(|e| format!("file rusak saat dibaca: {e}"))?;
                if bytes.len() as u64 > *size {
                    return Err("file berubah saat dibaca. Pilih filenya lagi".into());
                }
                Ok(())
            }
            _ => Err(REPLACED.into()),
        }
    }

    /// Opens the file once all pieces are in.
    pub fn open(&self, id: u32) -> Result<FileInfo, String> {
        let (name, size, bytes) = {
            let mut slot = self.slot();
            if slot.last_id != id {
                return Err(REPLACED.into());
            }
            match std::mem::take(&mut slot.state) {
                State::Receiving { name, size, bytes } => (name, size, bytes),
                _ => return Err(REPLACED.into()),
            }
        };
        if bytes.len() as u64 != size {
            return Err("file tidak terbaca sampai selesai. Pilih filenya lagi".into());
        }
        self.show(id, name, bytes)
    }

    /// Opens a file the app itself has: printed before, or handed over by another app.
    pub fn insert(&self, name: String, bytes: Vec<u8>) -> Result<FileInfo, String> {
        let id = self.start(name.clone(), bytes.len() as u64)?;
        self.show(id, name, bytes)
    }

    fn show(&self, id: u32, name: String, bytes: Vec<u8>) -> Result<FileInfo, String> {
        let bytes = Arc::new(bytes);
        let size = bytes.len() as u64;
        let document = Document::open(bytes.clone()).map_err(|e| e.to_string())?;
        let info = FileInfo {
            id,
            name: name.clone(),
            kind: document.kind(),
            pages: document.pages(),
            bytes: size,
        };
        log::info!(
            "opened a {:?} of {size} bytes, {} page(s)",
            info.kind,
            info.pages
        );
        let mut slot = self.slot();
        if slot.last_id != id {
            return Err(REPLACED.into());
        }
        slot.state = State::Open(Arc::new(OpenFile {
            name,
            document,
            bytes,
        }));
        Ok(info)
    }

    pub fn get(&self, id: u32) -> Result<Arc<OpenFile>, String> {
        let slot = self.slot();
        match &slot.state {
            State::Open(file) if slot.last_id == id => Ok(file.clone()),
            _ => Err(REPLACED.into()),
        }
    }

    pub fn close(&self, id: u32) {
        let mut slot = self.slot();
        if slot.last_id == id {
            slot.state = State::Empty;
        }
    }
}

/// The sheet for page `number` as a `data:` URL for an `<img>`.
pub fn preview(file: &OpenFile, number: u32, settings: &FileSettings) -> Result<String, String> {
    let sheet = file
        .document
        .preview(number, settings, PREVIEW_DPI)
        .map_err(|e| e.to_string())?;
    let jpeg = scan_file::encode_pixels(&sheet, PREVIEW_DPI, ScanFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use valprinter_core::job::FileKind;

    /// A red 2 × 3 image.
    fn bmp() -> Vec<u8> {
        let mut file =
            b"BM\x4E\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0\x03\0\0\0\x01\0\x18\0".to_vec();
        file.extend([0; 24]);
        for _ in 0..3 {
            file.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        }
        file
    }

    #[test]
    fn a_file_arrives_in_pieces() {
        let files = Files::default();
        let bytes = bmp();
        let id = files.start("foto.bmp".into(), bytes.len() as u64).unwrap();
        for piece in bytes.chunks(30) {
            files.add(id, &STANDARD.encode(piece)).unwrap();
        }
        let info = files.open(id).unwrap();
        assert_eq!(
            (info.kind, info.pages, info.bytes),
            (FileKind::Image, 1, 78)
        );

        let file = files.get(id).unwrap();
        assert_eq!(file.name, "foto.bmp");
        assert_eq!(*file.bytes, bytes);
        let url = preview(&file, 1, &FileSettings::default()).unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"));

        files.close(id);
        assert!(files.get(id).is_err());

        let again = files.insert("foto.bmp".into(), bytes).unwrap();
        assert!(again.id > id && files.get(again.id).is_ok());
    }

    #[test]
    fn a_new_file_replaces_the_one_before() {
        let files = Files::default();
        let old = files.start("lama.pdf".into(), 3).unwrap();
        let new = files.start("baru.pdf".into(), 3).unwrap();
        assert_eq!(files.add(old, "AAAA").unwrap_err(), REPLACED);
        files.add(new, "AAAA").unwrap();
        assert_eq!(files.open(old).unwrap_err(), REPLACED);
        // Closing the old one late does not touch the new one.
        files.close(old);
        assert!(files.open(new).unwrap_err().contains("tidak didukung"));
    }

    #[test]
    fn refuses_what_cannot_be_right() {
        let files = Files::default();
        assert!(files.start("film".into(), MAX_BYTES + 1).is_err());
        let id = files.start("a.pdf".into(), 4).unwrap();
        assert!(files.add(id, "bukan base64!").is_err());
        assert!(files.add(id, "AAAAAAAA").unwrap_err().contains("berubah"));
        let id = files.start("a.pdf".into(), 4).unwrap();
        files.add(id, "AAAA").unwrap();
        assert!(files.open(id).unwrap_err().contains("sampai selesai"));
    }
}
