//! Menjalankan Composer untuk satu situs.
//!
//! Hanya atas perintah: tidak ada jalur yang menjalankan Composer sendiri,
//! karena `composer install` menulis ke folder situs dan mengunduh paket.
//!
//! Composer selalu dijalankan dengan `--no-scripts`: aplikasi berjalan
//! sebagai Administrator, dan skrip proyek di composer.json bisa berisi
//! perintah apa pun.
//!
//! Keluaran Composer ditulis apa adanya ke `logs/<situs>.log`. Pesan galat
//! Composer panjang dan spesifik (paket yang bentrok, versi PHP yang tidak
//! cocok, ekstensi yang hilang); meringkasnya justru menghilangkan penyebabnya.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::download::Fetcher;
use crate::error::{Error, Result};
use crate::paths::Layout;

/// Perintah Composer yang bisa dijalankan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aksi {
    Install,
    Update,
}

impl Aksi {
    pub fn dari_teks(teks: &str) -> Result<Self> {
        match teks.trim().to_ascii_lowercase().as_str() {
            "install" => Ok(Aksi::Install),
            "update" => Ok(Aksi::Update),
            lain => Err(Error::config(format!(
                "{lain} is not a Composer action; use install or update"
            ))),
        }
    }

    fn nama(self) -> &'static str {
        match self {
            Aksi::Install => "install",
            Aksi::Update => "update",
        }
    }
}

/// Hasil satu kali menjalankan Composer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComposerReport {
    pub site: String,
    pub action: String,
    pub success: bool,
    /// Kode keluar proses, kalau ada.
    pub exit_code: Option<i32>,
    /// Berkas log yang menerima seluruh keluaran.
    pub log_path: String,
    /// Apakah catatan "skrip proyek dilewati" benar-benar tertulis di log.
    /// Kalau false, kalimat di UI tidak boleh menunjuk berkas log: catatannya
    /// tidak ada di sana.
    pub note_written: bool,
}

/// Indeks versi resmi Composer.
///
/// getcomposer.org menerbitkan daftar versi beserta jalur unduhannya dalam
/// satu berkas JSON, jadi versi yang ditawarkan tidak ditulis di kode dan
/// tidak menua sendiri.
pub const VERSIONS_URL: &str = "https://getcomposer.org/versions";

/// Saluran rilis Composer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Saluran {
    Stable,
    Preview,
}

/// Satu versi Composer yang bisa dipasang.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersiTersedia {
    pub versi: String,
    pub url: String,
    /// Berkas checksum resmi di samping phar-nya.
    pub checksum_url: Option<String>,
    pub saluran: Saluran,
    /// Yang perlu dilihat pengguna sebelum memasang versi ini.
    pub catatan: Option<String>,
}

/// Mengurai `https://getcomposer.org/versions`.
///
/// Bentuk berkasnya `{"stable": [...], "preview": [...]}`, setiap entri
/// membawa `path`, `version`, dan `min_php_version`. Stable selalu di atas
/// preview: versi preview bisa lebih tinggi nomornya, dan menaruhnya di atas
/// membuat pengguna memilih rilis uji tanpa sadar.
pub fn parse_versions(json: &str) -> Vec<VersiTersedia> {
    #[derive(Deserialize)]
    struct Entri {
        path: String,
        version: String,
        #[serde(default)]
        min_php_version: Option<String>,
    }
    #[derive(Deserialize)]
    struct Indeks {
        #[serde(default)]
        stable: Vec<Entri>,
        #[serde(default)]
        preview: Vec<Entri>,
    }

    let indeks: Indeks = match serde_json::from_str(json) {
        Ok(indeks) => indeks,
        Err(_) => return Vec::new(),
    };

    let ubah = |daftar: Vec<Entri>, saluran: Saluran| -> Vec<VersiTersedia> {
        let mut hasil: Vec<VersiTersedia> = Vec::new();
        for entri in daftar {
            let versi = entri.version.trim().to_string();
            if versi.is_empty() {
                continue;
            }
            let jalur = entri.path.trim();
            if jalur.is_empty() {
                continue;
            }
            let jalur = if jalur.starts_with('/') {
                jalur.to_string()
            } else {
                format!("/{jalur}")
            };
            let url = format!("https://getcomposer.org{jalur}");
            let mut catatan: Vec<String> = Vec::new();
            if saluran == Saluran::Preview {
                catatan.push("Preview channel: this is not the stable release.".to_string());
            }
            if let Some(min) = entri
                .min_php_version
                .as_deref()
                .map(str::trim)
                .filter(|min| !min.is_empty())
            {
                catatan.push(format!("Needs PHP {min} or newer."));
            }
            hasil.push(VersiTersedia {
                checksum_url: Some(format!("{url}.sha256sum")),
                catatan: if catatan.is_empty() {
                    None
                } else {
                    Some(catatan.join(" "))
                },
                versi,
                url,
                saluran,
            });
        }
        hasil.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
        hasil
    };

    let mut hasil = ubah(indeks.stable, Saluran::Stable);
    for satu in ubah(indeks.preview, Saluran::Preview) {
        if !hasil.iter().any(|ada| ada.versi == satu.versi) {
            hasil.push(satu);
        }
    }
    hasil
}

