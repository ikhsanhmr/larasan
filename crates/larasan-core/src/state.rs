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
    pub schema_version: u32,
    pub settings: Settings,
    pub components: BTreeMap<String, ComponentState>,
    pub sites: BTreeMap<String, SiteState>,
    pub profiles: BTreeMap<String, Profile>,
    /// Service yang diminta menyala; dipakai untuk memulihkan kondisi setelah
    /// aplikasi dibuka lagi.
    pub desired_running: BTreeMap<String, bool>,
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
        }
    }
}

impl State {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let state: State = serde_json::from_str(&text).map_err(|e| {
                    Error::config(format!(
                        "state at {} is corrupt and was not overwritten ({e}). Fix or move that file first",
                        path.display()
                    ))
                })?;
                // TLD dari berkas bisa disunting tangan, dan nilainya masuk
                // ke httpd.conf, nginx.conf, dan hosts. Nilai yang tidak sah
                // bisa menyuntikkan direktif, jadi state seperti itu ditolak
                // dengan pesan yang menyebut berkasnya.
                if let Err(err) = crate::engine::validate_tld(&state.settings.tld) {
                    return Err(Error::config(format!(
                        "state at {} has an unusable TLD and was not loaded ({err}). Fix or move that file first",
                        path.display()
                    )));
                }
                Ok(state)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(err) => Err(Error::io(path, err)),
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
    fn state_dengan_tld_tidak_sah_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.settings.tld = "test\nInclude C:/jahat.conf".to_string();
        state.save(&path).expect("simpan");
        let loaded = State::load(&path);
        assert!(
            loaded.is_err(),
            "TLD yang menyuntikkan direktif harus ditolak"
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
