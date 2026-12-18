//! phpMyAdmin: vhost, config.inc.php, dan cara membukanya.
//!
//! phpMyAdmin dipasang sebagai komponen biasa (`bin/phpmyadmin/<versi>`), jadi
//! ia bukan situs di `www`. Supaya bisa dibuka seperti situs, Larasan membuat
//! satu vhost `phpmyadmin.test` yang menunjuk folder komponen itu, memakai
//! jalur vhost dan hosts yang sama dengan situs lain.
//!
//! config.inc.php hanya memuat host dan port MySQL. Tidak ada kredensial di
//! sana: berkas itu ada di folder aplikasi dan bisa dibaca siapa pun yang bisa
//! membaca folder itu, sedangkan pengguna bisa masuk sendiri.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::state::Settings;

/// Nama host phpMyAdmin.
pub const HOST: &str = "phpmyadmin.test";

/// Berkas konfigurasi phpMyAdmin.
pub const CONFIG: &str = "config.inc.php";

/// Folder phpMyAdmin yang terpasang, kalau ada.
pub fn terpasang(layout: &Layout) -> Option<PathBuf> {
    let component = layout.component_dir("phpmyadmin");
    let entries = std::fs::read_dir(&component).ok()?;
    let mut calon: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join("index.php").is_file())
        .collect();
    // Versi terbaru dulu, supaya dua versi terpasang tidak ambigu.
    calon.sort();
    calon.pop()
}

/// Isi `config.inc.php` untuk satu port MySQL.
pub fn isi_config(port: u16) -> String {
    format!(
        "<?php\n\
// Dibuat oleh Larasan. Berkas ini ditulis ulang kalau port MySQL berubah.\n\
// Tidak ada kredensial di sini: masuk lewat halaman phpMyAdmin.\n\
$i = 0;\n\
$i++;\n\
$cfg['Servers'][$i]['host'] = '127.0.0.1';\n\
$cfg['Servers'][$i]['port'] = '{port}';\n\
$cfg['Servers'][$i]['auth_type'] = 'cookie';\n\
$cfg['Servers'][$i]['AllowNoPassword'] = false;\n"
    )
}

/// Menulis `config.inc.php` di folder phpMyAdmin, hanya kalau isinya berbeda.
///
/// Hasilnya `true` kalau berkas benar-benar ditulis. Port MySQL yang diubah
/// pengguna ikut terbawa saat phpMyAdmin dibuka lagi, tanpa menimpa berkas yang
/// isinya sudah benar.
pub fn pastikan_config(dir: &Path, port: u16) -> Result<bool> {
    let path = dir.join(CONFIG);
    let isi = isi_config(port);
    if let Ok(lama) = std::fs::read_to_string(&path) {
        if lama == isi {
            return Ok(false);
        }
    }
    std::fs::write(&path, isi).map_err(|err| Error::io(&path, err))?;
    Ok(true)
}

/// Alamat phpMyAdmin untuk pengaturan sekarang.
pub fn url(settings: &Settings) -> String {
    if settings.http_port == 80 {
        format!("http://{HOST}")
    } else {
        format!("http://{HOST}:{}", settings.http_port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tempdir_aman;

    fn layout_uji() -> (tempfile::TempDir, Layout) {
        let dir = tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        (dir, layout)
    }

    #[test]
    fn config_memuat_host_dan_port_tanpa_kredensial() {
        let isi = isi_config(3307);
        assert!(isi.contains("'host'] = '127.0.0.1'"), "{isi}");
        assert!(isi.contains("'port'] = '3307'"), "{isi}");
        assert!(isi.contains("'auth_type'] = 'cookie'"), "{isi}");
        // Yang dilarang adalah nilai kredensial, bukan nama opsi: kunci
        // AllowNoPassword justru memastikan phpMyAdmin tidak menerima akun
        // tanpa sandi.
        for terlarang in [
            "$cfg['Servers'][$i]['user']",
            "$cfg['Servers'][$i]['password']",
            "$cfg['Servers'][$i]['passwd']",
        ] {
            assert!(
                !isi.contains(terlarang),
                "config tidak boleh memuat kredensial ({terlarang}): {isi}"
            );
        }
        assert!(isi.contains("AllowNoPassword"), "{isi}");
    }

    #[test]
    fn config_ditulis_ulang_hanya_kalau_port_berubah() {
        let (_dir, layout) = layout_uji();
        let folder = layout.component_dir("phpmyadmin").join("5.2.1");
        std::fs::create_dir_all(&folder).expect("folder");
        assert!(pastikan_config(&folder, 3306).expect("tulis pertama"));
        assert!(
            !pastikan_config(&folder, 3306).expect("tulis kedua"),
            "isi yang sama tidak boleh ditulis ulang"
        );
        assert!(pastikan_config(&folder, 3307).expect("port berubah"));
        let isi = std::fs::read_to_string(folder.join(CONFIG)).expect("isi");
        assert!(isi.contains("'port'] = '3307'"), "{isi}");
    }

    #[test]
    fn terpasang_memilih_folder_yang_berisi_index_php() {
        let (_dir, layout) = layout_uji();
        let dasar = layout.component_dir("phpmyadmin");
        std::fs::create_dir_all(dasar.join("5.2.0")).expect("folder lama");
        std::fs::create_dir_all(dasar.join("5.2.1")).expect("folder baru");
        assert!(
            terpasang(&layout).is_none(),
            "folder tanpa index.php bukan phpMyAdmin"
        );
        std::fs::write(dasar.join("5.2.0").join("index.php"), "<?php").expect("index lama");
        std::fs::write(dasar.join("5.2.1").join("index.php"), "<?php").expect("index baru");
        let terpilih = terpasang(&layout).expect("harus terdeteksi");
        assert!(terpilih.ends_with("5.2.1"), "{terpilih:?}");
    }

    #[test]
    fn url_mengikuti_port_http() {
        let delapan_puluh = Settings {
            http_port: 80,
            ..Settings::default()
        };
        assert_eq!(url(&delapan_puluh), "http://phpmyadmin.test");
        let delapan_ribu = Settings {
            http_port: 8080,
            ..Settings::default()
        };
        assert_eq!(url(&delapan_ribu), "http://phpmyadmin.test:8080");
    }
}
