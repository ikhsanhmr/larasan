//! Tipe error tunggal untuk seluruh logika inti.
//!
//! Aturan proyek: tidak ada `unwrap()`/`expect()` di kode produksi. Setiap
//! kegagalan yang bisa terjadi saat aplikasi dipakai harus menjadi `Error`
//! dengan pesan yang bisa dibaca pengguna.

use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("gagal mengakses {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("konfigurasi tidak valid: {0}")]
    Config(String),

    #[error("port {port} sedang dipakai (PID: {pid})")]
    PortInUse { port: u16, pid: String },

    #[error("service tidak dikenal: {0}")]
    UnknownService(String),

    #[error("service {0} sudah berjalan")]
    AlreadyRunning(String),

    #[error("service {0} belum berjalan")]
    NotRunning(String),

    #[error("checksum SHA-256 tidak cocok untuk {file}: diharapkan {expected}, didapat {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("komponen {0} belum punya checksum resmi di katalog, jadi Larasan menolak memasangnya")]
    ChecksumMissing(String),

    #[error("unduhan gagal: {0}")]
    Download(String),

    #[error("gagal membuka arsip {path}: {reason}")]
    Archive { path: PathBuf, reason: String },

    #[error("butuh hak Administrator: {0}")]
    ElevationRequired(String),

    #[error("proses gagal: {0}")]
    Process(String),

    #[error("{0}")]
    Message(String),
}

impl Error {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    pub fn config(text: impl Into<String>) -> Self {
        Error::Config(text.into())
    }

    pub fn msg(text: impl Into<String>) -> Self {
        Error::Message(text.into())
    }

    pub fn process(text: impl Into<String>) -> Self {
        Error::Process(text.into())
    }
}
