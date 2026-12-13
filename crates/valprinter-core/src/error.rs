use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    /// A part of the pipeline that is planned but not written yet. The string names the
    /// milestone from the PRD roadmap, so the UI can say when it lands.
    #[error("{feature} belum tersedia (milestone {milestone})")]
    NotImplemented {
        feature: &'static str,
        milestone: &'static str,
    },

    #[error("raster tidak valid: {0}")]
    InvalidRaster(String),

    #[error("pengaturan tidak valid: {0}")]
    InvalidSettings(String),

    #[error("scanner sedang sibuk ({0}). Tunggu sebentar lalu coba lagi.")]
    ScannerBusy(String),

    #[error("scan gagal: {0}")]
    Scan(String),

    #[error("komunikasi dengan printer gagal: {0}")]
    Io(#[from] std::io::Error),
}
