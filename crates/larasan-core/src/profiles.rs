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
            "Web classic",
            "Apache, PHP and MariaDB",
            vec!["apache".into(), "php".into(), "mysql".into()],
        )
        .with_web_server("apache")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new(
            "Web modern",
            "Nginx and PHP",
            vec!["nginx".into(), "php".into()],
        )
        .with_web_server("nginx")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new("Minimal", "MariaDB only", vec!["mysql".into()]),
    ]
}

/// Profil bawaan versi sebelumnya, apa adanya.
///
/// Dipakai migrasi: hanya profil yang isinya masih persis seperti bawaan lama
/// yang diganti. Profil yang sudah disunting pengguna tidak disentuh.
fn profil_bawaan_lama() -> Vec<Profile> {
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

/// Profil bawaan versi 2: isinya sudah bahasa Inggris, tetapi namanya masih
/// bahasa Indonesia.
///
/// Dipakai migrasi v2 -> v3 yang mengganti nama profil bawaan. Nama adalah
/// kunci penyimpanan profil, jadi penggantiannya harus hati-hati: kunci lama
/// dihapus dan kunci baru diisi, bukan keduanya.
fn profil_bawaan_v2() -> Vec<Profile> {
    vec![
        Profile::new(
            "Web klasik",
            "Apache, PHP and MariaDB",
            vec!["apache".into(), "php".into(), "mysql".into()],
        )
        .with_web_server("apache")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new(
            "Web modern",
            "Nginx and PHP",
            vec!["nginx".into(), "php".into()],
        )
        .with_web_server("nginx")
        .with_php(DEFAULT_PHP_BRANCH),
        Profile::new("Minimal", "MariaDB only", vec!["mysql".into()]),
    ]
}

/// Mengganti nama profil bawaan versi 2 menjadi nama versi sekarang.
///
/// Hanya profil yang isinya persis sama dengan bawaan v2 yang diganti namanya;
/// profil yang disunting pengguna dibiarkan. Kalau nama tujuan sudah dipakai
/// profil lain, profil lama dibiarkan apa adanya: menimpa profil pengguna demi
/// kerapian nama bukan pertukaran yang sepadan.
pub fn segarkan_nama_profil_bawaan(profiles: &mut std::collections::BTreeMap<String, Profile>) {
    for lama in profil_bawaan_v2() {
        let Some(ada) = profiles.get(&lama.name).cloned() else {
            continue;
        };
        if ada != lama {
            continue;
        }
        let Some(baru) = default_profiles()
            .into_iter()
            .find(|baru| baru.services == lama.services)
        else {
            continue;
        };
        if baru.name == lama.name {
            continue;
        }
        if profiles.contains_key(&baru.name) {
            continue;
        }
        profiles.remove(&lama.name);
        let kunci = baru.name.clone();
        profiles.insert(kunci, baru);
    }
}

/// Mengganti profil bawaan lama dengan yang sekarang, tanpa menyentuh profil
/// yang sudah disunting pengguna.
///
/// Profil yang tidak ada lagi di daftar bawaan (Node, Python) dihapus hanya
/// kalau isinya masih persis bawaan lama: keduanya menyebut layanan yang tidak
/// pernah bisa dinyalakan Larasan, jadi membiarkannya berarti pengguna terus
/// melihat "not installed" untuk komponen yang sudah dia pasang.
pub fn segarkan_profil_bawaan(profiles: &mut std::collections::BTreeMap<String, Profile>) {
    for lama in profil_bawaan_lama() {
        let Some(ada) = profiles.get(&lama.name) else {
            continue;
        };
        if *ada != lama {
            continue;
        }
        // Dicocokkan lewat daftar layanannya, bukan namanya: nama bawaan bisa
        // berubah antar versi, dan mencocokkan nama akan menghapus profil yang
        // sebenarnya masih ada.
        match default_profiles()
            .into_iter()
            .find(|baru| baru.services == lama.services)
        {
            Some(baru) => {
                profiles.remove(&lama.name);
                let kunci = baru.name.clone();
                profiles.insert(kunci, baru);
            }
            None => {
                profiles.remove(&lama.name);
            }
        }
    }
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
mod tes_profil_bawaan {
    use super::*;
    use std::collections::BTreeMap;

    fn peta(profiles: Vec<Profile>) -> BTreeMap<String, Profile> {
        profiles
            .into_iter()
            .map(|profile| (profile.name.clone(), profile))
            .collect()
    }

    #[test]
    fn profil_bawaan_tidak_lagi_menyebut_node_atau_python() {
        let bawaan = default_profiles();
        assert!(
            !bawaan
                .iter()
                .any(|profile| profile.name == "Node" || profile.name == "Python"),
            "profil bawaan tidak boleh menyebut layanan yang tidak bisa dinyalakan"
        );
        for profile in &bawaan {
            assert!(
                !profile
                    .services
                    .iter()
                    .any(|id| id == "node" || id == "python"),
                "{} masih menyebut node/python: {:?}",
                profile.name,
                profile.services
            );
        }
        // Deskripsi berbahasa Inggris, seperti sisa UI.
        for profile in &bawaan {
            for kata in ["sebagai", "saja"] {
                assert!(
                    !profile.description.contains(kata),
                    "deskripsi {} masih berbahasa Indonesia: {}",
                    profile.name,
                    profile.description
                );
            }
        }
    }

    #[test]
    fn migrasi_v2_mengganti_nama_bawaan_tanpa_membuat_entri_ganda() {
        let mut profiles = peta(profil_bawaan_v2());
        // Satu profil disunting pengguna: namanya tidak boleh ikut diganti.
        let mut suntingan = profiles.get("Minimal").cloned().expect("Minimal");
        suntingan.description = "MariaDB only, punya saya".to_string();
        profiles.insert(suntingan.name.clone(), suntingan);

        segarkan_nama_profil_bawaan(&mut profiles);

        assert!(
            !profiles.contains_key("Web klasik"),
            "kunci lama harus hilang, bukan tertinggal bersama kunci baru"
        );
        assert_eq!(
            profiles.len(),
            3,
            "jumlah profil tidak boleh bertambah: {:?}",
            profiles.keys().collect::<Vec<_>>()
        );
        assert!(profiles.contains_key("Web classic"));
        assert!(profiles.contains_key("Web modern"));
        assert_eq!(
            profiles
                .get("Minimal")
                .map(|profile| profile.description.as_str()),
            Some("MariaDB only, punya saya"),
            "profil yang disunting pengguna tidak boleh diubah namanya"
        );
        // Isi profil yang diganti nama tetap sama; hanya namanya yang berubah.
        let klasik = profiles.get("Web classic").expect("Web classic");
        assert_eq!(klasik.services, vec!["apache", "php", "mysql"]);
        assert_eq!(klasik.web_server.as_deref(), Some("apache"));
    }

    #[test]
    fn migrasi_v2_tidak_menimpa_profil_pengguna_bernama_sama() {
        let mut profiles = peta(profil_bawaan_v2());
        // Pengguna sudah punya profil sendiri bernama "Web classic".
        let mut milik_pengguna = profiles.get("Web klasik").cloned().expect("Web klasik");
        milik_pengguna.name = "Web classic".to_string();
        milik_pengguna.description = "milik saya".to_string();
        profiles.insert(milik_pengguna.name.clone(), milik_pengguna);

        segarkan_nama_profil_bawaan(&mut profiles);

        assert_eq!(
            profiles
                .get("Web classic")
                .map(|profile| profile.description.as_str()),
            Some("milik saya"),
            "profil pengguna tidak boleh tertimpa"
        );
        assert!(
            profiles.contains_key("Web klasik"),
            "kalau nama tujuan sudah dipakai, profil lama dibiarkan apa adanya"
        );
    }

    #[test]
    fn migrasi_menghapus_profil_bawaan_lama_tapi_tidak_menyentuh_profil_pengguna() {
        let mut profiles = peta(profil_bawaan_lama());
        // Pengguna menyunting satu profil: isinya berbeda dari bawaan lama.
        let mut suntingan = profiles.get("Minimal").cloned().expect("Minimal");
        suntingan.description = "MariaDB saja, punya saya".to_string();
        profiles.insert(suntingan.name.clone(), suntingan);

        segarkan_profil_bawaan(&mut profiles);

        assert!(
            !profiles.contains_key("Node") && !profiles.contains_key("Python"),
            "profil bawaan lama yang menyebut node/python harus hilang"
        );
        assert_eq!(
            profiles
                .get("Web classic")
                .map(|profile| profile.description.as_str()),
            Some("Apache, PHP and MariaDB"),
            "deskripsi bawaan harus disegarkan"
        );
        assert_eq!(
            profiles
                .get("Minimal")
                .map(|profile| profile.description.as_str()),
            Some("MariaDB saja, punya saya"),
            "profil yang disunting pengguna tidak boleh diubah"
        );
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
    fn profil_node_dan_python_sudah_tidak_ada_lagi() {
        // Node dan Python dipakai lewat Procfile, bukan sebagai layanan, jadi
        // profil bawaannya dihapus: menyebut layanan yang tidak pernah bisa
        // dinyalakan hanya membuat pengguna melihat "not installed" untuk
        // komponen yang sudah dia pasang.
        for name in ["Node", "Python"] {
            assert!(
                !default_profiles()
                    .iter()
                    .any(|profile| profile.name == name),
                "profil {name} tidak boleh ada lagi di daftar bawaan"
            );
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
