//! Katalog komponen pihak ketiga.
//!
//! Larasan tidak membundel binary apa pun. Setiap komponen diunduh dari situs
//! resmi vendornya saat pengguna memilihnya di Quick Add, lalu checksum-nya
//! diperiksa terhadap berkas checksum resmi vendor.
//!
//! Katalog berisi *pola* URL (bukan angka checksum yang diketik tangan), supaya
//! versi bisa dipilih pengguna dan alamatnya tetap alamat resmi.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallKind {
    /// Arsip ZIP, diekstrak ke folder versi.
    Zip,
    /// Arsip tar.gz, diekstrak ke folder versi.
    TarGz,
    /// Satu file executable/phar, disalin ke folder versi.
    SingleFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComponentKind {
    WebServer,
    Php,
    Database,
    Runtime,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentTemplate {
    pub id: String,
    pub display: String,
    pub kind: ComponentKind,
    pub homepage: String,
    /// Pola URL unduhan resmi. `{version}` diganti versi pilihan pengguna.
    pub url_template: String,
    /// Pola URL berkas checksum resmi vendor. `None` berarti vendor tidak
    /// menyediakan berkas checksum, sehingga pengguna harus mengisi sendiri.
    pub checksum_url_template: Option<String>,
    pub install: InstallKind,
    /// Folder di dalam arsip yang isinya dipakai sebagai root komponen.
    pub strip_prefix: Option<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Component {
    pub id: String,
    pub display: String,
    pub kind: ComponentKind,
    pub version: String,
    pub url: String,
    pub checksum_url: Option<String>,
    pub checksum: Option<String>,
    pub install: InstallKind,
    pub strip_prefix: Option<String>,
    pub homepage: String,
}

// Konstruktor tabel katalog: setiap argumen adalah satu kolom tetap, dan
// membungkusnya dalam struct hanya menambah lapisan tanpa menambah kejelasan.
#[allow(clippy::too_many_arguments)]
fn template(
    id: &str,
    display: &str,
    kind: ComponentKind,
    homepage: &str,
    url_template: &str,
    checksum_url_template: Option<&str>,
    install: InstallKind,
    strip_prefix: Option<&str>,
    notes: &str,
) -> ComponentTemplate {
    ComponentTemplate {
        id: id.to_string(),
        display: display.to_string(),
        kind,
        homepage: homepage.to_string(),
        url_template: url_template.to_string(),
        checksum_url_template: checksum_url_template.map(str::to_string),
        install,
        strip_prefix: strip_prefix.map(str::to_string),
        notes: notes.to_string(),
    }
}

/// Daftar komponen bawaan. Semua URL menunjuk ke domain resmi vendor.
pub fn templates() -> Vec<ComponentTemplate> {
    vec![
        template(
            "apache",
            "Apache HTTP Server (Apache Lounge)",
            ComponentKind::WebServer,
            "https://www.apachelounge.com/download/",
            "https://www.apachelounge.com/download/VS18/binaries/httpd-{version}-Win64-VS18.zip",
            None,
            InstallKind::Zip,
            Some("Apache24"),
            "Official Windows build from Apache Lounge. Apache Lounge names its archives with the build date, so the version is the full build token from the download page, for example 2.4.72-261209. Paste the SHA256 from the vendor's .txt checksum file before installing. Licence: Apache License 2.0.",
        ),
        template(
            "nginx",
            "Nginx",
            ComponentKind::WebServer,
            "https://nginx.org/en/download.html",
            "https://nginx.org/download/nginx-{version}.zip",
            None,
            InstallKind::Zip,
            Some("nginx-{version}"),
            "Official release from nginx.org. The vendor only publishes a PGP signature, not a checksum, so enter the checksum manually.",
        ),
        template(
            "php",
            "PHP (non thread safe build)",
            ComponentKind::Php,
            "https://windows.php.net/download/",
            "https://windows.php.net/downloads/releases/php-{version}-nts-Win32-{toolset}-x64.zip",
            None,
            InstallKind::Zip,
            None,
            "Official windows.php.net build. The toolkit follows the branch: 8.3 and older use vs16, 8.4 and 8.5 use vs17, 8.6 and newer use vs18. Copy the sha256 value from the official releases.json into the checksum field. Licence: PHP License 3.01.",
        ),
        template(
            "mariadb",
            "MariaDB",
            ComponentKind::Database,
            "https://mariadb.org/download/",
            "https://archive.mariadb.org/mariadb-{version}/winx64-packages/mariadb-{version}-winx64.zip",
            None,
            InstallKind::Zip,
            None,
            "Official MariaDB archive. The checksum is published on the MariaDB release page. Licence: GNU GPL version 2; the source for the exact version is linked from LICENSE-BUNDLED.txt.",
        ),
        template(
            "postgres",
            "PostgreSQL (EnterpriseDB binaries)",
            ComponentKind::Database,
            "https://www.enterprisedb.com/download-postgresql-binaries",
            "https://get.enterprisedb.com/postgresql/postgresql-{version}-1-windows-x64-binaries.zip",
            None,
            InstallKind::Zip,
            Some("pgsql"),
            "Official Windows binaries from EnterpriseDB. EnterpriseDB does not publish a checksum file for these archives, so the SHA256 has to be entered by hand; compute it from a download you made yourself. Licence: PostgreSQL Licence.",
        ),
        template(
            "node",
            "Node.js",
            ComponentKind::Runtime,
            "https://nodejs.org/en/download",
            "https://nodejs.org/dist/v{version}/node-v{version}-win-x64.zip",
            Some("https://nodejs.org/dist/v{version}/SHASUMS256.txt"),
            InstallKind::Zip,
            Some("node-v{version}-win-x64"),
            "Official nodejs.org download, checksum from the official SHASUMS256.txt.",
        ),
        template(
            "python",
            "Python (embeddable)",
            ComponentKind::Runtime,
            "https://www.python.org/downloads/windows/",
            "https://www.python.org/ftp/python/{version}/python-{version}-embed-amd64.zip",
            None,
            InstallKind::Zip,
            None,
            "Official python.org embeddable package. It has no pip, so packages cannot be installed until pip is added to it.",
        ),
        template(
            "composer",
            "Composer",
            ComponentKind::Tool,
            "https://getcomposer.org/download/",
            "https://getcomposer.org/download/{version}/composer.phar",
            Some("https://getcomposer.org/download/{version}/composer.phar.sha256sum"),
            InstallKind::SingleFile,
            None,
            "Official composer.phar, checksum from getcomposer.org.",
        ),
        template(
            "mkcert",
            "mkcert",
            ComponentKind::Tool,
            "https://github.com/FiloSottile/mkcert/releases",
            "https://github.com/FiloSottile/mkcert/releases/download/v{version}/mkcert-v{version}-windows-amd64.exe",
            None,
            InstallKind::SingleFile,
            None,
            "Official release from the mkcert GitHub repository. The project publishes no checksum file, so paste a SHA256 you trust before installing.",
        ),
        template(
            "ngrok",
            "ngrok",
            ComponentKind::Tool,
            "https://ngrok.com/download",
            "https://bin.equinox.io/c/bNyj1mQVY4c/ngrok-v3-stable-windows-amd64.zip",
            None,
            InstallKind::Zip,
            None,
            "Official ngrok v3 stable build for Windows amd64. ngrok publishes no checksum file, so paste the SHA256 you trust before installing.",
        ),
        template(
            "phpmyadmin",
            "phpMyAdmin",
            ComponentKind::Tool,
            "https://www.phpmyadmin.net/downloads/",
            "https://files.phpmyadmin.net/phpMyAdmin/{version}/phpMyAdmin-{version}-all-languages.zip",
            Some("https://files.phpmyadmin.net/phpMyAdmin/{version}/phpMyAdmin-{version}-all-languages.zip.sha256"),
            InstallKind::Zip,
            Some("phpMyAdmin-{version}-all-languages"),
            "Official phpMyAdmin release from phpmyadmin.net. Larasan publishes it as the phpmyadmin.test site and writes config.inc.php for the running MariaDB; that file holds no credentials. Licence: GNU GPL version 2.",
        ),
    ]
}

pub fn find_template(id: &str) -> Option<ComponentTemplate> {
    templates().into_iter().find(|item| item.id == id)
}

fn fill(pattern: &str, version: &str) -> String {
    pattern
        .replace("{version}", version)
        .replace("{toolset}", php_toolset(version))
}

/// Toolkit MSVC yang dipakai build Windows PHP untuk versi ini.
///
/// Bukti dari releases.json resmi: 8.3.x memakai vs16, 8.4.x dan 8.5.x
/// memakai vs17, 8.6.x memakai vs18. Versi 7.x masih memakai vc15.
pub fn php_toolset(version: &str) -> &'static str {
    let parts = crate::version::parse_version(version);
    if parts.is_empty() {
        return "vs17";
    }
    let major = parts.first().copied().unwrap_or(0);
    let minor = parts.get(1).copied().unwrap_or(0);
    match (major, minor) {
        (0..=7, _) => "vc15",
        (8, 0..=3) => "vs16",
        (8, 4..=5) => "vs17",
        _ => "vs18",
    }
}

/// Membentuk komponen siap unduh dari pola URL + versi pilihan pengguna.
pub fn resolve(
    template: &ComponentTemplate,
    version: &str,
    checksum: Option<&str>,
) -> Result<Component> {
    let version = version.trim().trim_start_matches('v');
    if version.is_empty() {
        return Err(Error::config(format!(
            "no version given for {}",
            template.display
        )));
    }
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(Error::config(format!(
            "version '{version}' contains characters that are not allowed"
        )));
    }
    // "." dan ".." lolos pemeriksaan karakter di atas, lalu gagal saat rename
    // dengan pesan sistem yang tidak menjelaskan apa pun.
    if version.chars().all(|c| c == '.') {
        return Err(Error::config(format!(
            "version '{version}' is not a version number"
        )));
    }

    Ok(Component {
        id: template.id.clone(),
        display: template.display.clone(),
        kind: template.kind,
        version: version.to_string(),
        url: fill(&template.url_template, version),
        checksum_url: template
            .checksum_url_template
            .as_ref()
            .map(|pattern| fill(pattern, version)),
        checksum: checksum.map(|value| value.trim().to_ascii_lowercase()),
        install: template.install,
        strip_prefix: template.strip_prefix.as_ref().map(|p| fill(p, version)),
        homepage: template.homepage.clone(),
    })
}

