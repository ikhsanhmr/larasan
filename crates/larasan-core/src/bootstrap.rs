//! Penyiapan komponen saat aplikasi pertama kali dipakai.
//!
//! Masalahnya: Larasan tidak membundel binary, dan katalog lama meminta
//! pengguna mengetik checksum sendiri. Untuk pemakaian pertama itu terlalu
//! berat, jadi modul ini mengambil versi terbaru langsung dari manifes resmi
//! vendor dan memakai checksum yang diterbitkan vendor itu sendiri.
//!
//! Tiga sumber, semuanya resmi:
//! - Apache Lounge: halaman unduhan memuat nama berkas terbaru, dan tiap
//!   berkas punya berkas `.txt` berisi SHA256.
//! - windows.php.net: `releases.json` memuat SHA256 untuk setiap build.
//! - archive.mariadb.org: `sha256sums.txt` di folder versi.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog::InstallKind;
use crate::error::{Error, Result};
use crate::version::compare_versions;

pub const APACHE_INDEX_URL: &str = "https://www.apachelounge.com/download/";
pub const APACHE_BINARIES_BASE: &str = "https://www.apachelounge.com";
pub const PHP_MANIFEST_URL: &str = "https://windows.php.net/downloads/releases/releases.json";
pub const PHP_RELEASES_BASE: &str = "https://windows.php.net/downloads/releases/";
pub const MARIADB_BASE: &str = "https://archive.mariadb.org";
/// Branch PHP yang dipakai kalau pengguna tidak memilih versi lain.
pub const DEFAULT_PHP_BRANCH: &str = "8.4";
/// Versi MariaDB LTS yang dipakai kalau pengguna tidak memilih versi lain.
pub const DEFAULT_MARIADB_VERSION: &str = "11.4.14";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapItem {
    pub id: String,
    pub display: String,
    pub version: String,
    pub url: String,
    pub checksum: String,
    pub checksum_source: String,
    pub install: InstallKind,
    pub strip_prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpBuild {
    pub version: String,
    pub file: String,
    pub sha256: String,
}

fn normalize_hash(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// Ambil alamat ZIP Apache terbaru dari halaman unduhan Apache Lounge.
///
/// Nama berkas Apache Lounge memuat tanggal build dan folder toolkit
/// (`/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip`), jadi URL
/// diambil dari tautan di halaman itu sendiri, bukan disusun dari nomor versi
/// dengan folder toolkit yang dihardcode. Versi dibandingkan sebagai angka,
/// bukan sebagai teks, supaya 2.4.72 menang atas 2.4.9.
pub fn parse_apache_index(html: &str) -> Result<String> {
    let mut best: Option<(String, String)> = None;
    for (index, _) in html.match_indices("httpd-") {
        let path = match link_path(html, index) {
            Some(path) => path,
            None => continue,
        };
        if !path.ends_with(".zip") || !path.contains("Win64") {
            continue;
        }
        let version = apache_build_version(&path);
        if version.is_empty() {
            continue;
        }
        let newer = match &best {
            None => true,
            Some((current, _)) => compare_versions(&version, current) == Ordering::Greater,
        };
        if newer {
            best = Some((version, path));
        }
    }
    let (_, path) = best.ok_or_else(|| {
        Error::config("the Apache Lounge page did not list any Win64 httpd archive")
    })?;
    apache_download_url(&path)
}

/// Menyusun URL unduhan Apache dari path tautan di halaman Apache Lounge.
///
/// Halaman itu boleh menautkan path relatif (`/download/VS18/binaries/...`)
/// atau URL absolut. URL absolut hanya diterima kalau https dan hostnya
/// apachelounge.com; tautan ke host lain atau http biasa ditolak, supaya
/// halaman yang disusupi tidak bisa mengarahkan unduhan beserta checksumnya
/// ke server lain.
fn apache_download_url(path: &str) -> Result<String> {
    let lowered = path.to_ascii_lowercase();
    if lowered.starts_with("https://") {
        let rest = &path["https://".len()..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let host = &rest[..end];
        if host.eq_ignore_ascii_case("apachelounge.com")
            || host.eq_ignore_ascii_case("www.apachelounge.com")
        {
            return Ok(path.to_string());
        }
        return Err(Error::config(format!(
            "the Apache Lounge page pointed at another host, so the download was refused: {path}"
        )));
    }
    if lowered.contains("://") || lowered.starts_with("//") || lowered.starts_with("\\\\") {
        return Err(Error::config(format!(
            "the Apache Lounge page pointed at a URL that is not https on apachelounge.com: {path}"
        )));
    }
    Ok(format!("{APACHE_BINARIES_BASE}{path}"))
}

/// Path tautan yang memuat `httpd-` pada posisi `at`, supaya folder toolkit
/// ikut terbaca dari halaman. Teks tautan (bukan nilai href) tidak punya
/// kutip penutup di dekatnya, jadi otomatis dilewati.
fn link_path(html: &str, at: usize) -> Option<String> {
    let start = html[..at].rfind('"')? + 1;
    let rest = &html[start..];
    let end = rest.find('"')?;
    let path = &rest[..end];
    if path.contains("httpd-") && !path.contains([' ', '<', '>']) {
        Some(path.to_string())
    } else {
        None
    }
}

/// `…/httpd-2.4.72-261209-Win64-VS18.zip` -> `2.4.72-261209`.
fn apache_build_version(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let rest = name.strip_prefix("httpd-").unwrap_or(name);
    let cut = rest.to_ascii_lowercase().find("-win").unwrap_or(rest.len());
    rest[..cut].to_string()
}

/// Ambil SHA256 dari berkas checksum Apache Lounge (format GPGHash).
pub fn parse_apache_checksum(text: &str, file_name: &str) -> Result<String> {
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if !line.contains("SHA256-Checksum") {
            continue;
        }
        if !line.contains(file_name) {
            continue;
        }
        for candidate in lines.by_ref() {
            let value = candidate.trim();
            if value.is_empty() {
                continue;
            }
            if value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit()) {
                return Ok(normalize_hash(value));
            }
        }
    }
    Err(Error::ChecksumMissing(format!(
        "no SHA256 line for {file_name} in the Apache Lounge checksum file"
    )))
}

/// Ambil build PHP non-thread-safe 64-bit untuk satu branch dari releases.json.
pub fn parse_php_manifest(json: &str, branch: &str) -> Result<PhpBuild> {
    let root: serde_json::Value = serde_json::from_str(json)
        .map_err(|err| Error::config(format!("releases.json is not valid JSON: {err}")))?;
    let entry = root
        .get(branch)
        .ok_or_else(|| Error::config(format!("PHP branch {branch} is not in releases.json")))?;
    let version = entry
        .get("version")
        .and_then(|value| value.as_str())
        .ok_or_else(|| Error::config("releases.json entry has no version"))?
        .to_string();
    if !is_safe_version(&version) {
        return Err(Error::config(format!(
            "releases.json lists PHP {branch} with version {version:?}, which is not a dotted number \
             such as 8.4.29; the manifest was refused because that value becomes a folder name"
        )));
    }

    let mut candidates: Vec<&serde_json::Value> = Vec::new();
    if let Some(map) = entry.as_object() {
        for (key, value) in map {
            if key.starts_with("nts-") && key.ends_with("-x64") {
                candidates.push(value);
            }
        }
    }
    let chosen = candidates
        .into_iter()
        .find_map(|value| value.get("zip"))
        .ok_or_else(|| Error::config("releases.json has no 64-bit non-thread-safe zip"))?;
    let file = chosen
        .get("path")
        .and_then(|value| value.as_str())
        .ok_or_else(|| Error::config("releases.json zip entry has no path"))?
        .to_string();
    if !is_plain_file_name(&file) {
        return Err(Error::config(format!(
            "releases.json lists PHP {branch} with an archive name that is not a plain file name: {file:?}"
        )));
    }
    let sha256 = chosen
        .get("sha256")
        .and_then(|value| value.as_str())
        .ok_or_else(|| Error::config("releases.json zip entry has no sha256"))?
        .to_string();
    Ok(PhpBuild {
        version,
        file,
        sha256: normalize_hash(&sha256),
    })
}

/// Ambil SHA256 satu berkas dari `sha256sums.txt` MariaDB.
pub fn parse_mariadb_sums(text: &str, file_name: &str) -> Result<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let hash = match parts.next() {
            Some(value) => value,
            None => continue,
        };
        let name = match parts.next() {
            Some(value) => value.trim_start_matches("./"),
            None => continue,
        };
        if name == file_name && hash.len() == 64 {
            return Ok(normalize_hash(hash));
        }
    }
    Err(Error::ChecksumMissing(format!(
        "no SHA256 line for {file_name} in the MariaDB checksum file"
    )))
}