/// Versi Composer yang terpasang lewat Larasan, terbaru lebih dulu.
///
/// Folder versi tanpa composer.phar tidak dihitung: itu sisa pemasangan yang
/// gagal, dan menawarkannya sebagai terpasang membuat tombol Composer
/// menjalankan berkas yang tidak ada.
pub fn versi_terpasang(layout: &Layout) -> Vec<String> {
    let dasar = layout.component_dir("composer");
    let mut hasil: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dasar) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.is_dir() && dir.join("composer.phar").is_file() {
                hasil.push(entry.file_name().to_string_lossy().to_string());
            }
        }
    }
    hasil.sort_by(|a, b| crate::version::compare_versions(b, a));
    hasil
}

/// composer.phar yang akan dipakai: versi terpasang terbaru.
pub fn berkas_terpasang(layout: &Layout) -> Option<(String, PathBuf)> {
    let versi = versi_terpasang(layout).into_iter().next()?;
    let path = layout
        .component_version_dir("composer", &versi)
        .join("composer.phar");
    Some((versi, path))
}

/// Mengambil daftar versi yang bisa dipasang dari getcomposer.org.
///
/// Daftar kosong dilaporkan sebagai galat, bukan dikembalikan apa adanya:
/// layar yang kosong tanpa penjelasan membuat pengguna mengira Composer tidak
/// punya rilis sama sekali.
pub fn daftar_versi(fetcher: &dyn Fetcher) -> Result<Vec<VersiTersedia>> {
    let teks = fetcher.fetch_text(VERSIONS_URL)?;
    let daftar = parse_versions(&teks);
    if daftar.is_empty() {
        return Err(Error::Download(format!(
            "getcomposer.org returned no Composer version at {VERSIONS_URL}"
        )));
    }
    Ok(daftar)
}

