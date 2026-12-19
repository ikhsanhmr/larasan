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
    /// Versi MariaDB yang dipakai, kalau profil ini memakainya.
    #[serde(default)]
    pub mysql_version: Option<String>,
    /// Versi PostgreSQL yang dipakai, kalau profil ini memakainya.
    #[serde(default)]
    pub postgres_version: Option<String>,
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
            mysql_version: None,
            postgres_version: None,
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

    /// Profil memakai MariaDB versi ini.
    pub fn with_mysql(mut self, version: impl Into<String>) -> Self {
        self.mysql_version = Some(version.into());
        self
    }

    /// Profil memakai PostgreSQL versi ini.
    pub fn with_postgres(mut self, version: impl Into<String>) -> Self {
        self.postgres_version = Some(version.into());
        self
    }
}

/// Versi database yang dipatok sebuah profil, beserta id service-nya.
///
/// Satu tempat, supaya `plan` dan `start_profile` tidak punya daftar sendiri:
/// menambah database ketiga nanti cukup di sini.
pub fn versi_database(profile: &Profile) -> [(&'static str, Option<&str>); 2] {
    [
        ("mysql", profile.mysql_version.as_deref()),
        ("postgres", profile.postgres_version.as_deref()),
    ]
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

/// Apakah profil ini sedang berjalan: semua layanannya menyala.
///
/// Profil tanpa layanan tidak dianggap berjalan: tidak ada yang bisa
/// dihentikan, jadi tidak ada yang menjelaskannya.
pub fn berjalan(profile: &Profile, menyala: &[String]) -> bool {
    !profile.services.is_empty()
        && profile
            .services
            .iter()
            .all(|id| menyala.iter().any(|jalan| jalan == id))
}

/// Apakah nama ini milik profil bawaan.
///
/// Profil bawaan boleh diubah isinya, tetapi namanya tidak: mesin migrasi
/// (`bentuk_bawaan_historis`) mencari profil berdasarkan nama, jadi nama yang
/// berubah membuat pengguna dari versi lama tidak dikenali.
pub fn bawaan(nama: &str) -> bool {
    default_profiles().iter().any(|profil| profil.name == nama)
}

/// Satu profil bawaan dari versi Larasan sebelumnya, beserta namanya sekarang.
struct BawaanHistoris {
    profil: Profile,
    /// Nama profil pengganti sekarang. `None` berarti profil itu dihapus.
    tujuan: Option<&'static str>,
    /// Alasan penghapusan, untuk catatan yang dibaca pengguna.
    alasan: &'static str,
}

/// Semua bentuk profil bawaan yang pernah ditulis Larasan.
///
/// Pembaruan Tauri melompat langsung ke versi terbaru, jadi pengguna bisa
/// datang dari 0.1.3 atau 0.1.4 (profilnya masih menyebut PostgreSQL) maupun
/// dari 0.1.5 atau 0.1.6 (tanpa PostgreSQL). Keduanya harus dikenali; kalau
/// hanya satu bentuk yang dikenali, pengguna dari versi lain akan menyimpan
/// profil bawaan lama yang menyebut layanan yang tidak bisa dinyalakan lagi.
fn bentuk_bawaan_historis() -> Vec<BawaanHistoris> {
    let mut hasil: Vec<BawaanHistoris> = Vec::new();
    // 0.1.3 (aa19152) dan 0.1.4 (908e53e): profil bawaan masih memuat postgres.
    for (profil, tujuan) in [
        (
            Profile::new(
                "Web klasik",
                "Apache, PHP, MySQL",
                vec!["apache".into(), "php".into(), "mysql".into()],
            )
            .with_web_server("apache")
            .with_php(DEFAULT_PHP_BRANCH),
            Some("Web classic"),
        ),
        (
            Profile::new(
                "Web modern",
                "Nginx, PHP, PostgreSQL",
                vec!["nginx".into(), "php".into(), "postgres".into()],
            )
            .with_web_server("nginx")
            .with_php(DEFAULT_PHP_BRANCH),
            Some("Web modern"),
        ),
        (
            Profile::new(
                "Node",
                "Nginx sebagai proxy, Node.js, PostgreSQL",
                vec!["nginx".into(), "node".into(), "postgres".into()],
            )
            .with_web_server("nginx"),
            None,
        ),
        (
            Profile::new(
                "Python",
                "Nginx sebagai proxy, Python, PostgreSQL",
                vec!["nginx".into(), "python".into(), "postgres".into()],
            )
            .with_web_server("nginx"),
            None,
        ),
        (
            Profile::new("Minimal", "MySQL saja", vec!["mysql".into()]),
            Some("Minimal"),
        ),
    ] {
        hasil.push(BawaanHistoris {
            alasan: alasan_hapus(&profil.name),
            profil,
            tujuan,
        });
    }
    // 0.1.5 dan 0.1.6: postgres sudah hilang, deskripsi masih Indonesia.
    for (profil, tujuan) in [
        (
            Profile::new(
                "Web klasik",
                "Apache, PHP, MySQL",
                vec!["apache".into(), "php".into(), "mysql".into()],
            )
            .with_web_server("apache")
            .with_php(DEFAULT_PHP_BRANCH),
            Some("Web classic"),
        ),
        (
            Profile::new(
                "Web modern",
                "Nginx, PHP",
                vec!["nginx".into(), "php".into()],
            )
            .with_web_server("nginx")
            .with_php(DEFAULT_PHP_BRANCH),
            Some("Web modern"),
        ),
        (
            Profile::new(
                "Node",
                "Nginx sebagai proxy, Node.js",
                vec!["nginx".into(), "node".into()],
            )
            .with_web_server("nginx"),
            None,
        ),
        (
            Profile::new(
                "Python",
                "Nginx sebagai proxy, Python",
                vec!["nginx".into(), "python".into()],
            )
            .with_web_server("nginx"),
            None,
        ),
        (
            Profile::new("Minimal", "MySQL saja", vec!["mysql".into()]),
            Some("Minimal"),
        ),
    ] {
        hasil.push(BawaanHistoris {
            alasan: alasan_hapus(&profil.name),
            profil,
            tujuan,
        });
    }
    hasil
}

/// Apakah profil di state masih dianggap bawaan lama.
///
/// Perbandingan penuh terlalu ketat untuk berkas lama: `Profile` di 0.1.0
/// sampai 0.1.2 belum punya `web_server` dan `php_version`, jadi profil
/// bawaannya identik kecuali dua medan itu (None). Profil di state juga tidak
/// ditulis ulang saat versi naik, jadi berkas 0.1.3 pun bisa memuatnya.
///
/// Aturannya: nama dan daftar layanan harus sama, dan medan yang ADA di state
/// boleh kosong (berarti versi lama yang belum menulisnya) atau sama dengan
/// bawaan lama. Pengguna yang sengaja memilih nginx atau PHP versi lain punya
/// nilai yang berbeda, jadi tidak tersentuh.
fn sama_dengan_bawaan(ada: &Profile, lama: &Profile) -> bool {
    ada.name == lama.name
        // Deskripsi sudah ada sejak 0.1.0, jadi membandingkannya aman dan
        // menangkap profil yang disunting pengguna walau layanannya sama.
        && ada.description == lama.description
        && ada.services == lama.services
        && (ada.web_server.is_none() || ada.web_server == lama.web_server)
        && (ada.php_version.is_none() || ada.php_version == lama.php_version)
}

/// Alasan sebuah profil bawaan dihapus, dalam satu kalimat untuk pengguna.
fn alasan_hapus(nama: &str) -> &'static str {
    match nama {
        "Node" => "Larasan cannot start Node.js",
        "Python" => "Larasan cannot start Python",
        _ => "Larasan no longer ships it",
    }
}

/// Semua profil bawaan historis, digabung. Hanya untuk tes yang memang ingin
/// seluruh era sekaligus; tes migrasi sebaiknya memakai fixture state.
#[cfg(test)]
fn profil_bawaan_semua_era_uji() -> Vec<Profile> {
    bentuk_bawaan_historis()
        .into_iter()
        .map(|bentuk| bentuk.profil)
        .collect()
}

/// Profil bawaan 0.1.3 dan 0.1.4 (masih menyebut postgres), untuk tes migrasi.
#[cfg(test)]
pub(crate) fn profil_bawaan_013_014_uji() -> Vec<Profile> {
    bentuk_bawaan_historis()
        .into_iter()
        .take(5)
        .map(|bentuk| bentuk.profil)
        .collect()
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
pub fn segarkan_nama_profil_bawaan(
    profiles: &mut std::collections::BTreeMap<String, Profile>,
) -> Vec<String> {
    let mut catatan = Vec::new();
    for lama in profil_bawaan_v2() {
        let Some(ada) = profiles.get(&lama.name).cloned() else {
            continue;
        };
        if !sama_dengan_bawaan(&ada, &lama) {
            continue;
        }
        // Dicocokkan lewat isi, bukan hanya daftar layanan: dua profil bawaan
        // yang kebetulan memakai layanan sama tidak boleh saling tertukar.
        let Some(baru) = default_profiles().into_iter().find(|baru| {
            baru.services == lama.services
                && baru.web_server == lama.web_server
                && baru.php_version == lama.php_version
        }) else {
            continue;
        };
        if baru.name == lama.name {
            continue;
        }
        if profiles.contains_key(&baru.name) {
            continue;
        }
        profiles.remove(&lama.name);
        catatan.push(format!(
            "the default profile '{}' is now called '{}'; your own profiles were not changed",
            lama.name, baru.name
        ));
        let kunci = baru.name.clone();
        profiles.insert(kunci, baru);
    }
    catatan
}

/// Mengganti profil bawaan lama dengan yang sekarang, tanpa menyentuh profil
/// yang sudah disunting pengguna.
///
/// Profil yang tidak ada lagi di daftar bawaan (Node, Python) dihapus hanya
/// kalau isinya masih persis bawaan lama: keduanya menyebut layanan yang tidak
/// pernah bisa dinyalakan Larasan, jadi membiarkannya berarti pengguna terus
/// melihat "not installed" untuk komponen yang sudah dia pasang.
pub fn segarkan_profil_bawaan(
    profiles: &mut std::collections::BTreeMap<String, Profile>,
) -> Vec<String> {
    let mut catatan = Vec::new();
    let bawaan_sekarang = default_profiles();
    for bentuk in bentuk_bawaan_historis() {
        let lama = bentuk.profil;
        let Some(ada) = profiles.get(&lama.name) else {
            continue;
        };
        if !sama_dengan_bawaan(ada, &lama) {
            // Profil yang disunting pengguna tidak disentuh, sekalipun namanya
            // sama dengan nama bawaan lama.
            continue;
        }
        match bentuk.tujuan {
            Some(nama_baru) => {
                let Some(baru) = bawaan_sekarang.iter().find(|baru| baru.name == nama_baru) else {
                    continue;
                };
                // Nama adalah kunci penyimpanan: kalau nama tujuan sudah dipakai
                // profil lain, profil pengguna itu yang dipertahankan.
                if profiles.contains_key(nama_baru) && nama_baru != lama.name {
                    continue;
                }
                if nama_baru != lama.name {
                    catatan.push(format!(
                        "the default profile '{}' is now called '{}'; your own profiles were not changed",
                        lama.name, nama_baru
                    ));
                }
                profiles.remove(&lama.name);
                profiles.insert(nama_baru.to_string(), baru.clone());
            }
            None => {
                profiles.remove(&lama.name);
                catatan.push(format!(
                    "the default profile '{}' was removed because {}; your own profiles were not changed",
                    lama.name, bentuk.alasan
                ));
            }
        }
    }
    catatan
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
    /// Versi MariaDB yang dipakai.
    pub mysql_version: Option<String>,
    /// Versi PostgreSQL yang dipakai.
    pub postgres_version: Option<String>,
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

    // Versi database dipatok dengan aturan yang sama seperti versi PHP, dan
    // hanya boleh dipatok kalau service-nya memang ada di profil: profil yang
    // mematok PostgreSQL tanpa menyalakan PostgreSQL tidak bisa dijalankan
    // seperti yang ditulisnya.
    let mut versi_db: [Option<String>; 2] = [None, None];
    for (index, (id, versi)) in versi_database(profile).into_iter().enumerate() {
        let Some(versi) = versi else { continue };
        let trimmed = versi.trim().to_string();
        validate_versi_database(id, &trimmed)?;
        if !profile.services.iter().any(|layanan| layanan == id) {
            return Err(Error::config(format!(
                "profile '{}' pins {id} {trimmed} but does not start {id}",
                profile.name
            )));
        }
        versi_db[index] = Some(trimmed);
    }
    let [mysql_version, postgres_version] = versi_db;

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
        mysql_version,
        postgres_version,
        services,
    })
}

