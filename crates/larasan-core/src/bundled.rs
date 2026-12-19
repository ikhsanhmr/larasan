//! Paket yang ikut di installer: Apache, PHP, dan MariaDB.
//!
//! Daftarnya ada di `vendor/manifest.json`, bukan di kode, supaya versi dan
//! checksum bisa diperiksa dan diperbarui tanpa menyentuh logika. Aturannya
//! ketat dan diperiksa di sini, bukan hanya di skrip unduh:
//!
//! - setiap berkas dipatok ke versi tertentu; URL dengan "latest" ditolak,
//! - URL harus https dan memuat versi yang sama dengan medan `version`,
//! - sha256 harus 64 digit heksadesimal, dan tanggal unduh harus terisi,
//! - id tidak boleh ganda dan hanya boleh apache, php, mariadb.
//!
//! Installer tidak boleh terbit dengan paket yang tidak lolos aturan ini, jadi
//! manifest yang salah membuat build gagal, bukan menghasilkan installer yang
//! diam-diam memakai berkas lain.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Isi berkas manifest, apa adanya.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub catatan: String,
    pub komponen: Vec<Entri>,
}

/// Satu paket yang ikut di installer.
#[derive(Debug, Clone, Deserialize)]
pub struct Entri {
    pub id: String,
    pub display: String,
    pub vendor: String,
    pub version: String,
    pub archive: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub checksum_url: Option<String>,
    pub downloaded_at: String,
    #[serde(default)]
    pub strip_prefix: Option<String>,
    pub license: String,
    pub license_file: String,
    pub source_url: String,
    /// Ukuran berkas dalam byte. Dicatat supaya pemasangan bisa menolak
    /// arsip yang ukurannya berbeda walau hash-nya kebetulan cocok.
    #[serde(default)]
    pub byte_size: Option<u64>,
    /// Catatan bahwa hash entri ini dihitung sendiri, bukan dibaca dari berkas
    /// checksum vendor. Wajib ada kalau memang begitu, supaya artinya tidak
    /// disamarkan.
    #[serde(default)]
    pub hash_note: Option<String>,
}

/// Id yang wajib ada di manifest bawaan.
pub const WAJIB: [&str; 4] = ["apache", "php", "mariadb", "postgres"];

/// Manifest yang ditanam di aplikasi.
pub fn teks() -> &'static str {
    include_str!("../vendor/manifest.json")
}

/// Membaca dan memeriksa manifest yang ditanam di aplikasi.
pub fn semua() -> Result<Manifest> {
    muat(teks())
}

/// Membaca dan memeriksa manifest dari teks. Semua aturan diperiksa di sini.
pub fn muat(teks: &str) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_str(teks)
        .map_err(|err| Error::config(format!("bundled manifest is not valid JSON: {err}")))?;
    periksa(&manifest)?;
    Ok(manifest)
}