/// Perintah yang akan dijalankan: php.exe dari versi PHP aktif, dengan
/// composer.phar dan aksinya.
///
/// Menolak lebih dulu dengan pesan yang jelas kalau Composer belum terpasang
/// atau situsnya tidak punya composer.json; menjalankan php tanpa keduanya
/// hanya menghasilkan keluaran mentah yang membingungkan.
pub fn perintah(
    layout: &Layout,
    situs: &Path,
    aksi: Aksi,
    versi_php: Option<&str>,
) -> Result<(PathBuf, Vec<String>)> {
    let (_, composer) = berkas_terpasang(layout).ok_or_else(|| {
        Error::config(
            "Composer is not installed. Install it from Tools > Components... first.".to_string(),
        )
    })?;
    if !situs.join("composer.json").is_file() {
        return Err(Error::config(format!(
            "{} has no composer.json, so there is nothing to {}",
            situs.display(),
            aksi.nama()
        )));
    }
    // Versi PHP milik situs, bukan versi terpasang terbaru: composer.json
    // sering menuntut satu versi, dan situs yang dipatok ke 8.2 harus
    // menjalankan Composer dengan 8.2 juga. Situs tanpa versi sendiri memakai
    // versi aktif, sama seperti penulisan vhost.
    let versi = match versi_php.map(str::trim) {
        Some(versi) if !versi.is_empty() => versi.to_string(),
        _ => php_aktif(layout)?,
    };
    let php = layout.component_dir("php").join(&versi).join("php.exe");
    if !php.is_file() {
        return Err(Error::config(format!(
            "PHP {versi} is not installed, so Composer cannot run for this site. Install that version, or change the site's PHP version in Preferences."
        )));
    }
    Ok((
        php,
        vec![
            composer.to_string_lossy().to_string(),
            aksi.nama().to_string(),
            "--no-interaction".to_string(),
            // Skrip proyek (post-install-cmd dan post-update-cmd) tidak
            // dijalankan: aplikasi berjalan sebagai Administrator, jadi satu
            // klik "install" tidak boleh menjalankan perintah dari situs.
            // --no-plugins tidak dipakai: Composer 2.2 ke atas sudah meminta
            // persetujuan allow-plugins, sedangkan skrip tidak dijaga apa pun.
            "--no-scripts".to_string(),
        ],
    ))
}

fn php_aktif(layout: &Layout) -> Result<String> {
    crate::version::installed_versions(layout, "php")?
        .pop()
        .ok_or_else(|| Error::config("PHP is not installed, so Composer cannot run.".to_string()))
}

/// Menjalankan Composer untuk satu situs dan menulis seluruh keluarannya ke
/// `logs/<situs>.log`.
///
/// Composer yang berjalan lalu gagal (kode keluar bukan nol) bukan penolakan:
/// ia mengembalikan `ComposerReport` dengan `success: false`, kode keluar, dan
/// berkas lognya, supaya UI bisa menampilkan apa yang sebenarnya terjadi.
/// `Err` hanya untuk keadaan yang membuat Composer tidak bisa dijalankan sama
/// sekali (belum terpasang, tidak ada composer.json, PHP belum ada).
pub fn jalankan(
    layout: &Layout,
    situs: &str,
    root: &Path,
    aksi: Aksi,
    versi_php: Option<&str>,
) -> Result<ComposerReport> {
    jalankan_dengan_path(layout, situs, root, aksi, versi_php, None)
}

