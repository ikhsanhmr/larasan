//! State aplikasi yang disimpan di `data/state.json`.
//!
//! Penulisan bersifat atomik (tulis ke file sementara lalu rename) supaya
//! listrik mati saat menyimpan tidak meninggalkan file setengah jadi. Kalau
//! file rusak, Larasan stopped dengan pesan jelas dan tidak menimpa state
//! lama dengan state kosong.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::profiles::{default_profiles, Profile};

pub const SCHEMA_VERSION: u32 = 1;

/// `#[serde(default)]` di tingkat struct: payload parsial dari webview (mis.
/// hanya `theme`) tetap sah, dan field yang tidak dikirim memakai nilai bawaan
/// bukan menggagalkan seluruh penyimpanan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub tld: String,
    pub http_port: u16,
    pub https_port: u16,
    pub mysql_port: u16,
    pub php_fastcgi_port: u16,
    pub web_server: String,
    pub hosts_path: Option<PathBuf>,
    pub backup_keep: usize,
    pub autostart_on_launch: bool,
    /// Folder PHP yang sudah terpasang di Windows, kalau pengguna memilihnya.
    #[serde(default)]
    pub system_php_dir: Option<PathBuf>,
    /// Tema antarmuka: light, dark, atau blue.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Unduh pembaruan di latar belakang begitu aplikasi dibuka. Pemasangan
    /// tetap menunggu pengguna menekan tombol.
    #[serde(default = "default_auto_download_updates")]
    pub auto_download_updates: bool,
}

pub fn default_theme() -> String {
    "light".to_string()
}

/// Unduhan pembaruan otomatis menyala sejak awal; pengguna bisa mematikannya
/// di Preferences.
pub fn default_auto_download_updates() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tld: "test".to_string(),
            http_port: 80,
            https_port: 443,
            mysql_port: 3306,
            php_fastcgi_port: 9000,
            web_server: "apache".to_string(),
            hosts_path: None,
            backup_keep: 7,
            autostart_on_launch: false,
            system_php_dir: None,
            theme: default_theme(),
            auto_download_updates: default_auto_download_updates(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentState {
    pub versions: Vec<String>,
    pub active: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SiteState {
    pub paused: bool,
    pub tls: bool,
    pub note: String,
    /// Versi PHP yang dipakai situs ini. `None` berarti mengikuti versi PHP
    /// aktif. Berkas state dari versi lama tidak memuat field ini, jadi
    /// dibaca sebagai `None`.
    #[serde(default)]
    pub php_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    /// Nomor schema berkas. Berkas dari versi Larasan yang belum menulis
    /// field ini terbaca sebagai schema 0, lalu dimigrasikan.
    #[serde(default = "legacy_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub components: BTreeMap<String, ComponentState>,
    #[serde(default)]
    pub sites: BTreeMap<String, SiteState>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// Service yang diminta menyala; dipakai untuk memulihkan kondisi setelah
    /// aplikasi dibuka lagi. Berkas lama belum punya field ini, dan tanpa
    /// `serde(default)` seluruh state ditolak hanya karena field yang belum
    /// ada.
    #[serde(default)]
    pub desired_running: BTreeMap<String, bool>,
    /// Catatan yang muncul saat berkas dimuat: cadangan yang dipakai karena
    /// berkas utama rusak, atau TLD yang dijatuhkan ke nilai aman. Tidak ikut
    /// ditulis ke state.json; UI menampilkannya di banner.
    #[serde(skip)]
    pub load_notes: Vec<String>,
}

/// Berkas dari versi yang belum menulis `schema_version`.
fn legacy_schema_version() -> u32 {
    0
}

impl Default for State {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        for profile in default_profiles() {
            profiles.insert(profile.name.clone(), profile);
        }
        Self {
            schema_version: SCHEMA_VERSION,
            settings: Settings::default(),
            components: BTreeMap::new(),
            sites: BTreeMap::new(),
            profiles,
            desired_running: BTreeMap::new(),
            load_notes: Vec::new(),
        }
    }
}

/// Tanggal dan waktu **UTC** dalam bentuk yang aman untuk nama berkas
/// (`20261218-193000`). UTC dipakai supaya nama berkas cadangan tidak
/// bertabrakan saat jam mesin diubah atau zona waktunya berbeda.
pub(crate) fn timestamp_nama_berkas() -> String {
    let detik = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0);
    let hari = (detik / 86_400) as i64;
    let sisa = detik % 86_400;
    let (tahun, bulan, tanggal) = tanggal_dari_hari(hari);
    format!(
        "{tahun:04}{bulan:02}{tanggal:02}-{:02}{:02}{:02}",
        sisa / 3600,
        (sisa % 3600) / 60,
        sisa % 60
    )
}