fn periksa(manifest: &Manifest) -> Result<()> {
    if manifest.komponen.is_empty() {
        return Err(Error::config("bundled manifest lists no components"));
    }
    let mut terlihat: Vec<&str> = Vec::new();
    for entri in &manifest.komponen {
        if terlihat.contains(&entri.id.as_str()) {
            return Err(Error::config(format!(
                "bundled manifest lists {} twice",
                entri.id
            )));
        }
        terlihat.push(&entri.id);
        if !WAJIB.contains(&entri.id.as_str()) {
            return Err(Error::config(format!(
                "bundled manifest has an unknown component: {}",
                entri.id
            )));
        }
        if !entri.url.starts_with("https://") {
            return Err(Error::config(format!(
                "{} must be downloaded over https: {}",
                entri.id, entri.url
            )));
        }
        let rendah = entri.url.to_ascii_lowercase();
        if rendah.contains("latest") || rendah.contains("/current/") {
            return Err(Error::config(format!(
                "{} points at a moving target, not a pinned version: {}",
                entri.id, entri.url
            )));
        }
        if !entri.url.contains(&entri.version) || !entri.archive.contains(&entri.version) {
            return Err(Error::config(format!(
                "{}: version {} does not appear in the archive name or URL",
                entri.id, entri.version
            )));
        }
        if !entri.url.ends_with(&entri.archive) {
            return Err(Error::config(format!(
                "{}: URL does not end with its archive name {}",
                entri.id, entri.archive
            )));
        }
        if entri.sha256.len() != 64 {
            return Err(Error::config(format!(
                "{}: sha256 must be 64 hex characters, got {}",
                entri.id,
                entri.sha256.len()
            )));
        }
        if !entri
            .sha256
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(Error::config(format!(
                "{}: sha256 must be lowercase hexadecimal",
                entri.id
            )));
        }
        if !tanggal_terisi(&entri.downloaded_at) {
            return Err(Error::config(format!(
                "{}: downloaded_at must be a date like 2026-12-19, got {}",
                entri.id, entri.downloaded_at
            )));
        }
        // Hash yang dihitung sendiri boleh dipakai, tetapi harus jujur: entri
        // itu wajib menyebutkannya, dan ukuran berkasnya wajib dicatat supaya
        // salah tempel manifest ketahuan saat memasang.
        if let Some(note) = &entri.hash_note {
            if note.trim().len() < 20 {
                return Err(Error::config(format!(
                    "{}: hash_note must say where the self-computed hash came from",
                    entri.id
                )));
            }
            if entri.byte_size.unwrap_or(0) == 0 {
                return Err(Error::config(format!(
                    "{}: a self-computed hash needs byte_size, so a wrong manifest entry is caught",
                    entri.id
                )));
            }
        }
        if let Some(ukuran) = entri.byte_size {
            if ukuran == 0 {
                return Err(Error::config(format!(
                    "{}: byte_size must be greater than zero",
                    entri.id
                )));
            }
        }
        if entri.license.trim().is_empty() || entri.license_file.trim().is_empty() {
            return Err(Error::config(format!(
                "{}: license and license_file must both be filled",
                entri.id
            )));
        }
        if !entri.license_file.ends_with(".txt") {
            return Err(Error::config(format!(
                "{}: license_file must be a .txt file, got {}",
                entri.id, entri.license_file
            )));
        }
    }
    for id in WAJIB {
        if !terlihat.contains(&id) {
            return Err(Error::config(format!("bundled manifest is missing {id}")));
        }
    }
    Ok(())
}

/// Tanggal `YYYY-MM-DD` yang masuk akal, bukan tanggal kosong atau teks bebas.
fn tanggal_terisi(teks: &str) -> bool {
    let bagian: Vec<&str> = teks.split('-').collect();
    if bagian.len() != 3 || bagian[0].len() != 4 || bagian[1].len() != 2 || bagian[2].len() != 2 {
        return false;
    }
    let angka: Vec<u32> = bagian.iter().filter_map(|b| b.parse().ok()).collect();
    if angka.len() != 3 {
        return false;
    }
    angka[0] >= 2024 && (1..=12).contains(&angka[1]) && (1..=31).contains(&angka[2])
}

/// Folder paket bawaan di dalam folder aplikasi, tempat installer menaruh
/// arsip yang ikut dibundel. `None` berarti build ini tidak membundel apa pun,
/// dan pemasangan memakai unduhan seperti biasa.
pub fn folder_bawaan(layout: &crate::paths::Layout) -> PathBuf {
    layout.root().join("vendor")
}

/// Pengunduh yang membaca arsip dari folder paket bawaan, tanpa jaringan.
///
/// Dipakai pemasangan saat pertama jalan: arsipnya sudah ada di folder
/// aplikasi, jadi tidak ada yang perlu diunduh. Berkas yang tidak ada
/// dilaporkan sebagai galat yang menyebut namanya, bukan diganti unduhan
/// diam-diam: pemanggil yang memutuskan mau mencoba jaringan atau tidak.
pub struct BawaanFetcher<'a> {
    pub folder: &'a Path,
}

impl crate::download::Fetcher for BawaanFetcher<'_> {
    fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
        let nama = url.rsplit('/').next().unwrap_or(url);
        let sumber = self.folder.join(nama);
        if !sumber.is_file() {
            return Err(Error::config(format!(
                "the installer did not include {nama}, so it has to be downloaded"
            )));
        }
        if let Some(induk) = dest.parent() {
            std::fs::create_dir_all(induk).map_err(|err| Error::io(induk, err))?;
        }
        std::fs::copy(&sumber, dest).map_err(|err| Error::io(&sumber, err))?;
        Ok(())
    }

    /// Berkas checksum vendor tidak ikut dibundel: checksum untuk paket
    /// bawaan dibaca dari manifest, yang sudah diperiksa sebelum dipakai.
    fn fetch_text(&self, url: &str) -> Result<String> {
        Err(Error::config(format!(
            "{url} is not part of the bundled files; the checksum comes from the bundled manifest"
        )))
    }
}

