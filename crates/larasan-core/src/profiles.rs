//! Profil multi-stack: kumpulan service yang dinyalakan bersama.
//!
//! Profil bukan hanya daftar service: profil menyatakan web server dan versi
//! PHP yang dipakai, supaya menjalankan profil benar-benar mengubah susunan
//! yang jalan, bukan sekadar menyalakan service yang sama.

use serde::{Deserialize, Serialize};

use crate::bootstrap::DEFAULT_PHP_BRANCH;
use crate::error::{Error, Result};

/// Web server yang bisa dipilih profil.
pub const WEB_SERVERS: [&str; 2] = ["apache", "nginx"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// ID service yang dinyalakan, urut sesuai kebutuhan start.
    pub services: Vec<String>,
    /// Web server yang dipakai profil ini. Profil tanpa web server (misalnya
    /// hanya database) membiarkannya kosong.
    #[serde(default)]
    pub web_server: Option<String>,
    /// Versi PHP yang dipakai, kalau profil ini memakai PHP.
    #[serde(default)]
    pub php_version: Option<String>,
}

impl Profile {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        services: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            services,
            web_server: None,
            php_version: None,
        }
    }

    /// Profil memakai web server ini.
    pub fn with_web_server(mut self, web_server: impl Into<String>) -> Self {
        self.web_server = Some(web_server.into());
        self
    }

    /// Profil memakai PHP versi ini.
    pub fn with_php(mut self, version: impl Into<String>) -> Self {
        self.php_version = Some(version.into());
        self
    }
}

/// Profil bawaan. Service yang not installed akan dilaporkan sebagai
/// "dilewati" saat profil dijalankan, bukan dianggap berhasil.
pub fn default_profiles() -> Vec<Profile> {
    vec![
        Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        )
        .with_web_server("apache")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new(
            "Web modern",
            "Nginx, PHP",
            vec!["nginx".into(), "php".into()],
        )
        .with_web_server("nginx")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new(
            "Node",
            "Nginx sebagai proxy, Node.js",
            vec!["nginx".into(), "node".into()],
        )
        .with_web_server("nginx"),
        Profile::new(
            "Python",
            "Nginx sebagai proxy, Python",
            vec!["nginx".into(), "python".into()],
        )
        .with_web_server("nginx"),
        Profile::new("Minimal", "MySQL saja", vec!["mysql".into()]),
    ]
}

pub fn validate_profile(profile: &Profile) -> Result<()> {
    if profile.name.trim().is_empty() {
        return Err(Error::config("profile name must not be empty"));
    }
    if profile.services.is_empty() {
        return Err(Error::config(format!(
            "profile '{}' has no services",
            profile.name
        )));
    }
    Ok(())
}

/// Komponen katalog yang menjalankan sebuah id layanan.
///
/// Profil menyebut id layanan ("mysql"), sedangkan katalog menyebut id
/// komponen ("mariadb"). Pemetaan ini yang membuat pertanyaan "layanan ini
/// masih punya komponen?" bisa dijawab dari katalog, bukan dari daftar tetap
/// di dalam profil.
fn komponen_layanan(id: &str) -> Option<&'static str> {
    match id {
        "apache" => Some("apache"),
        "nginx" => Some("nginx"),
        "php" => Some("php"),
        "mysql" => Some("mariadb"),
        "node" => Some("node"),
        "python" => Some("python"),
        "ngrok" => Some("ngrok"),
        _ => None,
    }
}

/// Apakah layanan ini masih punya komponen di katalog Larasan.
///
/// Dipakai saat state dimuat: layanan yang komponennya sudah tidak ada (mis.
/// "postgres" setelah PostgreSQL dihapus) dibuang dari profil tersimpan, supaya
/// panel Profiles tidak lagi menampilkan sesuatu yang tidak bisa dijalankan.
pub fn layanan_punya_komponen(id: &str) -> bool {
    match komponen_layanan(id) {
        Some(komponen) => crate::catalog::find_template(komponen).is_some(),
        None => false,
    }
}

/// Apa yang harus diterapkan engine saat profil dijalankan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePlan {
    /// Web server yang dipakai, sudah dinormalkan.
    pub web_server: Option<String>,
    /// Versi PHP yang dipakai.
    pub php_version: Option<String>,
    /// Service yang dinyalakan, web server lebih dulu.
    pub services: Vec<String>,
}