/// Tanggal dan waktu UTC dengan penanda zona (`2026-12-18T12:52:36Z`).
///
/// Dipakai baris `logs/security.log`: berkas itu dibaca orang lain beberapa
/// hari kemudian, dan cap waktu tanpa penanda zona mudah salah dibaca sebagai
/// waktu lokal.
pub fn timestamp_utc_iso() -> String {
    let detik = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0);
    let hari = (detik / 86_400) as i64;
    let sisa = detik % 86_400;
    let (tahun, bulan, tanggal) = tanggal_dari_hari(hari);
    format!(
        "{tahun:04}-{bulan:02}-{tanggal:02}T{:02}:{:02}:{:02}Z",
        sisa / 3600,
        (sisa % 3600) / 60,
        sisa % 60
    )
}

/// Tanggal sipil (UTC) dari jumlah hari sejak 1970-01-01.
fn tanggal_dari_hari(hari: i64) -> (i64, u32, u32) {
    let z = hari + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let tahun = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let tanggal = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let bulan = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if bulan <= 2 { tahun + 1 } else { tahun }, bulan, tanggal)
}

/// Membaca berkas state utama. `Ok(None)` berarti berkasnya belum ada, dan
/// `Err` membawa alasan yang bisa ditampilkan kalau tidak ada cadangan yang
/// bisa dipakai.
fn read_state(path: &Path) -> std::result::Result<Option<State>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<State>(&text) {
            Ok(state) => Ok(Some(state)),
            Err(err) => Err(format!("state at {} is corrupt ({err})", path.display())),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!(
            "state at {} could not be read ({err})",
            path.display()
        )),
    }
}

impl State {
    pub fn load(path: &Path) -> Result<Self> {
        let mut notes: Vec<String> = Vec::new();
        let mut state = match read_state(path) {
            Ok(Some(state)) => Some(state),
            Ok(None) => return Ok(State::default()),
            Err(message) => {
                notes.push(message);
                None
            }
        };

        // Berkas utama tidak bisa dipakai: coba cadangan terbaru dulu, lalu
        // yang lebih lama, sebelum menyerah. Pengguna versi lama yang
        // state.json-nya rusak tidak boleh terkunci dari aplikasinya.
        if state.is_none() {
            for cadangan in [
                path.with_extension("json.bak"),
                path.with_extension("json.bak2"),
            ] {
                match std::fs::read_to_string(&cadangan) {
                    Ok(text) => match serde_json::from_str::<State>(&text) {
                        Ok(parsed) => {
                            notes.push(format!(
                                "state at {} could not be used, so Larasan loaded the last readable copy from {}",
                                path.display(),
                                cadangan.display()
                            ));
                            state = Some(parsed);
                            break;
                        }
                        Err(err) => notes.push(format!(
                            "the backup {} is not usable either ({err})",
                            cadangan.display()
                        )),
                    },
                    Err(_) => continue,
                }
            }
        }

        let Some(mut state) = state else {
            return Err(Error::config(format!(
                "state at {} is corrupt and was not overwritten ({}). Fix or move that file first",
                path.display(),
                notes.join("; ")
            )));
        };

        state.load_notes = notes;
        state.upgrade()?;
        Ok(state)
    }

    /// Mengganti nama berkas state yang tidak bisa dibaca, supaya aplikasi
    /// bisa dibuka dengan pengaturan bawaan tanpa pengguna harus menyentuh
    /// folder data sendiri. Berkas lamanya tidak dihapus, hanya diberi akhiran
    /// tanggal dan waktu.
    pub fn quarantine(path: &Path) -> Result<Option<PathBuf>> {
        if !path.exists() {
            return Ok(None);
        }
        let target = path.with_extension(format!("json.corrupt-{}", timestamp_nama_berkas()));
        std::fs::rename(path, &target).map_err(|err| Error::io(path, err))?;
        Ok(Some(target))
    }