/// Sama dengan `jalankan`, dengan PATH tambahan untuk proses Composer.
///
/// Composer memanggil program lain (git, unzip) dan menjalankan skrip
/// composer.json yang sering memakai `node` atau `npm`. PATH ini yang membuat
/// komponen Larasan ditemukan tanpa dipasang global di mesin pengguna.
pub fn jalankan_dengan_path(
    layout: &Layout,
    situs: &str,
    root: &Path,
    aksi: Aksi,
    versi_php: Option<&str>,
    path: Option<&std::ffi::OsStr>,
) -> Result<ComposerReport> {
    let (program, args) = perintah(layout, root, aksi, versi_php)?;
    let log_path = layout.logs().join(format!("{situs}.log"));
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Log ini memuat keluaran Composer apa adanya, termasuk URL repositori
    // yang bisa memuat kredensial inline (https://user:token@repo). Izinnya
    // dibatasi seperti berkas sandi saat berkas pertama kali dibuat.
    if !log_path.exists() {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|err| Error::io(&log_path, err))?;
        crate::secret::restrict_acl(&log_path).map_err(|err| {
            Error::process(format!(
                "the Composer log {} could not be restricted to this user: {err}",
                log_path.display()
            ))
        })?;
    }
    // Dicatat sebelum perintah berjalan, bukan sesudah: pengguna yang
    // mengandalkan skrip di composer.json harus tahu skripnya tidak
    // dijalankan, dan tahu alasannya.
    //
    // Hasilnya dilaporkan, bukan diabaikan: kalau catatannya tidak bisa masuk
    // ke berkas, kalimat UI "log says why" akan menunjuk sesuatu yang tidak
    // ada. Karena itu alasannya juga ditulis ke stderr proses ini, dan
    // laporan membawa note_written supaya UI bisa memilih kalimat yang benar.
    let catatan_tertulis = catat_sebelum_jalan(&log_path, aksi);
    if !catatan_tertulis {
        eprintln!(
            "the note about skipped Composer scripts could not be written to {}; composer {} still runs with --no-scripts",
            log_path.display(),
            aksi.nama()
        );
    }
    let mut perintah = std::process::Command::new(&program);
    perintah.args(&args).current_dir(root);
    if let Some(path) = path {
        perintah.env("PATH", path);
    }
    // ETXTBSY: skrip PHP (atau composer.phar) yang baru ditulis bisa masih
    // dipegang proses lain saat exec, dan itu bukan kesalahan berkasnya.
    let keluaran = crate::platform::jalankan_dengan_ulang_etxtbsy(&mut perintah)
        .map_err(|err| Error::process(format!("Composer could not be started: {err}")))?;

    // Seluruh keluaran, apa adanya: pesan Composer menyebut paket dan versi
    // yang bentrok, dan ringkasan akan menghilangkan justru bagian itu.
    let mut isi = Vec::new();
    isi.extend_from_slice(&keluaran.stdout);
    isi.extend_from_slice(&keluaran.stderr);
    {
        use std::io::Write;
        if let Ok(mut berkas) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(
                berkas,
                "=== composer {} ({}) ===",
                aksi.nama(),
                if keluaran.status.success() {
                    "ok"
                } else {
                    "failed"
                }
            );
            let _ = berkas.write_all(&isi);
            if !isi.ends_with(b"\n") {
                let _ = writeln!(berkas);
            }
        }
    }

    let report = ComposerReport {
        site: situs.to_string(),
        action: aksi.nama().to_string(),
        success: keluaran.status.success(),
        exit_code: keluaran.status.code(),
        log_path: log_path.to_string_lossy().to_string(),
        note_written: catatan_tertulis,
    };
    Ok(report)
}