pub fn apache_checksum_url(zip_url: &str) -> String {
    format!("{zip_url}.txt")
}

pub fn php_url(file: &str) -> String {
    format!("{PHP_RELEASES_BASE}{file}")
}

pub fn mariadb_version_url(version: &str, file: &str) -> String {
    format!("{MARIADB_BASE}/mariadb-{version}/winx64-packages/{file}")
}

pub fn mariadb_sums_url(version: &str) -> String {
    format!("{MARIADB_BASE}/mariadb-{version}/winx64-packages/sha256sums.txt")
}

/// Susun daftar komponen yang dipakai untuk penyiapan pertama.
pub fn items(
    apache_url: String,
    apache_sha: String,
    php: PhpBuild,
    mariadb_version: &str,
    mariadb_sha: String,
) -> Vec<BootstrapItem> {
    let apache_file = apache_url
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string();
    let mariadb_file = format!("mariadb-{mariadb_version}-winx64.zip");
    vec![
        BootstrapItem {
            id: "apache".to_string(),
            display: "Apache HTTP Server (Apache Lounge)".to_string(),
            version: apache_file
                .trim_start_matches("httpd-")
                .split('-')
                .next()
                .unwrap_or_default()
                .to_string(),
            url: apache_url.clone(),
            checksum: apache_sha,
            checksum_source: apache_checksum_url(&apache_url),
            install: InstallKind::Zip,
            strip_prefix: Some("Apache24".to_string()),
        },
        BootstrapItem {
            id: "php".to_string(),
            display: "PHP (non thread safe build)".to_string(),
            version: php.version,
            url: php_url(&php.file),
            checksum: php.sha256,
            checksum_source: PHP_MANIFEST_URL.to_string(),
            install: InstallKind::Zip,
            strip_prefix: None,
        },
        BootstrapItem {
            id: "mariadb".to_string(),
            display: "MariaDB".to_string(),
            version: mariadb_version.to_string(),
            url: mariadb_version_url(mariadb_version, &mariadb_file),
            checksum: mariadb_sha,
            checksum_source: mariadb_sums_url(mariadb_version),
            install: InstallKind::Zip,
            strip_prefix: Some(format!("mariadb-{mariadb_version}-winx64")),
        },
    ]
}