/// Menyiapkan profil untuk dijalankan: memeriksa isinya, lalu mengembalikan
/// web server, versi PHP, dan urutan service. Engine memakai ini untuk
/// menerapkan pengaturan sebelum menyalakan service.
pub fn plan(profile: &Profile) -> Result<ProfilePlan> {
    validate_profile(profile)?;

    let web_server = match &profile.web_server {
        Some(value) => {
            let lowered = value.trim().to_ascii_lowercase();
            if !WEB_SERVERS.contains(&lowered.as_str()) {
                return Err(Error::config(format!(
                    "profile '{}' uses an unknown web server '{value}'",
                    profile.name
                )));
            }
            if !profile
                .services
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&lowered))
            {
                return Err(Error::config(format!(
                    "profile '{}' declares web server '{lowered}' but does not start it",
                    profile.name
                )));
            }
            Some(lowered)
        }
        None => None,
    };

    let php_version = match &profile.php_version {
        Some(value) => {
            let trimmed = value.trim().to_string();
            validate_php_version(&trimmed)?;
            Some(trimmed)
        }
        None => None,
    };

    // Web server dinyalakan lebih dulu supaya situs tidak menunjuk server yang
    // belum jalan.
    let mut services: Vec<String> = Vec::new();
    if let Some(web_server) = &web_server {
        services.push(web_server.clone());
    }
    for service in &profile.services {
        if !services.iter().any(|id| id.eq_ignore_ascii_case(service)) {
            services.push(service.clone());
        }
    }

    Ok(ProfilePlan {
        web_server,
        php_version,
        services,
    })
}

fn validate_php_version(version: &str) -> Result<()> {
    let parts: Vec<&str> = version.split('.').collect();
    let valid = (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if !valid {
        return Err(Error::config(format!(
            "PHP version '{version}' is not a version number"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profil_bawaan_valid() {
        for profile in default_profiles() {
            validate_profile(&profile).expect("profil bawaan harus valid");
        }
    }

    #[test]
    fn profil_kosong_ditolak() {
        let profile = Profile::new("Kosong", "", vec![]);
        assert!(validate_profile(&profile).is_err());
    }

    #[test]
    fn profil_bisa_disimpan_sebagai_json() {
        let profile = Profile::new("Web klasik", "Apache, PHP, MySQL", vec!["apache".into()]);
        let text = serde_json::to_string(&profile).expect("serialize");
        let back: Profile = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(profile, back);
    }
}

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn profil_bawaan_menyebut_web_server() {
        let any = default_profiles().iter().any(|profile| {
            serde_json::to_value(profile)
                .expect("json")
                .get("web_server")
                .is_some()
        });
        assert!(any, "profil harus menyatakan web server yang dipakai");
    }

    #[test]
    fn profil_web_menyebut_versi_php() {
        for profile in default_profiles() {
            if profile.web_server.is_some() && profile.services.iter().any(|id| id == "php") {
                assert!(
                    profile.php_version.is_some(),
                    "profil '{}' memakai PHP tapi tidak menyebut versinya",
                    profile.name
                );
            }
        }
    }

    #[test]
    fn profil_node_dan_python_memakai_nginx_tanpa_php() {
        for name in ["Node", "Python"] {
            let profile = default_profiles()
                .into_iter()
                .find(|profile| profile.name == name)
                .expect(name);
            assert_eq!(profile.web_server.as_deref(), Some("nginx"), "{name}");
            assert!(profile.php_version.is_none(), "{name}");
        }
    }

    #[test]
    fn rencana_membawa_web_server_dan_php_di_depan() {
        let profile = default_profiles()
            .into_iter()
            .find(|profile| profile.name == "Web modern")
            .expect("Web modern");
        let plan = plan(&profile).expect("plan");
        assert_eq!(plan.web_server.as_deref(), Some("nginx"));
        assert_eq!(plan.php_version.as_deref(), Some(DEFAULT_PHP_BRANCH));
        assert_eq!(plan.services.first().map(String::as_str), Some("nginx"));
        assert_eq!(plan.services.len(), 2, "service tidak boleh dobel");
    }

    #[test]
    fn web_server_asing_ditolak() {
        let mut profile = Profile::new("Aneh", "", vec!["lighttpd".into()]);
        profile.web_server = Some("lighttpd".into());
        assert!(plan(&profile).is_err());
    }

    #[test]
    fn web_server_harus_ikut_dinyalakan() {
        let mut profile = Profile::new("Setengah", "", vec!["mysql".into()]);
        profile.web_server = Some("apache".into());
        assert!(plan(&profile).is_err());
    }

    #[test]
    fn versi_php_aneh_ditolak() {
        let mut profile = Profile::new("Aneh", "", vec!["php".into()]);
        profile.php_version = Some("8.4; rm -rf /".into());
        assert!(plan(&profile).is_err());
    }

    #[test]
    fn profil_lama_tanpa_kolom_baru_tetap_terbaca() {
        let json = r#"{"name":"Lama","description":"","services":["mysql"]}"#;
        let profile: Profile = serde_json::from_str(json).expect("deserialize");
        assert!(profile.web_server.is_none());
        assert!(profile.php_version.is_none());
    }
}
