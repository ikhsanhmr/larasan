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

use crate::download::Fetcher;
use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::runtime::VersiRuntime;
use crate::state::Settings;

/// Nama host phpMyAdmin.
pub const HOST: &str = "phpmyadmin.test";

/// Berkas konfigurasi phpMyAdmin.
pub const CONFIG: &str = "config.inc.php";

/// Halaman daftar rilis resmi phpMyAdmin.
pub const VERSIONS_URL: &str = "https://www.phpmyadmin.net/files/";

/// Versi phpMyAdmin yang bisa dipasang, dari halaman rilis resmi.
///
/// Halaman itu tabel HTML, jadi yang diurai adalah nama berkas unduhannya
/// (`phpMyAdmin-<versi>-all-languages.zip`). Nama itu muncul di tautan dan di
/// kolom unduhan, jadi tetap terbaca kalau tabelnya dirapikan ulang - berbeda
/// dengan mengurai struktur tabelnya.
///
/// Rilis 4.x dan yang lebih lama tidak ditawarkan: Larasan memasang PHP 8, dan
/// phpMyAdmin 4.x tidak jalan di sana, sehingga menawarkannya hanya
/// menghasilkan halaman galat PHP. Rilis 5.x dan sesudahnya diterima apa
/// adanya, supaya versi mayor berikutnya tidak ikut tersaring.
pub fn parse_versions(html: &str) -> Vec<VersiRuntime> {
    let penanda = "phpMyAdmin-";
    let akhiran = "-all-languages.zip";
    let mut hasil: Vec<VersiRuntime> = Vec::new();
    let mut sisa = html;
    while let Some(posisi) = sisa.find(penanda) {
        let setelah = &sisa[posisi + penanda.len()..];
        sisa = setelah;
        let Some(ujung) = setelah.find(akhiran) else {
            continue;
        };
        let versi = &setelah[..ujung];
        let versi_ok = !versi.is_empty()
            && versi.starts_with(|c: char| c.is_ascii_digit())
            && versi
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
            && versi
                .split('.')
                .next()
                .and_then(|mayor| mayor.parse::<u32>().ok())
                .is_some_and(|mayor| mayor >= 5);
        if !versi_ok {
            continue;
        }
        if hasil.iter().any(|satu| satu.versi == versi) {
            continue;
        }
        let url = format!(
            "https://files.phpmyadmin.net/phpMyAdmin/{versi}/phpMyAdmin-{versi}-all-languages.zip"
        );
        let prarilis = ["-rc", "-beta", "-alpha"]
            .iter()
            .any(|tanda| versi.contains(tanda));
        hasil.push(VersiRuntime {
            versi: versi.to_string(),
            checksum_url: Some(format!("{url}.sha256")),
            catatan: if prarilis {
                Some("Pre-release: this is not the stable release.".to_string())
            } else {
                None
            },
            url,
        });
    }
    // compare_rilis, bukan compare_versions: "5.2.0-rc1" harus di bawah
    // "5.2.0", dan compare_versions membacanya sebagai [5, 2, 0, 1].
    hasil.sort_by(|a, b| crate::version::compare_rilis(&b.versi, &a.versi));
    hasil
}

/// Mengambil daftar versi phpMyAdmin yang bisa dipasang.
///
/// Daftar kosong dilaporkan sebagai galat, bukan dikembalikan apa adanya:
/// layar kosong tanpa penjelasan membuat pengguna mengira phpMyAdmin tidak
/// punya rilis sama sekali.
pub fn daftar_versi(fetcher: &dyn Fetcher) -> Result<Vec<VersiRuntime>> {
    let teks = fetcher.fetch_text(VERSIONS_URL)?;
    let daftar = parse_versions(&teks);
    if daftar.is_empty() {
        return Err(Error::Download(format!(
            "phpmyadmin.net listed no phpMyAdmin release at {VERSIONS_URL}"
        )));
    }
    Ok(daftar)
}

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

    const HALAMAN_RILIS: &str = r#"
      <a href="/files/5.2.3/">phpMyAdmin-5.2.3-all-languages.zip</a>
      <a href="/files/5.2.2/">phpMyAdmin-5.2.2-all-languages.zip</a>
      <a href="/files/5.2.0/">phpMyAdmin-5.2.0-all-languages.zip</a>
      <a href="/files/5.2.0-rc1/">phpMyAdmin-5.2.0-rc1-all-languages.zip</a>
      <a href="/files/4.9.11/">phpMyAdmin-4.9.11-all-languages.zip</a>
      <a href="/files/5.2.3/phpMyAdmin-5.2.3-english.zip">english only</a>
    "#;

    #[test]
    fn daftar_rilis_diurai_dari_nama_berkas_unduhan() {
        let daftar = parse_versions(HALAMAN_RILIS);
        let versi: Vec<&str> = daftar.iter().map(|satu| satu.versi.as_str()).collect();
        assert_eq!(
            versi,
            vec!["5.2.3", "5.2.2", "5.2.0", "5.2.0-rc1"],
            "terbaru di atas, dan 4.x tidak ditawarkan karena tidak jalan di PHP 8"
        );
        assert_eq!(
            daftar[0].url,
            "https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip"
        );
        assert_eq!(
            daftar[0].checksum_url.as_deref(),
            Some("https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip.sha256")
        );
        assert!(daftar[0].catatan.is_none(), "5.2.3 rilis stabil");
        assert!(
            daftar[3]
                .catatan
                .as_deref()
                .unwrap_or_default()
                .contains("Pre-release"),
            "5.2.0-rc1 harus disebut prarilis: {:?}",
            daftar[3].catatan
        );
        assert!(
            !versi.contains(&"4.9.11"),
            "4.x tidak boleh ditawarkan: {versi:?}"
        );
    }

    #[test]
    fn versi_mayor_berikutnya_tidak_ikut_tersaring() {
        let html = r#"<a href="/files/6.0.0/">phpMyAdmin-6.0.0-all-languages.zip</a>"#;
        let daftar = parse_versions(html);
        assert_eq!(
            daftar
                .iter()
                .map(|satu| satu.versi.as_str())
                .collect::<Vec<_>>(),
            vec!["6.0.0"],
            "penyaring hanya membuang 4.x dan yang lebih lama"
        );
    }

    #[test]
    fn halaman_rilis_yang_berubah_bentuk_tidak_menawarkan_apa_pun() {
        assert!(parse_versions("<html><body>no releases</body></html>").is_empty());
        assert!(parse_versions("").is_empty());
    }

    #[test]
    fn daftar_versi_kosong_dilaporkan() {
        struct Kosong;
        impl Fetcher for Kosong {
            fn fetch(&self, url: &str, _dest: &Path) -> Result<()> {
                Err(Error::Download(format!("{url} tidak boleh diunduh")))
            }
            fn fetch_text(&self, _url: &str) -> Result<String> {
                Ok("<html></html>".to_string())
            }
        }
        let pesan = daftar_versi(&Kosong)
            .expect_err("daftar kosong harus jadi galat")
            .to_string();
        assert!(pesan.contains("no phpMyAdmin release"), "{pesan}");
        assert!(pesan.contains("phpmyadmin.net"), "{pesan}");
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