fn validate_versi_database(id: &str, version: &str) -> Result<()> {
    let parts: Vec<&str> = version.split('.').collect();
    let valid = (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if !valid {
        return Err(Error::config(format!(
            "{id} version '{version}' is not a version number"
        )));
    }
    Ok(())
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
    fn catatan_muncul_untuk_profil_yang_dihapus_dan_diganti_nama() {
        let mut profiles = peta(profil_bawaan_semua_era_uji());
        let catatan = segarkan_profil_bawaan(&mut profiles);
        assert_eq!(
            catatan.len(),
            3,
            "satu penggantian nama dan dua penghapusan: {catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("'Web klasik'") && baris.contains("'Web classic'")),
            "{catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("'Node'") && baris.contains("Node.js")),
            "{catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("'Python'") && baris.contains("Python")),
            "{catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .all(|baris| baris.contains("your own profiles were not changed")),
            "{catatan:?}"
        );

        // Penggantian nama sudah terjadi di langkah pertama, jadi langkah
        // kedua tidak punya apa pun untuk dicatat.
        assert!(
            segarkan_nama_profil_bawaan(&mut profiles).is_empty(),
            "tidak ada nama yang tersisa untuk diganti"
        );

        // Sesudah dimigrasikan, tidak ada yang tersisa untuk dicatat: catatan
        // tidak boleh muncul setiap kali aplikasi dibuka.
        assert!(
            segarkan_profil_bawaan(&mut profiles).is_empty(),
            "tidak ada yang dihapus lagi"
        );
        assert!(
            segarkan_nama_profil_bawaan(&mut profiles).is_empty(),
            "tidak ada yang diganti nama lagi"
        );
    }

    #[test]
    fn tanpa_perubahan_tidak_ada_catatan() {
        let mut profiles = peta(default_profiles());
        assert!(segarkan_profil_bawaan(&mut profiles).is_empty());
        assert!(segarkan_nama_profil_bawaan(&mut profiles).is_empty());
    }

    #[test]
    fn profil_bawaan_tanpa_web_server_dan_php_version_tetap_dikenali() {
        // Bentuk 0.1.0 sampai 0.1.2: nama, deskripsi, dan daftar layanan sama,
        // tetapi web_server dan php_version belum ditulis.
        let mut profiles: std::collections::BTreeMap<String, Profile> =
            std::collections::BTreeMap::new();
        let mut klasik = Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        );
        klasik.web_server = None;
        klasik.php_version = None;
        profiles.insert(klasik.name.clone(), klasik);

        let catatan = segarkan_profil_bawaan(&mut profiles);
        assert!(
            profiles.contains_key("Web classic"),
            "profil lama tanpa web_server harus tetap dikenali: {:?}",
            profiles.keys().collect::<Vec<_>>()
        );
        assert!(!profiles.contains_key("Web klasik"));
        assert_eq!(catatan.len(), 1, "{catatan:?}");
    }

    #[test]
    fn profil_bawaan_dengan_medan_sama_dikenali() {
        let mut profiles = peta(default_profiles());
        profiles.remove("Web classic");
        let mut klasik = Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        );
        klasik.web_server = Some("apache".to_string());
        klasik.php_version = Some(DEFAULT_PHP_BRANCH.to_string());
        profiles.insert(klasik.name.clone(), klasik);

        segarkan_profil_bawaan(&mut profiles);
        assert!(profiles.contains_key("Web classic"));
        assert!(!profiles.contains_key("Web klasik"));
    }

    #[test]
    fn profil_dengan_web_server_berbeda_tidak_disentuh() {
        let mut profiles: std::collections::BTreeMap<String, Profile> =
            std::collections::BTreeMap::new();
        let mut pilihan_pengguna = Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        );
        // Pengguna sengaja memakai nginx, bukan apache.
        pilihan_pengguna.web_server = Some("nginx".to_string());
        profiles.insert(pilihan_pengguna.name.clone(), pilihan_pengguna);

        let catatan = segarkan_profil_bawaan(&mut profiles);
        assert!(
            profiles.contains_key("Web klasik"),
            "pilihan web server pengguna tidak boleh ditimpa"
        );
        assert!(!profiles.contains_key("Web classic"));
        assert!(catatan.is_empty(), "{catatan:?}");
    }

    #[test]
    fn profil_dengan_php_version_berbeda_tidak_disentuh() {
        let mut profiles: std::collections::BTreeMap<String, Profile> =
            std::collections::BTreeMap::new();
        let mut pilihan_pengguna = Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        );
        pilihan_pengguna.web_server = Some("apache".to_string());
        pilihan_pengguna.php_version = Some("8.2".to_string());
        profiles.insert(pilihan_pengguna.name.clone(), pilihan_pengguna);

        let catatan = segarkan_profil_bawaan(&mut profiles);
        assert!(
            profiles.contains_key("Web klasik"),
            "pilihan versi PHP pengguna tidak boleh ditimpa"
        );
        assert!(catatan.is_empty(), "{catatan:?}");
    }

    #[test]
    fn migrasi_v1_tidak_menimpa_profil_pengguna_bernama_sama() {
        let mut profiles = peta(profil_bawaan_semua_era_uji());
        // Pengguna sudah punya profil sendiri bernama "Web classic".
        let mut milik_pengguna = profiles.get("Web klasik").cloned().expect("Web klasik");
        milik_pengguna.name = "Web classic".to_string();
        milik_pengguna.description = "milik saya".to_string();
        profiles.insert(milik_pengguna.name.clone(), milik_pengguna);

        let catatan = segarkan_profil_bawaan(&mut profiles);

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
        assert!(
            !catatan
                .iter()
                .any(|baris| baris.contains("'Web klasik' is now called")),
            "tidak ada penggantian nama yang terjadi, jadi tidak ada catatannya: {catatan:?}"
        );
        // Node dan Python tetap dibersihkan karena tidak ada benturan nama.
        assert!(!profiles.contains_key("Node") && !profiles.contains_key("Python"));
    }

    #[test]
    fn migrasi_v2_mengganti_nama_bawaan_tanpa_membuat_entri_ganda() {
        let mut profiles = peta(profil_bawaan_v2());
        // Satu profil disunting pengguna: namanya tidak boleh ikut diganti.
        let mut suntingan = profiles.get("Minimal").cloned().expect("Minimal");
        suntingan.description = "MariaDB only, punya saya".to_string();
        profiles.insert(suntingan.name.clone(), suntingan);

        let _catatan = segarkan_nama_profil_bawaan(&mut profiles);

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

        let _catatan = segarkan_nama_profil_bawaan(&mut profiles);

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
        let mut profiles = peta(profil_bawaan_semua_era_uji());
        // Pengguna menyunting satu profil: isinya berbeda dari bawaan lama.
        let mut suntingan = profiles.get("Minimal").cloned().expect("Minimal");
        suntingan.description = "MariaDB saja, punya saya".to_string();
        profiles.insert(suntingan.name.clone(), suntingan);

        let _catatan = segarkan_profil_bawaan(&mut profiles);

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
    #[test]
    fn plan_membawa_versi_database_yang_dipatok() {
        let profil = Profile::new(
            "Stack",
            "Apache, PHP, MariaDB, PostgreSQL",
            vec![
                "apache".into(),
                "php".into(),
                "mysql".into(),
                "postgres".into(),
            ],
        )
        .with_web_server("apache")
        .with_php("8.3.14")
        .with_mysql("11.4.4")
        .with_postgres("17.7");
        let rencana = plan(&profil).expect("plan");
        assert_eq!(rencana.mysql_version.as_deref(), Some("11.4.4"));
        assert_eq!(rencana.postgres_version.as_deref(), Some("17.7"));
        assert_eq!(rencana.php_version.as_deref(), Some("8.3.14"));
    }

    #[test]
    fn versi_database_tanpa_layanan_nya_ditolak() {
        let profil =
            Profile::new("Stack", "", vec!["apache".into(), "php".into()]).with_postgres("17.7");
        let pesan = plan(&profil)
            .expect_err("postgres dipatok tanpa postgres di profil")
            .to_string();
        assert!(pesan.contains("pins postgres 17.7"), "{pesan}");
        assert!(pesan.contains("does not start postgres"), "{pesan}");
    }

    #[test]
    fn versi_database_yang_bukan_nomor_ditolak() {
        let profil = Profile::new("Stack", "", vec!["mysql".into()]).with_mysql("terbaru");
        let pesan = plan(&profil).expect_err("bukan nomor versi").to_string();
        assert!(pesan.contains("mysql version 'terbaru'"), "{pesan}");
    }
    #[test]
    fn profil_dianggap_berjalan_hanya_kalau_semua_layanannya_menyala() {
        let profil = Profile::new(
            "Web",
            "",
            vec!["apache".into(), "php".into(), "mysql".into()],
        );
        let semua = vec!["apache".to_string(), "php".to_string(), "mysql".to_string()];
        assert!(berjalan(&profil, &semua));
        assert!(
            !berjalan(&profil, &semua[..2]),
            "dua dari tiga layanan belum berjalan"
        );
        assert!(!berjalan(&profil, &[]), "belum ada yang menyala");
        let kosong = Profile::new("Kosong", "", Vec::new());
        assert!(
            !berjalan(&kosong, &semua),
            "profil tanpa layanan tidak pernah dianggap berjalan"
        );
    }
}