/// Satu baris di log sebelum Composer dijalankan. `true` hanya kalau baris itu
/// benar-benar tertulis: pemanggil memakai jawaban ini untuk memilih kalimat
/// yang jujur kepada pengguna.
fn catat_sebelum_jalan(log_path: &Path, aksi: Aksi) -> bool {
    use std::io::Write;
    let Ok(mut berkas) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    else {
        return false;
    };
    writeln!(
        berkas,
        "composer {} runs with --no-scripts, so the post-install-cmd and post-update-cmd scripts in this site's composer.json are not executed: Larasan runs as Administrator",
        aksi.nama()
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catatan_skrip_tertulis_dan_melaporkan_keberhasilannya() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("situs.log");
        assert!(
            catat_sebelum_jalan(&log, Aksi::Install),
            "catatan harus tertulis"
        );
        let isi = std::fs::read_to_string(&log).expect("log");
        assert!(isi.contains("--no-scripts"), "{isi}");
        assert!(isi.contains("Administrator"), "{isi}");
        // Dijalankan lagi: catatan baru ditambahkan di akhir, bukan menimpa.
        assert!(
            catat_sebelum_jalan(&log, Aksi::Update),
            "catatan kedua harus tertulis"
        );
        let isi = std::fs::read_to_string(&log).expect("log");
        assert_eq!(isi.lines().count(), 2, "{isi}");
        assert!(
            isi.lines().nth(1).unwrap_or("").contains("composer update"),
            "{isi}"
        );
    }

    #[test]
    fn catatan_skrip_yang_gagal_ditulis_dilaporkan_false() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Folder yang tidak ada: berkas log tidak bisa dibuka, jadi catatannya
        // tidak tertulis dan pemanggil harus tahu itu.
        let log = dir.path().join("tidak-ada").join("situs.log");
        assert!(!catat_sebelum_jalan(&log, Aksi::Install));
        assert!(!log.exists());
    }
    use crate::testutil::tempdir_aman;

    fn siapkan(dir: &Path) -> Layout {
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        layout
    }

    fn pasang_php(layout: &Layout) -> PathBuf {
        let dir = layout.component_dir("php").join("8.3.14");
        std::fs::create_dir_all(&dir).expect("php");
        let exe = dir.join("php.exe");
        std::fs::write(&exe, "").expect("exe");
        exe
    }

    fn pasang_composer(layout: &Layout) -> PathBuf {
        let dir = layout.component_dir("composer").join("2.7.0");
        std::fs::create_dir_all(&dir).expect("composer");
        let phar = dir.join("composer.phar");
        std::fs::write(&phar, "").expect("phar");
        phar
    }

    const INDEKS: &str = r#"{
      "stable": [
        {"path":"/download/2.8.4/composer.phar","version":"2.8.4","min_php_version":"7.2.5"},
        {"path":"/download/2.7.9/composer.phar","version":"2.7.9","min_php_version":"7.2.5"}
      ],
      "preview": [
        {"path":"/download/2.9.0-RC1/composer.phar","version":"2.9.0-RC1","min_php_version":"7.2.5"}
      ],
      "snapshot": {"path":"/composer.phar","version":"9d5a1b","min_php_version":"7.2.5"}
    }"#;

    #[test]
    fn indeks_composer_menaruh_stable_di_atas_preview() {
        let daftar = parse_versions(INDEKS);
        let versi: Vec<&str> = daftar.iter().map(|satu| satu.versi.as_str()).collect();
        assert_eq!(
            versi,
            vec!["2.8.4", "2.7.9", "2.9.0-RC1"],
            "stable dulu dan terbaru di atas; preview di bawah walaupun nomornya lebih tinggi"
        );
        assert_eq!(daftar[0].saluran, Saluran::Stable);
        assert_eq!(daftar[2].saluran, Saluran::Preview);
        assert_eq!(
            daftar[0].url,
            "https://getcomposer.org/download/2.8.4/composer.phar"
        );
        assert_eq!(
            daftar[0].checksum_url.as_deref(),
            Some("https://getcomposer.org/download/2.8.4/composer.phar.sha256sum")
        );
        assert!(
            daftar[0]
                .catatan
                .as_deref()
                .unwrap_or_default()
                .contains("Needs PHP 7.2.5"),
            "syarat PHP ikut disebut: {:?}",
            daftar[0].catatan
        );
        let preview = daftar[2].catatan.as_deref().unwrap_or_default();
        assert!(
            preview.contains("not the stable release"),
            "versi preview harus disebut preview: {preview}"
        );
        // Snapshot tidak ditawarkan: nomornya bukan versi rilis.
        assert!(!versi.contains(&"9d5a1b"), "{versi:?}");
    }

    #[test]
    fn indeks_composer_yang_rusak_tidak_menawarkan_apa_pun() {
        assert!(parse_versions("bukan json").is_empty());
        assert!(parse_versions(r#"{"stable":[],"preview":[]}"#).is_empty());
    }

    #[test]
    fn folder_composer_tanpa_phar_bukan_versi_terpasang() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let kosong = layout.component_dir("composer").join("2.8.4");
        std::fs::create_dir_all(&kosong).expect("folder");
        assert!(
            versi_terpasang(&layout).is_empty(),
            "folder tanpa composer.phar bukan versi terpasang"
        );
        assert!(berkas_terpasang(&layout).is_none());

        let phar = pasang_composer(&layout);
        assert_eq!(versi_terpasang(&layout), vec!["2.7.0"]);
        let (versi, berkas) = berkas_terpasang(&layout).expect("terpasang");
        assert_eq!(versi, "2.7.0");
        assert_eq!(berkas, phar);
    }

    #[test]
    fn versi_terpasang_composer_memakai_yang_terbaru() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_composer(&layout);
        let baru = layout.component_dir("composer").join("2.8.4");
        std::fs::create_dir_all(&baru).expect("folder");
        std::fs::write(baru.join("composer.phar"), "").expect("phar");
        assert_eq!(versi_terpasang(&layout), vec!["2.8.4", "2.7.0"]);
        assert_eq!(
            berkas_terpasang(&layout).expect("terpasang").0,
            "2.8.4",
            "versi terbaru yang dipakai"
        );
    }

    #[test]
    fn daftar_versi_composer_kosong_dilaporkan() {
        struct Kosong;
        impl Fetcher for Kosong {
            fn fetch(&self, url: &str, _dest: &Path) -> Result<()> {
                Err(Error::Download(format!("{url} tidak boleh diunduh")))
            }
            fn fetch_text(&self, _url: &str) -> Result<String> {
                Ok("{}".to_string())
            }
        }
        let pesan = daftar_versi(&Kosong)
            .expect_err("daftar kosong harus jadi galat")
            .to_string();
        assert!(pesan.contains("no Composer version"), "{pesan}");
        assert!(pesan.contains("getcomposer.org"), "{pesan}");
    }

    #[test]
    fn aksi_dikenali_dari_teks() {
        assert_eq!(Aksi::dari_teks("install").expect("install"), Aksi::Install);
        assert_eq!(Aksi::dari_teks(" UPDATE ").expect("update"), Aksi::Update);
        let pesan = Aksi::dari_teks("hapus")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("install or update"), "{pesan}");
    }

    #[test]
    fn composer_belum_terpasang_ditolak_dengan_jelas() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");
        let pesan = perintah(&layout, &situs, Aksi::Install, None)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("Composer is not installed"), "{pesan}");
    }

    #[test]
    fn tanpa_composer_json_tidak_ada_yang_dijalankan() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        pasang_composer(&layout);
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        let pesan = perintah(&layout, &situs, Aksi::Install, None)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("no composer.json"), "{pesan}");
        assert!(
            pesan.contains("install"),
            "pesan harus menyebut aksinya: {pesan}"
        );
    }

    /// PHP versi lain, untuk tes yang memeriksa versi situs dipakai.
    fn pasang_php_versi(layout: &Layout, versi: &str) -> PathBuf {
        let dir = layout.component_dir("php").join(versi);
        std::fs::create_dir_all(&dir).expect("php");
        let exe = dir.join("php.exe");
        std::fs::write(&exe, "").expect("exe");
        exe
    }

    fn situs_dengan_composer_json(dir: &Path) -> PathBuf {
        let situs = dir.join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");
        situs
    }

    #[test]
    fn install_dan_update_tidak_pernah_menjalankan_skrip_proyek() {
        // P1: aplikasi berjalan sebagai Administrator, jadi skrip proyek di
        // composer.json tidak boleh ikut jalan.
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        pasang_composer(&layout);
        let situs = situs_dengan_composer_json(dir.path());

        for aksi in [Aksi::Install, Aksi::Update] {
            let (_, args) = perintah(&layout, &situs, aksi, None).expect("perintah");
            assert!(
                args.iter().any(|arg| arg == "--no-scripts"),
                "{} harus memakai --no-scripts: {args:?}",
                aksi.nama()
            );
            assert!(
                !args.iter().any(|arg| arg == "--no-plugins"),
                "allow-plugins sudah dijaga Composer sendiri: {args:?}"
            );
            assert!(
                args.iter().any(|arg| arg == "--no-interaction"),
                "Composer tidak boleh menunggu jawaban: {args:?}"
            );
        }
    }

    #[test]
    fn composer_memakai_php_situs_bukan_versi_terbaru() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php_versi(&layout, "8.2.20");
        pasang_php_versi(&layout, "8.3.14");
        pasang_composer(&layout);
        let situs = situs_dengan_composer_json(dir.path());

        let (php, _) = perintah(&layout, &situs, Aksi::Install, Some("8.2.20")).expect("perintah");
        assert!(
            php.ends_with(Path::new("php").join("8.2.20").join("php.exe")),
            "versi PHP situs harus dipakai: {}",
            php.display()
        );

        // Situs tanpa versi sendiri memakai versi aktif, seperti vhost.
        let (aktif, _) = perintah(&layout, &situs, Aksi::Install, None).expect("perintah");
        assert!(
            aktif.ends_with(Path::new("php").join("8.3.14").join("php.exe")),
            "tanpa versi situs, versi terbaru dipakai: {}",
            aktif.display()
        );
    }

    #[test]
    fn php_situs_yang_tidak_terpasang_ditolak_dengan_jelas() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        pasang_composer(&layout);
        let situs = situs_dengan_composer_json(dir.path());

        let pesan = perintah(&layout, &situs, Aksi::Install, Some("8.1.0"))
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("PHP 8.1.0 is not installed"), "{pesan}");
        assert!(
            pesan.contains("change the site's PHP version"),
            "pesan harus menyebut jalan keluarnya: {pesan}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn log_menyebut_skrip_proyek_tidak_dijalankan_sebelum_perintah() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        std::fs::write(&php, "#!/bin/sh\necho 'ok'\nexit 0\n").expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let situs = situs_dengan_composer_json(dir.path());

        jalankan(&layout, "blog", &situs, Aksi::Install, None).expect("berhasil");
        let log = std::fs::read_to_string(layout.logs().join("blog.log")).expect("log");
        let catatan = log
            .find("--no-scripts")
            .unwrap_or_else(|| panic!("catatan --no-scripts harus ada: {log}"));
        let kepala = log
            .find("=== composer install")
            .unwrap_or_else(|| panic!("kepala log harus ada: {log}"));
        assert!(
            catatan < kepala,
            "catatan harus ditulis sebelum perintah berjalan: {log}"
        );
        assert!(
            log.contains("not executed"),
            "catatan harus menyebut skrip tidak dijalankan: {log}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn log_composer_hanya_bisa_dibaca_pemiliknya() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        std::fs::write(&php, "#!/bin/sh\nexit 0\n").expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let situs = situs_dengan_composer_json(dir.path());

        jalankan(&layout, "blog", &situs, Aksi::Install, None).expect("berhasil");
        let log_path = layout.logs().join("blog.log");
        let mode = std::fs::metadata(&log_path)
            .expect("log")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o600,
            "log Composer hanya boleh dibaca pemiliknya, mode: {mode:o}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn keluaran_composer_masuk_log_apa_adanya() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        // php tiruan: menulis galat Composer yang khas lalu keluar 1.
        std::fs::write(
            &php,
            "#!/bin/sh\necho 'Your requirements could not be resolved to an installable set of packages.'\necho '  - Root composer.json requires php ^8.4 but your php version (8.3.14) does not satisfy that requirement.' >&2\nexit 1\n",
        )
        .expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");

        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");

        // Kegagalan Composer bukan penolakan: laporannya tetap kembali, dengan
        // success=false dan kode keluarnya, supaya UI menyebut apa yang terjadi.
        let report = jalankan(&layout, "blog", &situs, Aksi::Install, None)
            .expect("kegagalan proses harus kembali sebagai laporan");
        assert!(
            !report.success,
            "laporan harus menyebut kegagalan: {report:?}"
        );
        assert_eq!(
            report.exit_code,
            Some(1),
            "kode keluar harus terisi: {report:?}"
        );
        assert_eq!(report.action, "install", "aksi ikut terlapor: {report:?}");
        let log = std::fs::read_to_string(layout.logs().join("blog.log")).expect("log");
        assert!(
            log.contains("could not be resolved"),
            "keluaran Composer harus utuh di log: {log}"
        );
        assert!(
            log.contains("does not satisfy that requirement"),
            "stderr juga harus masuk log: {log}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn composer_yang_berhasil_mengembalikan_laporan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        std::fs::write(
            &php,
            "#!/bin/sh\necho 'Nothing to install, update or remove'\nexit 0\n",
        )
        .expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");

        let report = jalankan(&layout, "blog", &situs, Aksi::Update, None).expect("berhasil");
        assert!(report.success);
        assert_eq!(report.action, "update");
        assert_eq!(report.exit_code, Some(0));
        let log = std::fs::read_to_string(layout.logs().join("blog.log")).expect("log");
        assert!(log.contains("Nothing to install"), "{log}");
    }
}