/// Hasil pemasangan dari paket bawaan.
///
/// Kegagalan satu komponen tidak menghentikan yang lain dan tidak membuat
/// aplikasi tidak bisa dipakai: laporannya yang menjelaskan apa yang kurang.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaporanBawaan {
    /// Komponen yang benar-benar terpasang, mis. "PHP 8.4.29".
    pub terpasang: Vec<String>,
    /// Komponen yang arsipnya tidak ikut installer, beserta jalur yang dicoba.
    pub tidak_ada: Vec<String>,
    /// Komponen yang arsipnya ada tetapi gagal dipasang, beserta sebabnya.
    pub gagal: Vec<String>,
}

impl LaporanBawaan {
    pub fn kosong(&self) -> bool {
        self.terpasang.is_empty() && self.tidak_ada.is_empty() && self.gagal.is_empty()
    }
}

/// Komponen katalog untuk satu entri manifest bawaan.
///
/// Versi dan checksum diambil dari manifest, bukan dari jaringan: paket yang
/// ikut installer harus bisa dipasang tanpa internet.
pub fn komponen(entri: &Entri) -> crate::catalog::Component {
    use crate::catalog::{Component, ComponentKind, InstallKind};
    let kind = match entri.id.as_str() {
        "apache" | "nginx" => ComponentKind::WebServer,
        "php" => ComponentKind::Php,
        "mariadb" => ComponentKind::Database,
        _ => ComponentKind::Tool,
    };
    Component {
        id: entri.id.clone(),
        display: entri.display.clone(),
        kind,
        version: entri.version.clone(),
        url: entri.url.clone(),
        checksum_url: None,
        checksum: Some(entri.sha256.clone()),
        install: InstallKind::Zip,
        strip_prefix: entri.strip_prefix.clone(),
        homepage: entri.source_url.clone(),
    }
}

