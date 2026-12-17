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
            "https://www.apachelounge.com/download/VS17/binaries/httpd-{version}-win64-VS17.zip",
            None,
            InstallKind::Zip,
            Some("Apache24"),
            "Build Windows resmi dari Apache Lounge. Vendor tidak menerbitkan berkas checksum, jadi isi checksum manual sebelum memasang.",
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
            "Rilis resmi nginx.org. Vendor hanya menerbitkan tanda tangan PGP, bukan checksum, jadi isi checksum manual.",
        ),
        template(
            "php",
            "PHP (thread safe tidak diperlukan, pakai NTS)",
            ComponentKind::Php,
            "https://windows.php.net/download/",
            "https://windows.php.net/downloads/releases/php-{version}-nts-Win32-vs17-x64.zip",
            None,
            InstallKind::Zip,
            None,
            "Build resmi windows.php.net. Ambil nilai sha256 dari releases.json resmi, lalu tempel di kolom checksum.",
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
            "Arsip resmi MariaDB. Checksum tersedia di halaman rilis MariaDB.",
        ),
        template(
            "postgres",
            "PostgreSQL (binaries EDB)",
            ComponentKind::Database,
            "https://www.enterprisedb.com/download-postgresql-binaries",
            "https://get.enterprisedb.com/postgresql/postgresql-{version}-1-windows-x64-binaries.zip",
            None,
            InstallKind::Zip,
            Some("pgsql"),
            "Binaries resmi EDB. Checksum diumumkan di halaman unduh EDB.",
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
            "Unduhan resmi nodejs.org, checksum dari SHASUMS256.txt resmi.",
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
            "Paket embeddable resmi python.org.",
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
            "composer.phar resmi, checksum dari getcomposer.org.",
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
            "Rilis resmi phpMyAdmin beserta berkas .sha256.",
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
            "Rilis resmi mkcert. Tidak ada berkas checksum resmi; isi manual kalau mau memakai.",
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
            "ngrok v3 stabil. Butuh authtoken dari akun ngrok pengguna.",
        ),
    ]
}

pub fn find_template(id: &str) -> Option<ComponentTemplate> {
    templates().into_iter().find(|item| item.id == id)
}

fn fill(pattern: &str, version: &str) -> String {
    pattern.replace("{version}", version)
}

/// Membentuk komponen siap unduh dari pola URL + versi pilihan pengguna.
pub fn resolve(template: &ComponentTemplate, version: &str, checksum: Option<&str>) -> Result<Component> {
    let version = version.trim().trim_start_matches('v');
    if version.is_empty() {
        return Err(Error::config(format!(
            "versi untuk {} belum diisi",
            template.display
        )));
    }
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(Error::config(format!(
            "versi '{version}' mengandung karakter yang tidak diizinkan"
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
        .ok_or_else(|| Error::config(format!("URL tidak menunjuk ke sebuah file: {url}")))?;
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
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
                assert!(url.starts_with("https://"), "checksum {} harus https", template.id);
            }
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
