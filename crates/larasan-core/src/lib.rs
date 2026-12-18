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
    use std::sync::OnceLock;

    /// Bentuk path yang bisa dibandingkan: kanonik kalau path-nya ada.
    pub fn bentuk(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    /// Apakah dua path menunjuk tempat yang sama.
    pub fn sama_path(kiri: &Path, kanan: &Path) -> bool {
        bentuk(kiri) == bentuk(kanan)
    }

    /// Folder temp untuk tes yang membuka engine.
    ///
    /// `tempfile::tempdir()` memakai folder temp bawaan sistem, dan di Windows
    /// folder itu bisa ditulisi pengguna lain (runner CI berjalan sebagai
    /// Administrator dengan `%TEMP%` yang mewarisi izin longgar). Penjaga
    /// folder aman menolak kondisi itu, dan memang seharusnya menolak.
    ///
    /// Jadi tes menyiapkan sendiri kondisi yang sah: satu folder dasar per
    /// proses dengan ACL hanya Administrator dan SYSTEM, lalu setiap tes
    /// membuat subfolder di dalamnya yang mewarisi ACL tersebut. ACL disetel
    /// sekali per proses, bukan sekali per tes, supaya `icacls` tidak dipanggil
    /// puluhan kali.
    pub fn tempdir_aman() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("larasan-uji-")
            .tempdir_in(folder_dasar())
            .expect("folder temp di dasar ber-ACL")
    }

    fn folder_dasar() -> &'static Path {
        static DASAR: OnceLock<PathBuf> = OnceLock::new();
        DASAR.get_or_init(|| {
            let dasar = std::env::temp_dir().join(format!(
                "larasan-uji-dasar-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|delta| delta.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&dasar).expect("folder dasar tes");
            // Kalau prosesnya tidak elevated, penjaga tidak berjalan dan ACL
            // ketat justru bisa membuat tes tidak bisa menulis. Jadi ACL hanya
            // disempitkan saat tes memang berjalan dengan hak Administrator.
            #[cfg(windows)]
            if crate::platform::is_elevated() {
                sempitkan_acl(&dasar);
            }
            dasar
        })
    }

    /// Menyisakan Administrator dan SYSTEM saja yang bisa menulis.
    #[cfg(windows)]
    fn sempitkan_acl(folder: &Path) {
        use std::process::Command;

        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        // SID, bukan nama grup: "Administrators" ikut diterjemahkan di Windows
        // berbahasa lain.
        let keluaran = Command::new(&icacls)
            .arg(folder)
            .arg("/inheritance:r")
            .arg("/grant:r")
            .arg("*S-1-5-32-544:(OI)(CI)F")
            .arg("*S-1-5-18:(OI)(CI)F")
            .output()
            .expect("jalankan icacls");
        assert!(
            keluaran.status.success(),
            "icacls gagal menyempitkan ACL {}: {}",
            folder.display(),
            String::from_utf8_lossy(&keluaran.stderr).trim()
        );
    }
}
