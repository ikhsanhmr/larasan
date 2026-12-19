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

use serde::Deserialize;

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
}

/// Id yang wajib ada di manifest bawaan.
pub const WAJIB: [&str; 3] = ["apache", "php", "mariadb"];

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

#[cfg(test)]
mod tests {
    use super::*;

    /// Manifest yang ditanam di aplikasi harus lolos aturannya sendiri.
    #[test]
    fn manifest_bawaan_lengkap_dan_terpatok() {
        let manifest = semua().expect("manifest bawaan harus lolos pemeriksaan");
        assert_eq!(manifest.komponen.len(), 3);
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