    /// Menyesuaikan state yang baru dimuat ke schema sekarang, lalu
    /// menjatuhkan nilai yang tidak bisa dipakai ke nilai aman. Dipakai
    /// `load` dan juga pemulihan cadangan, yang bisa membawa state lama.
    pub fn upgrade(&mut self) -> Result<()> {
        self.migrate()?;
        self.sanitize();
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        if self.schema_version > SCHEMA_VERSION {
            return Err(Error::config(format!(
                "the state was written by a newer Larasan (schema {} while this build knows {SCHEMA_VERSION}). Install that newer version instead of downgrading it",
                self.schema_version
            )));
        }
        while self.schema_version < SCHEMA_VERSION {
            match self.schema_version {
                0 => self.migrate_v0_to_v1(),
                lain => {
                    return Err(Error::config(format!(
                        "there is no migration from state schema {lain}"
                    )))
                }
            }
        }
        Ok(())
    }

    /// Schema 0 adalah berkas dari versi yang belum menulis nomor schema:
    /// field baru diisi nilai bawaan, dan profil bawaan dipulihkan kalau
    /// daftarnya kosong.
    fn migrate_v0_to_v1(&mut self) {
        if self.profiles.is_empty() {
            for profile in default_profiles() {
                self.profiles.insert(profile.name.clone(), profile);
            }
        }
        if self.settings.theme.trim().is_empty() {
            self.settings.theme = default_theme();
        }
        if self.settings.backup_keep == 0 {
            self.settings.backup_keep = 7;
        }
        if self.settings.tld.trim().is_empty() {
            self.settings.tld = "test".to_string();
        }
        self.schema_version = 1;
    }

    /// TLD yang tidak sah tidak boleh membuat aplikasi tidak bisa dibuka.
    /// Nilainya dijatuhkan ke "test" dan alasannya dicatat untuk banner.
    fn sanitize(&mut self) {
        if let Err(err) = crate::engine::validate_tld(&self.settings.tld) {
            self.load_notes.push(format!(
                "the TLD {:?} in the saved state cannot be used ({err}), so Larasan runs with \"test\" until you set another one in Preferences",
                self.settings.tld
            ));
            self.settings.tld = "test".to_string();
        }
        self.rapikan_profil();
    }

