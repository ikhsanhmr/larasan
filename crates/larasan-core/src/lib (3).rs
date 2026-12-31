//! Logika inti Larasan.
//!
//! Crate ini sengaja tidak bergantung pada Tauri, sehingga seluruh aturan
//! penting (service, port, hosts, virtual host, unduhan, backup) bisa dites
//! tanpa membuka jendela aplikasi.

pub mod autostart;
pub mod backup;
pub mod bootstrap;
pub mod bundled;
pub mod catalog;
pub mod cek_linux;
pub mod checksum;
pub mod checksum_bawaan;
pub mod cleanup;
pub mod composer;
pub mod copot;
pub mod dbinit;
pub mod download;
pub mod engine;
pub mod error;
pub mod hosts;
pub mod instance;
pub mod komponen_path;
pub mod logs;
pub mod ngrok;
pub mod paket_hosting;
pub mod paths;
pub mod phpini;
pub mod phpmyadmin;
pub mod platform;
pub mod port_aktif;
pub mod ports;
pub mod postgres;
pub mod process;
pub mod procfile;
pub mod profiles;
pub mod quicksite;
pub mod runtime;
pub mod secret;
pub mod sitefiles;
pub mod sqlsan;
pub mod ssl;
pub mod state;
pub mod update_pesan;
pub mod update_store;
pub mod urutan;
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

    /// Meloloskan penjaga folder aman untuk seluruh proses tes.
    ///
    /// Penjaga itu menilai ACL folder sungguhan, dan folder temp runner
    /// Windows bisa ditulisi pengguna lain. Kalau setiap tes yang hanya ingin
    /// membuka engine ikut dinilai, hasil tes bergantung pada mesin: tes yang
    /// sama lulus di satu runner dan gagal di runner lain. Tes seperti itu
    /// memakai jalan keluar resmi milik aplikasi (`LARASAN_ALLOW_UNSAFE_FOLDER`
    /// =1), disetel sekali per proses.
    ///
    /// Tes yang memang menguji penjaga tidak memakai variabel ini: mereka
    /// memanggil `periksa_folder_aman_dengan` dengan parameter eksplisit,
    /// sehingga jalur menolak dan jalur meloloskan tetap teruji.
    pub fn loloskan_penjaga() {
        static SEKALI: std::sync::Once = std::sync::Once::new();
        SEKALI.call_once(|| {
            std::env::set_var("LARASAN_ALLOW_UNSAFE_FOLDER", "1");
        });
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
        loloskan_penjaga();
        tempfile::Builder::new()
            .prefix("larasan-uji-")
            .tempdir_in(folder_dasar())
            .expect("folder temp di dasar ber-ACL")
    }

    fn folder_dasar() -> &'static Path {
        static DASAR: OnceLock<PathBuf> = OnceLock::new();
        DASAR.get_or_init(|| {
            let unik = format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|delta| delta.as_nanos())
                    .unwrap_or(0)
            );
            // Kalau prosesnya tidak elevated, penjaga tidak berjalan dan ACL
            // ketat justru bisa membuat tes tidak bisa menulis. Jadi ACL hanya
            // disempitkan saat tes memang berjalan dengan hak Administrator.
            #[cfg(not(windows))]
            {
                let dasar = std::env::temp_dir().join(format!("larasan-uji-dasar-{unik}"));
                std::fs::create_dir_all(&dasar).expect("folder dasar tes");
                dasar
            }
            #[cfg(windows)]
            {
                if !crate::platform::is_elevated() {
                    let dasar = std::env::temp_dir().join(format!("larasan-uji-dasar-{unik}"));
                    std::fs::create_dir_all(&dasar).expect("folder dasar tes");
                    return dasar;
                }
                // Folder temp bawaan mewarisi izin longgar dari %TEMP% induk.
                // `/inheritance:r` memutus warisan itu, lalu hasilnya
                // diverifikasi: kalau masih ada ACE warisan yang memberi tulis
                // kepada pengguna lain, folder ini tidak dipakai.
                let calon = std::env::temp_dir().join(format!("larasan-uji-dasar-{unik}"));
                std::fs::create_dir_all(&calon).expect("folder dasar tes");
                sempitkan_acl(&calon);
                if !masih_longgar(&calon) {
                    return calon;
                }
                let _ = std::fs::remove_dir_all(&calon);

                // Cadangan: folder di akar drive tidak mewarisi izin %TEMP%.
                let akar = std::env::temp_dir()
                    .ancestors()
                    .last()
                    .map(|path| path.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("C:\\"));
                let cadangan = akar.join(format!("larasan-uji-dasar-{unik}"));
                std::fs::create_dir_all(&cadangan).expect("folder dasar tes di akar drive");
                sempitkan_acl(&cadangan);
                if masih_longgar(&cadangan) {
                    panic!(
                        "folder uji {} masih bisa ditulisi pengguna lain sesudah /inheritance:r, jadi penjaga folder aman akan menolaknya. Ini masalah helper tes, bukan penjaganya. SDDL-nya: {}",
                        cadangan.display(),
                        sddl_untuk_pesan(&cadangan)
                    );
                }
                cadangan
            }
        })
    }

    /// Isi DACL sebuah folder, untuk pesan galat.
    ///
    /// Kalau verifikasi gagal, ACE mana yang dihitung harus terlihat di log:
    /// tanpa itu penyebabnya hanya bisa ditebak.
    #[cfg(windows)]
    fn sddl_untuk_pesan(folder: &Path) -> String {
        use std::process::Command;

        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        let berkas = std::env::temp_dir().join(format!("larasan-sddl-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&berkas);
        let keluaran = Command::new(&icacls)
            .arg(folder)
            .arg("/save")
            .arg(&berkas)
            .output();
        let teks = match std::fs::read(&berkas) {
            Ok(bytes) => crate::platform::decode_icacls_save(&bytes),
            Err(_) => match keluaran {
                Ok(output) => String::from_utf8_lossy(&output.stderr).to_string(),
                Err(err) => format!("icacls could not be run: {err}"),
            },
        };
        let _ = std::fs::remove_file(&berkas);
        teks.trim().to_string()
    }

    /// Apakah penjaga folder aman masih akan menolak folder ini.
    #[cfg(windows)]
    fn masih_longgar(path: &Path) -> bool {
        // Tidak bisa diperiksa sama sekali (icacls gagal dijalankan): anggap
        // gagal, jangan diam-diam lolos. `Ok(None)` berarti DACL tidak terbaca
        // dan penjaga juga tidak menolaknya, jadi folder uji dianggap lolos.
        match crate::platform::users_can_write(path) {
            Ok(Some(longgar)) => longgar,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// Membuat folder benar-benar bisa ditulisi pengguna lain.
    ///
    /// Dipakai uji penjaga ACL: folder yang harus DITOLAK adalah folder yang
    /// terbukti bisa ditulis grup Users. Tanpa ini, folder uji di runner hanya
    /// mewarisi ACL %TEMP% milik pengguna sendiri, jadi penjaganya benar
    /// meloloskan dan ujinya gagal karena keadaannya tidak pernah disiapkan.
    #[cfg(windows)]
    pub(crate) fn longgarkan_acl(folder: &Path) {
        use std::process::Command;

        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        // SID grup Users, bukan namanya: "Users" diterjemahkan di Windows
        // berbahasa lain. M = modify, cukup untuk menaruh berkas.
        let keluaran = Command::new(&icacls)
            .arg(folder)
            .arg("/grant")
            .arg("*S-1-5-32-545:(OI)(CI)M")
            .output()
            .expect("jalankan icacls");
        assert!(
            keluaran.status.success(),
            "icacls gagal melonggarkan ACL {}: {}",
            folder.display(),
            String::from_utf8_lossy(&keluaran.stderr).trim()
        );
        assert!(
            masih_longgar(folder),
            "folder uji harus benar-benar bisa ditulis pengguna lain: {}",
            folder.display()
        );
    }

    /// Menyisakan Administrator dan SYSTEM saja yang bisa menulis.
    #[cfg(windows)]
    pub(crate) fn sempitkan_acl(folder: &Path) {
        use std::process::Command;

        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        // SID, bukan nama grup: "Administrators" ikut diterjemahkan di Windows
        // berbahasa lain.
        // `/inheritance:r` lebih dulu, baru hak yang diinginkan: tanpa itu ACE
        // warisan dari %TEMP% ("Users" boleh menulis) tetap ada dan penjaga
        // tetap menolak.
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