/// Nama file yang dipakai saat mengunduh, diambil dari URL.
pub fn file_name_from_url(url: &str) -> Result<String> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let name = without_query
        .rsplit('/')
        .next()
        .filter(|part| !part.is_empty())
        .ok_or_else(|| Error::config(format!("URL does not point to a file: {url}")))?;
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    /// Katalog harus menyebut lisensi komponen yang ikut dipasang, supaya
    /// pengguna bisa membacanya sebelum memasang, bukan sesudah.
    #[test]
    fn katalog_menyebut_lisensi_komponen_bawaan() {
        let semua = templates();
        for (id, lisensi) in [
            ("apache", "Apache License 2.0"),
            ("php", "PHP License 3.01"),
            ("mariadb", "GNU GPL version 2"),
        ] {
            let item = semua
                .iter()
                .find(|item| item.id == id)
                .unwrap_or_else(|| panic!("{id} harus ada di katalog"));
            assert!(
                item.notes.contains(lisensi),
                "katalog {id} harus menyebut \"{lisensi}\": {}",
                item.notes
            );
        }
    }

    use super::*;

    #[test]
    fn resolve_mengisi_versi_di_url() {
        let template = find_template("node").expect("ada");
        let component = resolve(&template, "v22.11.0", None).expect("resolve");
        assert_eq!(component.version, "22.11.0");
        assert_eq!(
            component.url,
            "https://nodejs.org/dist/v22.11.0/node-v22.11.0-win-x64.zip"
        );
        assert_eq!(
            component.checksum_url.as_deref(),
            Some("https://nodejs.org/dist/v22.11.0/SHASUMS256.txt")
        );
    }

    #[test]
    fn resolve_menolak_versi_kosong() {
        let template = find_template("php").expect("ada");
        assert!(resolve(&template, "  ", None).is_err());
    }

    #[test]
    fn resolve_menolak_versi_aneh() {
        let template = find_template("php").expect("ada");
        assert!(resolve(&template, "8.3; rm -rf /", None).is_err());
    }

    #[test]
    fn semua_template_punya_url_https() {
        for template in templates() {
            assert!(
                template.url_template.starts_with("https://"),
                "{} harus https",
                template.id
            );
            if let Some(url) = &template.checksum_url_template {
                assert!(
                    url.starts_with("https://"),
                    "checksum {} must use https",
                    template.id
                );
            }
        }
    }

    /// "." dan ".." bukan nomor versi: ditolak dengan pesan yang jelas, bukan
    /// gagal saat rename.
    #[test]
    fn versi_yang_seluruhnya_titik_ditolak() {
        let template = find_template("apache").expect("templat");
        for versi in [".", "..", "..."] {
            let hasil = resolve(&template, versi, Some("00"));
            assert!(hasil.is_err(), "versi {versi} harus ditolak");
        }
    }

    #[test]
    fn file_name_dari_url() {
        assert_eq!(
            file_name_from_url("https://nginx.org/download/nginx-1.29.0.zip").expect("nama"),
            "nginx-1.29.0.zip"
        );
        assert!(file_name_from_url("https://nginx.org/download/").is_err());
    }
}

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn tidak_ada_komponen_ganda() {
        let ids: Vec<String> = templates().into_iter().map(|item| item.id).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(ids.len(), unique.len(), "id komponen ganda: {ids:?}");
    }

    #[test]
    fn url_phpmyadmin_menunjuk_berkas_dan_checksum_resmi() {
        let template = find_template("phpmyadmin").expect("phpmyadmin");
        let component = resolve(&template, "5.2.3", None).expect("resolve");
        assert_eq!(
            component.url,
            "https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip"
        );
        assert_eq!(
            component.checksum_url.as_deref(),
            Some("https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip.sha256")
        );
        assert_eq!(
            component.strip_prefix.as_deref(),
            Some("phpMyAdmin-5.2.3-all-languages"),
            "folder di dalam zip harus dilepas supaya index.php ada di akar folder versi"
        );
        assert!(
            template.notes.contains("GNU GPL version 2"),
            "lisensi harus disebut: {}",
            template.notes
        );
    }

    #[test]
    fn url_apache_menunjuk_berkas_yang_benar() {
        let template = find_template("apache").expect("apache");
        let component = resolve(&template, "2.4.72-261209", None).expect("resolve");
        assert_eq!(
            component.url,
            "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"
        );
    }

    #[test]
    fn url_php_memakai_toolkit_sesuai_branch() {
        let template = find_template("php").expect("php");
        let url = |version: &str| resolve(&template, version, None).expect("resolve").url;
        assert_eq!(
            url("8.3.38"),
            "https://windows.php.net/downloads/releases/php-8.3.38-nts-Win32-vs16-x64.zip"
        );
        assert_eq!(
            url("8.4.29"),
            "https://windows.php.net/downloads/releases/php-8.4.29-nts-Win32-vs17-x64.zip"
        );
        assert_eq!(
            url("8.6.1"),
            "https://windows.php.net/downloads/releases/php-8.6.1-nts-Win32-vs18-x64.zip"
        );
    }

    #[test]
    fn tidak_menjanjikan_berkas_checksum_yang_tidak_ada() {
        for id in ["mkcert", "ngrok"] {
            let template = find_template(id).expect(id);
            assert!(
                template.checksum_url_template.is_none(),
                "{id} tidak punya berkas checksum resmi"
            );
        }
    }
}
