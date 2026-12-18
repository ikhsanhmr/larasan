//! Logika inti Larasan.
//!
//! Crate ini sengaja tidak bergantung pada Tauri, sehingga seluruh aturan
//! penting (service, port, hosts, virtual host, unduhan, backup) bisa dites
//! tanpa membuka jendela aplikasi.

pub mod backup;
pub mod bootstrap;
pub mod catalog;
pub mod checksum;
pub mod dbinit;
pub mod download;
pub mod engine;
pub mod error;
pub mod hosts;
pub mod instance;
pub mod logs;
pub mod ngrok;
pub mod paths;
pub mod phpini;
pub mod platform;
pub mod ports;
pub mod process;
pub mod procfile;
pub mod profiles;
pub mod quicksite;
pub mod secret;
pub mod ssl;
pub mod state;
pub mod version;
pub mod vhost;

pub use error::{Error, Result};
pub use paths::Layout;
pub use state::{Settings, State};

/// Pembantu untuk tes. Dipakai supaya tes tidak pernah membandingkan path
/// mentah: Windows bisa memberi bentuk kanonik (`\\?\C:\...`, nama panjang)
/// di satu sisi dan nama pendek 8.3 di sisi lain untuk folder yang sama,
/// sedangkan Linux selalu memberi bentuk yang sama. Perbandingan mentah
/// membuat tes hanya benar di Linux.
#[cfg(test)]
pub(crate) mod testutil {
    use std::path::{Path, PathBuf};

    /// Bentuk path yang bisa dibandingkan: kanonik kalau path-nya ada.
    pub fn bentuk(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    /// Apakah dua path menunjuk tempat yang sama.
    pub fn sama_path(kiri: &Path, kanan: &Path) -> bool {
        bentuk(kiri) == bentuk(kanan)
    }
}
