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
    pub postgres_port: u16,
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
}

pub fn default_theme() -> String {
    "light".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tld: "test".to_string(),
            http_port: 80,
            https_port: 443,
            mysql_port: 3306,
            postgres_port: 5432,
            php_fastcgi_port: 9000,
            web_server: "apache".to_string(),
            hosts_path: None,
            backup_keep: 7,
            autostart_on_launch: false,
            system_php_dir: None,
            theme: default_theme(),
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