    /// Membuang layanan yang komponennya sudah tidak ada di katalog dari setiap
    /// profil tersimpan, dan menyegarkan deskripsi profil bawaan yang namanya
    /// sama dengan profil bawaan sekarang.
    ///
    /// Ini yang membuat pengguna lama tidak lagi melihat "PostgreSQL" di panel
    /// Profiles setelah PostgreSQL dihapus: profilnya tersimpan di state.json,
    /// dan tanpa langkah ini isinya tidak pernah disegarkan. Profil buatan
    /// pengguna tidak diubah selain pembuangan layanan yang memang tidak ada
    /// komponennya.
    fn rapikan_profil(&mut self) {
        let deskripsi_bawaan: BTreeMap<String, String> = default_profiles()
            .into_iter()
            .map(|profil| (profil.name, profil.description))
            .collect();
        for profil in self.profiles.values_mut() {
            profil
                .services
                .retain(|id| crate::profiles::layanan_punya_komponen(id));
            if let Some(deskripsi) = deskripsi_bawaan.get(&profil.name) {
                profil.description = deskripsi.clone();
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| Error::config(format!("state could not be serialized: {e}")))?;
        let temp = path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&temp).map_err(|e| Error::io(&temp, e))?;
            file.write_all(text.as_bytes())
                .map_err(|e| Error::io(&temp, e))?;
            // Tanpa sync_all, isi berkas bisa kosong walau namanya sudah
            // berganti ketika listrik mati di tengah rename.
            file.sync_all().map_err(|e| Error::io(&temp, e))?;
        }
        if path.exists() {
            let backup = path.with_extension("json.bak");
            let older = path.with_extension("json.bak2");
            // Cadangan lama digeser dulu, dan hanya ditulis kalau isinya
            // memang JSON yang sah.
            if backup.exists() {
                let _ = std::fs::copy(&backup, &older);
            }
            let readable = std::fs::read_to_string(path)
                .ok()
                .and_then(|text| serde_json::from_str::<State>(&text).ok())
                .is_some();
            if readable {
                let _ = std::fs::copy(path, &backup);
            }
        }
        std::fs::rename(&temp, path).map_err(|e| Error::io(path, e))?;
        Ok(())
    }

    pub fn component(&self, id: &str) -> ComponentState {
        self.components.get(id).cloned().unwrap_or_default()
    }

    pub fn set_active(&mut self, id: &str, version: &str) {
        let entry = self.components.entry(id.to_string()).or_default();
        if !entry.versions.iter().any(|v| v == version) {
            entry.versions.push(version.to_string());
        }
        entry.active = Some(version.to_string());
    }

    pub fn site_state(&self, name: &str) -> SiteState {
        self.sites.get(name).cloned().unwrap_or_default()
    }

    pub fn set_site_paused(&mut self, name: &str, paused: bool) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.paused = paused;
    }

    /// Menyetel versi PHP satu situs. `None` berarti mengikuti versi aktif.
    pub fn set_site_php(&mut self, name: &str, version: Option<String>) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.php_version = version;
    }

    pub fn set_site_tls(&mut self, name: &str, tls: bool) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.tls = tls;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_default_punya_profil_bawaan() {
        let state = State::default();
        assert!(state.profiles.contains_key("Web klasik"));
        assert_eq!(state.settings.tld, "test");
    }

    #[test]
    fn pembaruan_otomatis_hidup_untuk_berkas_lama() {
        // Berkas dari versi sebelumnya belum punya field ini. Bawaannya harus
        // hidup: `bool` tanpa serde default akan terbaca `false` dan
        // mematikan fitur diam-diam.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"schema_version":1,"settings":{"tld":"test","theme":"dark"}}"#,
        )
        .expect("tulis");
        let loaded = State::load(&path).expect("muat");
        assert!(loaded.settings.auto_download_updates);
        assert_eq!(loaded.settings.theme, "dark");
    }

    #[test]
    fn simpan_dan_muat_bolak_balik() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("data").join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.set_site_paused("blog", true);
        state.save(&path).expect("simpan");

        let loaded = State::load(&path).expect("muat");
        assert_eq!(loaded.component("php").active, Some("8.3.14".to_string()));
        assert!(loaded.site_state("blog").paused);
    }

    #[test]
    fn file_rusak_tidak_ditimpa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{ rusak").expect("tulis");
        let result = State::load(&path);
        assert!(result.is_err());
        let text = std::fs::read_to_string(&path).expect("masih ada");
        assert_eq!(text, "{ rusak");
    }

    #[test]
    fn file_hilang_menghasilkan_state_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = State::load(&dir.path().join("missing.json")).expect("default");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn simpan_membuat_cadangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let state = State::default();
        state.save(&path).expect("simpan 1");
        state.save(&path).expect("simpan 2");
        assert!(path.with_extension("json.bak").exists());
    }

    #[test]
    fn tld_tidak_sah_dijatuhkan_ke_test_dengan_catatan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.settings.tld = "test\nInclude C:/jahat.conf".to_string();
        state.save(&path).expect("simpan");
        // B-06: TLD yang menyuntikkan direktif tidak boleh mengunci aplikasi.
        let loaded = State::load(&path).expect("aplikasi harus tetap bisa dibuka");
        assert_eq!(loaded.settings.tld, "test");
        assert!(
            loaded.load_notes.iter().any(|note| note.contains("TLD")),
            "banner harus mendapat catatan, dapat: {:?}",
            loaded.load_notes
        );
    }

    #[test]
    fn state_rusak_dipulihkan_dari_cadangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.save(&path).expect("simpan 1");
        state.set_active("php", "8.4.1");
        state.save(&path).expect("simpan 2");
        assert!(path.with_extension("json.bak").exists());
        std::fs::write(&path, "{ rusak").expect("rusakkan");

        let loaded = State::load(&path).expect("cadangan harus dipakai");
        assert_eq!(
            loaded.component("php").active,
            Some("8.3.14".to_string()),
            "isi cadangan yang dipakai"
        );
        assert!(
            loaded
                .load_notes
                .iter()
                .any(|note| note.contains("json.bak")),
            "banner harus menyebut cadangan yang dipakai, dapat: {:?}",
            loaded.load_notes
        );
        // Berkas rusak tidak ditimpa diam-diam.
        assert_eq!(
            std::fs::read_to_string(&path).expect("masih ada"),
            "{ rusak"
        );
    }

    #[test]
    fn cadangan_kedua_dipakai_kalau_cadangan_pertama_rusak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.save(&path).expect("simpan 1");
        state.set_active("php", "8.4.1");
        state.save(&path).expect("simpan 2");
        state.set_active("php", "8.4.2");
        state.save(&path).expect("simpan 3");
        assert!(path.with_extension("json.bak2").exists());
        std::fs::write(&path, "{ rusak").expect("rusakkan utama");
        std::fs::write(path.with_extension("json.bak"), "{ rusak juga").expect("rusakkan bak");

        let loaded = State::load(&path).expect("cadangan kedua harus dipakai");
        assert_eq!(
            loaded.component("php").active,
            Some("8.3.14".to_string()),
            "isi cadangan kedua"
        );
    }

    #[test]
    fn state_tanpa_schema_dan_tanpa_desired_running_tetap_dimuat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        // Bentuk berkas dari versi sebelum ada schema_version, desired_running,
        // dan theme.
        let lama = serde_json::json!({
            "settings": { "tld": "lokal", "http_port": 8080 },
            "components": { "php": { "versions": ["8.3.14"], "active": "8.3.14" } },
            "sites": {},
            "profiles": {}
        });
        std::fs::write(&path, serde_json::to_string_pretty(&lama).unwrap()).expect("tulis");

        let loaded = State::load(&path).expect("state lama harus tetap terbuka");
        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert_eq!(loaded.settings.tld, "lokal");
        assert_eq!(loaded.settings.http_port, 8080);
        assert_eq!(
            loaded.settings.backup_keep, 7,
            "nilai bawaan untuk field baru"
        );
        assert!(
            !loaded.profiles.is_empty(),
            "profil bawaan harus dipulihkan saat migrasi"
        );
        assert!(loaded.desired_running.is_empty());
        assert!(loaded.load_notes.is_empty(), "migrasi biasa tidak berisik");
    }

    #[test]
    fn tanggal_dari_hari_mengikuti_kalender() {
        assert_eq!(tanggal_dari_hari(0), (1970, 1, 1));
        assert_eq!(tanggal_dari_hari(365), (1971, 1, 1));
        // 2026-12-18 adalah 20805 hari setelah 1970-01-01.
        assert_eq!(tanggal_dari_hari(20_805), (2026, 12, 18));
    }

    #[test]
    fn berkas_state_rusak_diganti_nama_bukan_dihapus() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{ rusak").expect("tulis");

        let pindah = State::quarantine(&path).expect("pindah").expect("ada");
        assert!(!path.exists(), "berkas lama harus pindah, bukan tinggal");
        assert_eq!(
            std::fs::read_to_string(&pindah).expect("isi"),
            "{ rusak",
            "isi berkas lama harus utuh"
        );
        assert!(
            pindah
                .file_name()
                .map(|nama| nama.to_string_lossy().starts_with("state.json.corrupt-"))
                .unwrap_or(false),
            "nama berkas harus memuat state.json.corrupt-: {:?}",
            pindah
        );
        // Setelah dipindah, Larasan membuka dengan pengaturan bawaan.
        let state = State::load(&path).expect("bawaan");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn state_dari_versi_lebih_baru_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let state = State {
            schema_version: SCHEMA_VERSION + 5,
            ..State::default()
        };
        state.save(&path).expect("simpan");
        assert!(
            State::load(&path).is_err(),
            "state dari versi lebih baru tidak boleh dimuat sebagai state sekarang"
        );
    }

    #[test]
    fn state_lama_dengan_postgres_port_tetap_terbuka() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        // Bentuk berkas dari versi yang masih mengelola PostgreSQL: field
        // postgres_port ada di dalam settings. Field yang tidak dikenal harus
        // diabaikan, bukan membuat seluruh state ditolak.
        let lama = serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "settings": {
                "tld": "test",
                "http_port": 8080,
                "https_port": 8443,
                "mysql_port": 3307,
                "postgres_port": 5433,
                "php_fastcgi_port": 9001,
                "web_server": "nginx",
                "hosts_path": null,
                "backup_keep": 5,
                "autostart_on_launch": false,
                "system_php_dir": null,
                "theme": "dark"
            },
            "components": {},
            "sites": {},
            "profiles": {},
            "desired_running": { "mysql": true, "postgres": true }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&lama).unwrap()).expect("tulis");

        let loaded = State::load(&path).expect("berkas pengaturan lama harus tetap terbuka");
        assert_eq!(loaded.settings.http_port, 8080);
        assert_eq!(loaded.settings.mysql_port, 3307);
        assert_eq!(loaded.settings.php_fastcgi_port, 9001);
        assert_eq!(loaded.settings.web_server, "nginx");
        assert_eq!(loaded.settings.backup_keep, 5);
        assert_eq!(loaded.settings.theme, "dark");
        assert!(
            loaded.load_notes.is_empty(),
            "field yang tidak dikenal tidak boleh menjadi catatan galat: {:?}",
            loaded.load_notes
        );

        // Saat disimpan ulang, field yang sudah tidak ada tidak ditulis lagi.
        loaded.save(&path).expect("simpan ulang");
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert!(
            !isi.contains("postgres_port"),
            "state baru tidak boleh lagi memuat postgres_port: {isi}"
        );
    }

    #[test]
    fn profil_lama_tanpa_komponen_dibersihkan_saat_dimuat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        // Profil tersimpan dari versi yang masih mengelola PostgreSQL, plus
        // satu profil buatan pengguna.
        let lama = serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "settings": { "tld": "test" },
            "components": {},
            "sites": {},
            "profiles": {
                "Web modern": {
                    "name": "Web modern",
                    "description": "Nginx, PHP, PostgreSQL",
                    "services": ["nginx", "php", "postgres"],
                    "web_server": "nginx",
                    "php_version": "8.3.14"
                },
                "Produksi": {
                    "name": "Produksi",
                    "description": "Profil saya sendiri",
                    "services": ["php", "postgres", "apache"]
                }
            },
            "desired_running": {}
        });
        std::fs::write(&path, serde_json::to_string_pretty(&lama).unwrap()).expect("tulis");

        let loaded = State::load(&path).expect("state lama harus tetap terbuka");
        let modern = loaded.profiles.get("Web modern").expect("Web modern");
        assert_eq!(
            modern.services,
            vec!["nginx".to_string(), "php".to_string()],
            "layanan tanpa komponen harus dibuang dari profil"
        );
        assert_eq!(
            modern.description, "Nginx, PHP",
            "deskripsi profil bawaan harus ikut disegarkan"
        );
        let sendiri = loaded.profiles.get("Produksi").expect("Produksi");
        assert_eq!(
            sendiri.services,
            vec!["php".to_string(), "apache".to_string()],
            "profil buatan pengguna hanya kehilangan layanan yang tidak ada"
        );
        assert_eq!(
            sendiri.description, "Profil saya sendiri",
            "deskripsi profil buatan pengguna tidak diubah"
        );
        for profil in loaded.profiles.values() {
            for layanan in &profil.services {
                assert!(
                    crate::profiles::layanan_punya_komponen(layanan),
                    "profil {} masih memuat layanan tanpa komponen: {layanan}",
                    profil.name
                );
            }
            assert!(
                !profil.description.contains("PostgreSQL"),
                "deskripsi profil {} masih menyebut PostgreSQL",
                profil.name
            );
        }
    }

    #[test]
    fn state_dengan_tld_sah_dimuat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.settings.tld = "lokal".to_string();
        state.save(&path).expect("simpan");
        let loaded = State::load(&path).expect("muat");
        assert_eq!(loaded.settings.tld, "lokal");
    }
}