/// Versi yang boleh dipakai sebagai nama folder komponen: angka bertitik
/// dengan 2 sampai 4 bagian (`8.4`, `8.4.29`, `10.11.6.1`).
///
/// Nilai dari manifes dipakai apa adanya untuk membentuk path direktori
/// komponen, jadi nilai seperti `../../evil` bisa keluar dari folder
/// `bin/php`. Yang tidak cocok pola ini menolak seluruh manifes.
pub fn is_safe_version(version: &str) -> bool {
    let mut parts = 0usize;
    for part in version.split('.') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        parts += 1;
    }
    (2..=4).contains(&parts)
}

/// Nama berkas unduhan harus nama berkas biasa: tanpa pemisah path, tanpa
/// `..`, dan berekstensi `.zip`.
fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.ends_with(".zip")
        && !name.contains(['/', '\\'])
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

/// Memeriksa folder PHP yang sudah terpasang di sistem sebelum dipakai.
///
/// Folder ini datang dari webview (`setup_use_system_php`), jadi isinya tidak
/// boleh dipercaya begitu saja. Yang diperiksa: foldernya benar-benar ada dan
/// berupa direktori, memuat `php.exe` dan `php-cgi.exe` yang dijalankan
/// engine, dan berada di luar folder aplikasi supaya berkas hasil unduhan di
/// dalam folder aplikasi tidak bisa disuruh jalan sebagai PHP.
///
/// Pemanggil mendapat path yang sudah dinormalkan, siap disimpan ke
/// `Settings::system_php_dir`.
pub fn validate_system_php_dir(dir: &Path, app_root: &Path) -> Result<PathBuf> {
    let canonical = std::fs::canonicalize(dir).map_err(|err| {
        Error::config(format!(
            "PHP folder {} cannot be used: {err}",
            dir.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(Error::config(format!(
            "PHP folder {} is not a directory",
            canonical.display()
        )));
    }
    for program in ["php", "php-cgi"] {
        let exe = canonical.join(crate::platform::exe_name(program));
        if !exe.is_file() {
            return Err(Error::config(format!(
                "PHP folder {} does not contain {}",
                canonical.display(),
                crate::platform::exe_name(program)
            )));
        }
    }
    let root = std::fs::canonicalize(app_root).unwrap_or_else(|_| app_root.to_path_buf());
    if canonical.starts_with(&root) {
        return Err(Error::config(format!(
            "PHP folder {} is inside the Larasan folder, which is not allowed",
            canonical.display()
        )));
    }
    Ok(canonical)
}

/// Cari binary di PATH. Dipakai untuk menawarkan PHP yang sudah terpasang.
pub fn find_in_path(program: &str, path_var: &str) -> Option<String> {
    for dir in path_var.split(';') {
        let dir = dir.trim().trim_matches('"');
        if dir.is_empty() {
            continue;
        }
        let candidate = std::path::Path::new(dir).join(program);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const APACHE_INDEX: &str = include_str!("../testdata/apache-index.html");
    const APACHE_SUMS: &str = include_str!("../testdata/apache-checksum.txt");
    const PHP_JSON: &str = include_str!("../testdata/php-releases.json");
    const MARIADB_SUMS: &str = include_str!("../testdata/mariadb-sha256sums.txt");

    #[test]
    fn apache_index_memilih_zip_win64_terbaru() {
        let url = parse_apache_index(APACHE_INDEX).expect("url");
        assert_eq!(
            url,
            "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"
        );
    }

    #[test]
    fn apache_index_menolak_halaman_kosong() {
        assert!(parse_apache_index("<html>no files</html>").is_err());
    }

    #[test]
    fn checksum_apache_dibaca_dari_berkas_vendor() {
        let sha =
            parse_apache_checksum(APACHE_SUMS, "httpd-2.4.72-261209-Win64-VS18.zip").expect("sha");
        assert_eq!(
            sha,
            "12940ba85884332b3cbf6c0e3b03dd74819087df6bc42032b4105b7d847c61a2"
        );
    }

    #[test]
    fn checksum_apache_menolak_nama_lain() {
        assert!(parse_apache_checksum(APACHE_SUMS, "httpd-2.4.99-Win64-VS18.zip").is_err());
    }

    #[test]
    fn php_manifest_memilih_build_nts_x64() {
        let build = parse_php_manifest(PHP_JSON, "8.4").expect("php");
        assert_eq!(build.version, "8.4.29");
        assert_eq!(build.file, "php-8.4.29-nts-Win32-vs17-x64.zip");
        assert_eq!(
            build.sha256,
            "ed349675f2a8d34dd19867285465ee594e24157c4969c1fe7538366892f0eaa6"
        );
    }

    #[test]
    fn php_manifest_mengikuti_abi_yang_ada() {
        let build = parse_php_manifest(PHP_JSON, "8.3").expect("php 8.3");
        assert_eq!(build.file, "php-8.3.38-nts-Win32-vs16-x64.zip");
    }

    #[test]
    fn php_manifest_menolak_branch_tidak_dikenal() {
        assert!(parse_php_manifest(PHP_JSON, "5.6").is_err());
    }

    #[test]
    fn checksum_mariadb_dibaca() {
        let sha = parse_mariadb_sums(MARIADB_SUMS, "mariadb-11.4.14-winx64.zip").expect("sha");
        assert_eq!(
            sha,
            "9d9b410eb7b65f6616f29d933d76ee90cf7af4ba179a2d437e0f09f5bf6650df"
        );
    }

    #[test]
    fn checksum_mariadb_menolak_berkas_lain() {
        assert!(parse_mariadb_sums(MARIADB_SUMS, "mariadb-11.4.14-linux.tar.gz").is_err());
    }

    #[test]
    fn daftar_item_lengkap_tiga_komponen() {
        let php = parse_php_manifest(PHP_JSON, DEFAULT_PHP_BRANCH).expect("php");
        let items = items(
            "https://example.test/httpd-2.4.72-261209-Win64-VS18.zip".to_string(),
            "a".repeat(64),
            php,
            DEFAULT_MARIADB_VERSION,
            "b".repeat(64),
        );
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].id, "apache");
        assert_eq!(items[0].version, "2.4.72");
        assert_eq!(items[1].id, "php");
        assert_eq!(items[2].id, "mariadb");
        assert_eq!(
            items[2].strip_prefix.as_deref(),
            Some("mariadb-11.4.14-winx64")
        );
    }

    #[test]
    fn cari_php_di_path() {
        let dir = std::env::temp_dir().join("larasan-path-test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("php.exe");
        let _ = std::fs::write(&file, b"stub");
        let path = format!("C:\\kosong;{}", dir.to_string_lossy());
        let found = find_in_path("php.exe", &path);
        assert!(found.is_some());
        assert!(find_in_path("php.exe", "C:\\kosong").is_none());
        let _ = std::fs::remove_file(&file);
    }

    fn manifes_php_dengan_versi(version: &str) -> String {
        serde_json::json!({
            "8.4": {
                "version": version,
                "nts-vs17-x64": {
                    "zip": {
                        "path": "php-8.4.29-nts-Win32-vs17-x64.zip",
                        "sha256": "ed349675f2a8d34dd19867285465ee594e24157c4969c1fe7538366892f0eaa6",
                    }
                }
            }
        })
        .to_string()
    }

    #[test]
    fn php_manifest_menolak_versi_bukan_angka_bertitik() {
        for bad in [
            "../../evil",
            "8.4.29/../..",
            "..\\..\\evil",
            "v8.4.29",
            "8..29",
            "8.4.29-nts",
            "8.4.29 ",
            "",
            "8",
            "8.4.29.1.2",
            "8.4.29\n",
        ] {
            let json = manifes_php_dengan_versi(bad);
            assert!(
                parse_php_manifest(&json, "8.4").is_err(),
                "versi {bad:?} harus ditolak"
            );
        }
    }

    #[test]
    fn php_manifest_menerima_versi_angka_bertitik() {
        for good in ["8.4.29", "8.4", "10.11.6.1"] {
            let json = manifes_php_dengan_versi(good);
            let build = parse_php_manifest(&json, "8.4").expect("versi sah");
            assert_eq!(build.version, good);
        }
    }

    #[test]
    fn php_manifest_menolak_nama_berkas_berisi_path() {
        let json = serde_json::json!({
            "8.4": {
                "version": "8.4.29",
                "nts-vs17-x64": {
                    "zip": {
                        "path": "../../evil/php.zip",
                        "sha256": "ed349675f2a8d34dd19867285465ee594e24157c4969c1fe7538366892f0eaa6",
                    }
                }
            }
        })
        .to_string();
        assert!(parse_php_manifest(&json, "8.4").is_err());
    }

    #[test]
    fn apache_index_menolak_url_absolut_host_lain() {
        for html in [
            r#"<a href="https://evil.test/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">a</a>"#,
            r#"<a href="https://www.apachelounge.com.evil.test/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">a</a>"#,
            r#"<a href="http://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">a</a>"#,
            r#"<a href="//evil.test/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">a</a>"#,
        ] {
            assert!(parse_apache_index(html).is_err(), "{html} harus ditolak");
        }
    }

    #[test]
    fn apache_index_menerima_url_absolut_apachelounge() {
        let html = r#"<a href="https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">a</a>"#;
        assert_eq!(
            parse_apache_index(html).expect("url"),
            "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"
        );
    }

    fn folder_php_dengan_exe(dir: &std::path::Path) {
        std::fs::create_dir_all(dir).expect("mkdir");
        for name in ["php", "php-cgi"] {
            std::fs::write(dir.join(crate::platform::exe_name(name)), b"stub").expect("tulis");
        }
    }

    #[test]
    fn folder_php_sistem_yang_sah_diterima() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("larasan");
        let php = dir.path().join("php83");
        std::fs::create_dir_all(&app).expect("mkdir");
        folder_php_dengan_exe(&php);
        let checked = validate_system_php_dir(&php, &app).expect("folder php sah");
        assert!(checked.is_dir());
    }

    #[test]
    fn folder_php_sistem_tanpa_php_exe_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("larasan");
        let php = dir.path().join("php83");
        std::fs::create_dir_all(&app).expect("mkdir");
        std::fs::create_dir_all(&php).expect("mkdir");
        assert!(validate_system_php_dir(&php, &app).is_err());
        std::fs::write(php.join(crate::platform::exe_name("php")), b"stub").expect("tulis");
        assert!(
            validate_system_php_dir(&php, &app).is_err(),
            "folder tanpa php-cgi.exe harus ditolak"
        );
    }

    #[test]
    fn folder_php_sistem_di_dalam_folder_aplikasi_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("larasan");
        let php = app.join("bin").join("php").join("8.4.29");
        folder_php_dengan_exe(&php);
        assert!(validate_system_php_dir(&php, &app).is_err());
        assert!(validate_system_php_dir(&app, &app).is_err());
    }

    #[test]
    fn folder_php_sistem_yang_tidak_ada_atau_berkas_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("larasan");
        std::fs::create_dir_all(&app).expect("mkdir");
        assert!(validate_system_php_dir(&dir.path().join("hilang"), &app).is_err());
        let file = dir.path().join("php.txt");
        std::fs::write(&file, b"x").expect("tulis");
        assert!(validate_system_php_dir(&file, &app).is_err());
    }
}

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn versi_apache_dibandingkan_numerik() {
        let html = concat!(
            r#"<a href="/download/VS18/binaries/httpd-2.4.9-241231-Win64-VS18.zip">a</a>"#,
            r#"<a href="/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip">b</a>"#,
        );
        assert_eq!(
            parse_apache_index(html).expect("url"),
            "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"
        );
    }

    #[test]
    fn folder_toolkit_mengikuti_halaman() {
        let html = r#"<a href="/download/VS17/binaries/httpd-2.4.66-250101-Win64-VS17.zip">a</a>"#;
        assert_eq!(
            parse_apache_index(html).expect("url"),
            "https://www.apachelounge.com/download/VS17/binaries/httpd-2.4.66-250101-Win64-VS17.zip"
        );
    }
}