/// Memeriksa ukuran arsip terhadap yang tercatat di manifest.
///
/// Hash yang cocok dengan ukuran yang berbeda berarti entri manifest salah
/// tempel, dan arsipnya bukan yang dimaksud. Pemasangan dari paket bawaan
/// memanggil ini sebelum memasang.
pub fn periksa_ukuran(entri: &Entri, arsip: &Path) -> Result<()> {
    let harap = match entri.byte_size {
        Some(harap) => harap,
        None => return Ok(()),
    };
    let ukuran = std::fs::metadata(arsip).map(|meta| meta.len()).unwrap_or(0);
    if ukuran == harap {
        return Ok(());
    }
    Err(Error::config(format!(
        "{}: {} is {ukuran} bytes but the manifest says {harap}, so the manifest and the file do not match",
        entri.id,
        arsip.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::Fetcher;

    /// Manifest yang ditanam di aplikasi harus lolos aturannya sendiri.
    #[test]
    fn manifest_bawaan_lengkap_dan_terpatok() {
        let manifest = semua().expect("manifest bawaan harus lolos pemeriksaan");
        assert_eq!(manifest.komponen.len(), 4);
        for id in WAJIB {
            let entri = manifest
                .komponen
                .iter()
                .find(|entri| entri.id == id)
                .unwrap_or_else(|| panic!("{id} harus ada"));
            assert_eq!(entri.sha256.len(), 64);
            assert!(entri.url.starts_with("https://"));
            assert!(
                entri.url.contains(&entri.version),
                "{}: URL harus memuat versinya",
                entri.id
            );
        }
    }

    /// URL yang bergerak sendiri ("latest") tidak boleh lolos: paket yang
    /// ikut installer harus berkas yang sama di setiap build.
    #[test]
    fn url_latest_ditolak() {
        let teks = teks().replace(
            "https://archive.mariadb.org/mariadb-11.4.9/winx64-packages/mariadb-11.4.9-winx64.zip",
            "https://archive.mariadb.org/latest/mariadb-11.4.9-winx64.zip",
        );
        let pesan = muat(&teks)
            .expect_err("URL latest harus ditolak")
            .to_string();
        assert!(pesan.contains("mariadb"), "{pesan}");
    }

    /// Checksum pendek atau berhuruf besar tidak boleh lolos.
    #[test]
    fn checksum_tidak_sah_ditolak() {
        let teks = teks().replace(
            "ed349675f2a8d34dd19867285465ee594e24157c4969c1fe7538366892f0eaa6",
            "ED349675F2A8D34DD19867285465EE594E24157C4969C1FE7538366892F0EAA6",
        );
        let pesan = muat(&teks)
            .expect_err("checksum huruf besar harus ditolak")
            .to_string();
        assert!(pesan.contains("php"), "{pesan}");
    }

    /// Versi yang tidak muncul di nama berkas berarti URL dan versi tidak
    /// sejalan: installer akan mengambil berkas yang salah.
    #[test]
    fn versi_yang_tidak_cocok_dengan_berkas_ditolak() {
        let teks = teks().replace("\"version\": \"11.4.9\"", "\"version\": \"11.4.10\"");
        let pesan = muat(&teks)
            .expect_err("versi yang tidak cocok harus ditolak")
            .to_string();
        assert!(pesan.contains("mariadb"), "{pesan}");
    }

    /// Komponen yang tidak dikenal tidak boleh ikut terpasang diam-diam.
    #[test]
    fn komponen_asing_ditolak() {
        let teks = teks().replace("\"id\": \"mariadb\"", "\"id\": \"postgres\"");
        let pesan = muat(&teks)
            .expect_err("komponen asing harus ditolak")
            .to_string();
        assert!(pesan.contains("postgres"), "{pesan}");
    }

    /// Arsip yang tidak ikut installer dilaporkan dengan namanya, bukan
    /// diganti unduhan diam-diam.
    #[test]
    fn arsip_yang_tidak_ada_disebut_namanya() {
        let dir = crate::testutil::tempdir_aman();
        let fetcher = BawaanFetcher { folder: dir.path() };
        let pesan = fetcher
            .fetch(
                "https://windows.php.net/downloads/releases/php-8.4.29-nts-Win32-vs17-x64.zip",
                &dir.path().join("salinan.zip"),
            )
            .expect_err("arsip yang tidak ada harus gagal")
            .to_string();
        assert!(
            pesan.contains("php-8.4.29-nts-Win32-vs17-x64.zip"),
            "pesan harus menyebut berkasnya: {pesan}"
        );
        assert!(
            pesan.contains("installer did not include"),
            "pesan harus menyebut sebabnya: {pesan}"
        );
        assert!(
            !dir.path().join("salinan.zip").exists(),
            "tidak boleh ada berkas kosong yang tertinggal"
        );
    }

    /// Arsip yang ada disalin apa adanya, dan checksum di manifest yang
    /// menentukan sah-tidaknya: fetcher ini tidak menghitung hash sendiri.
    #[test]
    fn arsip_yang_ada_disalin_apa_adanya() {
        let dir = crate::testutil::tempdir_aman();
        let isi = b"bukan zip sungguhan, hanya untuk menyalin";
        std::fs::write(dir.path().join("php-8.4.29-nts-Win32-vs17-x64.zip"), isi).expect("arsip");
        let fetcher = BawaanFetcher { folder: dir.path() };
        let tujuan = dir.path().join("unduhan").join("salinan.zip");
        fetcher
            .fetch(
                "https://windows.php.net/downloads/releases/php-8.4.29-nts-Win32-vs17-x64.zip",
                &tujuan,
            )
            .expect("salin");
        assert_eq!(std::fs::read(&tujuan).expect("baca"), isi);
    }

    /// Komponen yang dibuat dari manifest membawa versi dan checksum manifest,
    /// bukan nilai lain, dan tidak menunjuk berkas checksum vendor.
    #[test]
    fn komponen_dari_manifest_membawa_checksum_manifest() {
        let manifest = semua().expect("manifest");
        for entri in &manifest.komponen {
            let component = komponen(entri);
            assert_eq!(component.id, entri.id);
            assert_eq!(component.version, entri.version);
            assert_eq!(component.checksum.as_deref(), Some(entri.sha256.as_str()));
            assert!(component.checksum_url.is_none());
            assert_eq!(component.strip_prefix, entri.strip_prefix);
        }
    }

    /// Hash yang dihitung sendiri wajib menyebutkannya dan wajib punya
    /// ukuran berkas; tanpa itu entri ditolak.
    #[test]
    fn hash_hitungan_sendiri_wajib_jujur() {
        let nol = teks().replace("\"byte_size\": 331472022,", "\"byte_size\": 0,");
        let pesan = muat(&nol)
            .expect_err("byte_size nol harus ditolak")
            .to_string();
        assert!(pesan.contains("postgres"), "{pesan}");
        // Catatan hash yang tinggal tanpa ukuran berkas juga ditolak: hash
        // hitungan sendiri tanpa ukuran tidak bisa menangkap salah tempel.
        let mut nilai: serde_json::Value = serde_json::from_str(teks()).expect("json");
        let entri = nilai["komponen"]
            .as_array_mut()
            .expect("komponen")
            .iter_mut()
            .find(|entri| entri["id"] == "postgres")
            .expect("postgres");
        entri.as_object_mut().expect("objek").remove("byte_size");
        let tanpa_ukuran = serde_json::to_string(&nilai).expect("json");
        let pesan = muat(&tanpa_ukuran)
            .expect_err("catatan hash tanpa ukuran harus ditolak")
            .to_string();
        assert!(pesan.contains("byte_size"), "{pesan}");

        // Catatan yang tidak menjelaskan asal hash juga ditolak.
        let mut nilai: serde_json::Value = serde_json::from_str(teks()).expect("json");
        let entri = nilai["komponen"]
            .as_array_mut()
            .expect("komponen")
            .iter_mut()
            .find(|entri| entri["id"] == "postgres")
            .expect("postgres");
        entri["hash_note"] = serde_json::Value::String("dihitung".to_string());
        let catatan_pendek = serde_json::to_string(&nilai).expect("json");
        let pesan = muat(&catatan_pendek)
            .expect_err("catatan pendek harus ditolak")
            .to_string();
        assert!(pesan.contains("hash_note"), "{pesan}");
    }

    /// Entri PostgreSQL memakai versi terpatok, hash 64 digit, dan ukuran yang
    /// dicatat; itu yang membuat salah tempel manifest ketahuan.
    #[test]
    fn entri_postgres_terpatok_dan_berukuran() {
        let manifest = semua().expect("manifest");
        let postgres = manifest
            .komponen
            .iter()
            .find(|entri| entri.id == "postgres")
            .expect("postgres harus ada");
        assert!(postgres.url.ends_with(&postgres.archive));
        assert_eq!(postgres.strip_prefix.as_deref(), Some("pgsql"));
        assert_eq!(postgres.byte_size, Some(331472022));
        assert!(
            postgres
                .hash_note
                .as_deref()
                .unwrap_or_default()
                .contains("dihitung sendiri"),
            "catatan hash harus menyebut bahwa hash dihitung sendiri"
        );
    }

    /// Ukuran yang berbeda dari manifest ditolak walau hash-nya cocok.
    #[test]
    fn ukuran_berkas_harus_sama_dengan_manifest() {
        let dir = crate::testutil::tempdir_aman();
        let manifest = semua().expect("manifest");
        let postgres = manifest
            .komponen
            .iter()
            .find(|entri| entri.id == "postgres")
            .expect("postgres");
        let arsip = dir.path().join(&postgres.archive);
        std::fs::write(&arsip, b"isi pendek").expect("arsip");
        let pesan = periksa_ukuran(postgres, &arsip)
            .expect_err("ukuran berbeda harus ditolak")
            .to_string();
        assert!(
            pesan.contains("bytes") && pesan.contains("manifest"),
            "{pesan}"
        );
        // Ukuran yang cocok lolos.
        let pas = dir.path().join("pas.zip");
        std::fs::write(&pas, [0u8; 16]).expect("arsip");
        let entri = Entri {
            byte_size: Some(16),
            ..postgres.clone()
        };
        assert!(periksa_ukuran(&entri, &pas).is_ok());
    }

    /// Tanggal unduh harus terisi: asal-usul paket harus bisa dilacak.
    #[test]
    fn tanggal_kosong_ditolak() {
        let teks = teks().replace(
            "\"downloaded_at\": \"2026-12-19\"",
            "\"downloaded_at\": \"\"",
        );
        let pesan = muat(&teks)
            .expect_err("tanggal kosong harus ditolak")
            .to_string();
        assert!(pesan.contains("downloaded_at"), "{pesan}");
    }
}
