//! Tipe error tunggal untuk seluruh logika inti.
//!
//! Aturan proyek: tidak ada `unwrap()`/`expect()` di kode produksi. Setiap
//! kegagalan yang bisa terjadi saat aplikasi dipakai harus menjadi `Error`
//! dengan pesan yang bisa dibaca pengguna.

use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid configuration: {0}")]
    Config(String),

    /// Berkas state ditulis Larasan yang lebih baru, atau memakai nomor schema
    /// yang tidak dikenal versi ini. Dibedakan dari galat lain karena
    /// pemulihannya bukan "mulai dari pengaturan bawaan": berkasnya benar, yang
    /// salah adalah versi aplikasinya.
    #[error("{0}")]
    Schema(String),

    /// Berkas pengaturan (state.json) tidak bisa dipakai dan tidak ada cadangan
    /// yang terbaca. Dibedakan dari galat lain karena hanya galat seperti ini
    /// yang pemulihannya "mulai dari pengaturan bawaan": berkasnya sendiri yang
    /// tidak terbaca, jadi mengganti namanya menyelesaikan masalahnya.
    #[error(
        "state at {path} is corrupt and was not overwritten ({sebab}). Fix or move that file first"
    )]
    StateRusak { path: PathBuf, sebab: String },

    #[error("port {port} is already in use (PID: {pid})")]
    PortInUse { port: u16, pid: String },

    #[error("unknown service: {0}")]
    UnknownService(String),

    #[error("service {0} is already running")]
    AlreadyRunning(String),

    #[error("service {0} is not running")]
    NotRunning(String),

    #[error("SHA-256 checksum mismatch for {file}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("component {0} has no published checksum, so Larasan refuses to install it")]
    ChecksumMissing(String),

    #[error("download failed: {0}")]
    Download(String),

    #[error("failed to open archive {path}: {reason}")]
    Archive { path: PathBuf, reason: String },

    #[error("needs Administrator rights: {0}")]
    ElevationRequired(String),

    #[error("process error: {0}")]
    Process(String),

    #[error("{0}")]
    Message(String),
}

impl Error {
    /// Teks galat tanpa awalan jenisnya ("process error:", "invalid
    /// configuration:", "download failed:"). Dipakai tempat yang menampilkan
    /// sebabnya saja kepada pengguna, mis. catatan Apache di layar; awalan itu
    /// menerangkan galat ke pengembang, bukan ke pengguna.
    pub fn pesan_murni(&self) -> String {
        match self {
            Error::Process(teks)
            | Error::Config(teks)
            | Error::Schema(teks)
            | Error::Message(teks) => teks.clone(),
            lain => lain.to_string(),
        }
    }

    /// Apakah galat ini soal versi/schema berkas state.
    pub fn soal_schema(&self) -> bool {
        matches!(self, Error::Schema(_))
    }

    /// Apa yang boleh ditawarkan layar gagal buka untuk galat ini.
    ///
    /// Menawarkan "mulai dengan pengaturan bawaan" untuk galat yang bukan soal
    /// berkas pengaturan berarti menawarkan kehilangan pengaturan tanpa
    /// menyelesaikan masalahnya: izin folder data yang salah tidak berubah
    /// dengan mengganti nama state.json.
    pub fn pemulihan(&self) -> Pemulihan {
        match self {
            Error::Schema(_) => Pemulihan::VersiLebihBaru,
            Error::StateRusak { .. } => Pemulihan::PengaturanBawaan,
            _ => Pemulihan::TidakAda,
        }
    }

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

/// Cara sebuah kegagalan pembukaan bisa dipulihkan, dari sudut pandang layar
/// gagal buka.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pemulihan {
    /// Bukan soal berkas pengaturan: pengaturan bawaan tidak akan menolong.
    TidakAda,
    /// Berkas pengaturan tidak terbaca: mulai dari pengaturan bawaan masuk akal.
    PengaturanBawaan,
    /// Berkas ditulis Larasan yang lebih baru: yang benar adalah versi barunya,
    /// bukan pengaturan bawaan.
    VersiLebihBaru,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hanya galat yang benar-benar soal berkas pengaturan yang menawarkan
    /// pengaturan bawaan.
    ///
    /// Izin folder data yang salah tidak berubah dengan mengganti nama
    /// state.json, jadi menawarkan tombol itu di sana hanya menghilangkan
    /// pengaturan pengguna.
    #[test]
    fn pemulihan_hanya_untuk_galat_berkas_pengaturan() {
        assert_eq!(
            Error::StateRusak {
                path: PathBuf::from("state.json"),
                sebab: "not json".to_string(),
            }
            .pemulihan(),
            Pemulihan::PengaturanBawaan
        );
        assert_eq!(
            Error::Schema("newer schema".to_string()).pemulihan(),
            Pemulihan::VersiLebihBaru,
            "berkas versi lebih baru bukan alasan untuk pengaturan bawaan"
        );
        for galat in [
            Error::io(
                "data",
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            ),
            Error::config("something else"),
            Error::process("service failed"),
            Error::Message("lain".to_string()),
        ] {
            assert_eq!(
                galat.pemulihan(),
                Pemulihan::TidakAda,
                "galat ini bukan soal berkas pengaturan: {galat}"
            );
        }
    }
}
