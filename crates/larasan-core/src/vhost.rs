//! Pembuatan virtual host untuk Apache dan Nginx, plus penyesuaian file
//! konfigurasi bawaan dari paket resmi.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::state::Settings;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Site {
    pub name: String,
    pub root: PathBuf,
    /// Akar dokumen kalau berbeda dari folder situs, mis. `public/` untuk
    /// Laravel. `None` berarti folder situs itu sendiri. Nilainya path penuh
    /// (folder situs + subfolder), supaya vhost tidak perlu menyusun ulang.
    #[serde(default)]
    pub docroot: Option<PathBuf>,
    pub php: bool,
    pub tls: bool,
    pub paused: bool,
    /// Versi PHP yang dipakai situs ini; `None` berarti versi aktif.
    pub php_version: Option<String>,
    /// Port FastCGI versi PHP situs ini; `None` berarti port bawaan pengaturan.
    pub php_port: Option<u16>,
}

impl Site {
    pub fn new(name: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
            docroot: None,
            php: true,
            tls: false,
            paused: false,
            php_version: None,
            php_port: None,
        }
    }

    pub fn hostname(&self, tld: &str) -> String {
        format!("{}.{}", self.name, tld)
    }

    /// Folder yang benar-benar disajikan. Situs Laravel memakai `public/`,
    /// bukan akar proyek: tanpa ini alamat situs menghasilkan 403/404 walau
    /// PHP-nya hidup.
    pub fn akar_dokumen(&self) -> &Path {
        self.docroot.as_deref().unwrap_or(&self.root)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Discovery {
    pub sites: Vec<Site>,
    pub skipped: Vec<String>,
}

/// Nama folder hanya boleh huruf kecil, angka, dan tanda hubung, karena
/// dipakai langsung sebagai nama host.
pub fn validate_name(name: &str) -> Result<String> {
    let lowered = name.trim().to_lowercase();
    if lowered.is_empty() {
        return Err(Error::config("project name must not be empty"));
    }
    if lowered.len() > 63 {
        return Err(Error::config("project name must be at most 63 characters"));
    }
    let valid = lowered
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !lowered.starts_with('-')
        && !lowered.ends_with('-');
    if !valid {
        return Err(Error::config(format!(
            "project name '{name}' may only contain lowercase letters, digits and hyphens"
        )));
    }
    Ok(lowered)
}

pub fn site_url(name: &str, tld: &str, tls: bool) -> String {
    site_url_with_port(name, tld, tls, if tls { 443 } else { 80 })
}

/// URL situs dengan port. Port standar tidak ditulis, port lain ditulis,
/// karena tanpa itu semua tautan mati setelah port diganti.
pub fn site_url_with_port(name: &str, tld: &str, tls: bool, port: u16) -> String {
    let scheme = if tls { "https" } else { "http" };
    let default_port = if tls { 443 } else { 80 };
    if port == default_port {
        format!("{scheme}://{name}.{tld}")
    } else {
        format!("{scheme}://{name}.{tld}:{port}")
    }
}

/// Apakah situs ini butuh PHP.
///
/// Dulu hanya `index.php` di akar folder yang diperiksa, jadi situs PHP tanpa
/// index.php (atau Laravel, yang entri utamanya `public/index.php` dan
/// `artisan`) disajikan sebagai berkas teks. Sekarang pemindaiannya dangkal
/// tetapi mencakup beberapa penanda yang lazim.
pub fn site_uses_php(root: &Path) -> bool {
    const MARKERS: [&str; 4] = ["index.php", "artisan", "composer.json", "wp-config.php"];
    for marker in MARKERS {
        if root.join(marker).exists() {
            return true;
        }
    }
    for sub in ["public", "web", "htdocs", "www"] {
        if root.join(sub).join("index.php").exists() {
            return true;
        }
    }
    // Berkas .php di akar folder, sebanyak apa pun, juga cukup.
    match std::fs::read_dir(root) {
        Ok(entries) => entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext.eq_ignore_ascii_case("php"))
                .unwrap_or(false)
        }),
        Err(_) => false,
    }
}

/// Akar dokumen bawaan untuk folder situs, relatif terhadap folder itu.
///
/// Laravel menaruh front controller di `public/index.php`, jadi akar dokumen
/// situs Laravel adalah `public`. Situs biasa dengan `index.php` di akar
/// memakai akarnya sendiri (`None`). Deteksi ini hanya nilai bawaan saat situs
/// dibuat: pengguna tetap bisa mengubahnya sendiri di panel situs.
pub fn deteksi_akar_dokumen(root: &Path) -> Option<String> {
    // Satu aturan untuk semua jenis aplikasi: kalau front controller ada di
    // `public/index.php`, akar dokumennya `public`. Laravel (Quick App maupun
    // unduhan sendiri) berbentuk sama; situs biasa dengan index.php di akar
    // memakai akarnya sendiri.
    if root.join("public").join("index.php").is_file() {
        return Some("public".to_string());
    }
    None
}

/// Memeriksa akar dokumen yang diminta pengguna. Hanya subfolder di dalam
/// folder situs yang diterima: akar dokumen di luar folder situs akan
/// menyajikan berkas yang bukan milik situs itu.
pub fn validasi_akar_dokumen(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim().trim_matches('/').replace('\\', "/");
    if rel.is_empty() || rel == "." {
        return Ok(root.to_path_buf());
    }
    if rel.contains(':') || rel.starts_with('/') {
        return Err(Error::config(format!(
            "the document root must be a folder inside the site folder, not {rel}"
        )));
    }
    let mut hasil = root.to_path_buf();
    for bagian in rel.split('/') {
        if bagian.is_empty() || bagian == "." || bagian == ".." {
            return Err(Error::config(format!(
                "the document root must be a folder inside the site folder, not {rel}"
            )));
        }
        hasil.push(bagian);
    }
    if !hasil.is_dir() {
        return Err(Error::config(format!(
            "{} is not a folder inside {}",
            rel,
            root.display()
        )));
    }
    Ok(hasil)
}

/// Memindai folder www: setiap subfolder menjadi satu situs.
pub fn discover_sites(www: &Path) -> Result<Discovery> {
    let mut discovery = Discovery::default();
    let entries = match std::fs::read_dir(www) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(discovery),
        Err(err) => return Err(Error::io(www, err)),
    };

    // B-14: nama host diturunkan dari nama folder (huruf kecil), tetapi akar
    // situs memakai path folder yang sebenarnya. Menyusun ulang path dari nama
    // yang sudah diturunkan membuat folder bernama `Blog` tidak ditemukan di
    // sistem berkas yang membedakan huruf besar-kecil.
    let mut ditemukan: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(www, e))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let raw = entry.file_name().to_string_lossy().to_string();
        if raw.starts_with('.') || raw.starts_with('_') {
            continue;
        }
        match validate_name(&raw) {
            Ok(name) => ditemukan.push((name, path)),
            Err(_) => discovery.skipped.push(raw),
        }
    }

    ditemukan.sort_by(|kiri, kanan| kiri.0.cmp(&kanan.0));
    discovery.sites = ditemukan
        .into_iter()
        .map(|(name, root)| {
            let php = site_uses_php(&root);
            Site {
                name,
                root,
                docroot: None,
                php,
                tls: false,
                paused: false,
                php_version: None,
                php_port: None,
            }
        })
        .collect();
    Ok(discovery)
}

fn apache_php_block(port: u16, indent: &str) -> String {
    format!(
        "{indent}<FilesMatch \"\\.php$\">\n{indent}    SetHandler \"proxy:fcgi://127.0.0.1:{port}\"\n{indent}</FilesMatch>\n",
        port = port
    )
}

/// Port FastCGI satu situs: port versinya kalau ada, kalau tidak port bawaan
/// dari `settings.php_fastcgi_port`.
fn php_port_situs(site: &Site, settings: &Settings) -> u16 {
    site.php_port.unwrap_or(settings.php_fastcgi_port)
}

pub fn apache_vhost(site: &Site, settings: &Settings, layout: &Layout) -> String {
    // B-19: sertifikat yang sudah tidak ada tidak boleh tetap dirujuk. Dulu
    // vhost HTTPS menunjuk berkas yang hilang, dan web server menolak menyala
    // sama sekali (Apache: AH00526/AH02565) sehingga SEMUA situs ikut mati.
    // Situs yang sertifikatnya hilang turun ke HTTP biasa, dan keadaannya
    // dilaporkan di catatan sinkronisasi.
    let tls = site.tls && crate::ssl::cert_aktif(layout, &site.name);
    if site.paused {
        // Penanda Larasan wajib ada di baris pertama: berkas vhost tanpa
        // penanda dianggap milik pengguna dan tidak pernah dibersihkan saat
        // situsnya dihapus.
        return format!(
            "{PENANDA_LARASAN}\n# {} dijeda lewat Larasan, virtual host tidak aktif\n",
            site.name
        );
    }
    let root = layout.config_path(site.akar_dokumen());
    let logs = layout.config_path(&layout.logs());
    let mut out = String::new();
    out.push_str("# dibuat otomatis oleh Larasan, jangan diedit manual\n");
    out.push_str(&format!("<VirtualHost *:{}>\n", settings.http_port));
    out.push_str(&format!(
        "    ServerName {}\n",
        site.hostname(&settings.tld)
    ));
    out.push_str(&format!(
        "    ServerAlias www.{}\n",
        site.hostname(&settings.tld)
    ));
    out.push_str(&format!("    DocumentRoot \"{root}\"\n"));
    out.push_str(&format!("    <Directory \"{root}\">\n"));
    // Tanpa Indexes: folder tanpa index.* tidak lagi menampilkan daftar isi.
    out.push_str("        Options FollowSymLinks\n");
    out.push_str("        AllowOverride All\n");
    out.push_str("        Require all granted\n");
    // Berkas berawalan titik tidak pernah disajikan: .env berisi kata sandi
    // database, .git berisi seluruh riwayat, dan catatan situs dulu ada di
    // sini. Ini lapis kedua - lapis pertama adalah tidak menyimpan berkas
    // sensitif di folder situs sama sekali.
    // .well-known DIKECUALIKAN, sama seperti di nginx: folder itu dipakai
    // penerbitan sertifikat (ACME http-01), dan menolaknya membuat sertifikat
    // situs Apache tidak bisa diperbarui.
    // Dua blok, bukan satu pola dengan lookahead: bagian yang cocok belakangan
    // menimpa yang sebelumnya, dan pola ini tidak bergantung pada mesin regex
    // apa pun. Pola yang ditolak httpd berarti situs Apache tidak menyala sama
    // sekali di mesin pemilik.
    out.push_str("        <FilesMatch \"^\\\\.\">\n");
    out.push_str("            Require all denied\n");
    out.push_str("        </FilesMatch>\n");
    out.push_str("        <FilesMatch \"^\\\\.well-known\">\n");
    out.push_str("            Require all granted\n");
    out.push_str("        </FilesMatch>\n");
    out.push_str("    </Directory>\n");
    out.push_str("    Header always set X-Content-Type-Options \"nosniff\"\n");
    // Sengaja tanpa Strict-Transport-Security di mana pun. Keputusan pemilik
    // 2026-12-20: HSTS setahun pada domain .test bisa mengunci pengguna dari
    // http:// setelah sertifikat situs dihapus, dan itu kerusakan yang tidak
    // bisa ia batalkan sendiri. Header yang dulu ditulis di blok HTTP juga
    // diabaikan peramban (HSTS hanya berlaku dari HTTPS), jadi menulisnya di
    // sana hanya membuat kode seolah-olah Larasan memasang HSTS.
    if site.php {
        out.push_str(&apache_php_block(php_port_situs(site, settings), "    "));
        out.push_str("    DirectoryIndex index.php index.html\n");
    } else {
        out.push_str("    DirectoryIndex index.html index.htm\n");
    }
    out.push_str(&format!(
        "    ErrorLog \"{logs}/{}-error.log\"\n",
        site.name
    ));
    out.push_str(&format!(
        "    CustomLog \"{logs}/{}-access.log\" combined\n",
        site.name
    ));
    out.push_str("</VirtualHost>\n");

    if tls {
        let cert = layout.config_path(&layout.cert_dir().join(format!("{}.pem", site.name)));
        let key = layout.config_path(&layout.cert_dir().join(format!("{}-key.pem", site.name)));
        out.push_str(&format!("\n<VirtualHost *:{}>\n", settings.https_port));
        out.push_str(&format!(
            "    ServerName {}\n",
            site.hostname(&settings.tld)
        ));
        // Alias www harus ada di kedua blok: tanpa itu www.<situs> lewat HTTPS
        // dilayani virtual host lain yang kebetulan lebih dulu, sehingga
        // pengguna melihat situs yang salah.
        out.push_str(&format!(
            "    ServerAlias www.{}\n",
            site.hostname(&settings.tld)
        ));
        out.push_str(&format!("    DocumentRoot \"{root}\"\n"));
        // Aturan folder yang sama dengan blok HTTP. Tanpa blok ini, berkas
        // httpd.conf bawaan (<Directory ".../htdocs"> dengan AllowOverride
        // None) yang berlaku: .htaccess diabaikan, jadi tautan permanen
        // WordPress/Laravel mati di HTTPS, dan DirectoryIndex index.php hilang
        // sehingga alamat "/" menampilkan daftar berkas, bukan halaman depan.
        out.push_str(&format!("    <Directory \"{root}\">\n"));
        out.push_str("        Options FollowSymLinks\n");
        out.push_str("        AllowOverride All\n");
        out.push_str("        Require all granted\n");
        // Lapis kedua yang sama dengan blok HTTP: berkas berawalan titik tidak
        // pernah disajikan, termasuk di HTTPS, dan .well-known tetap
        // dikecualikan supaya penerbitan sertifikat tidak ikut tertutup.
        out.push_str("        <FilesMatch \"^\\\\.\">\n");
        out.push_str("            Require all denied\n");
        out.push_str("        </FilesMatch>\n");
        out.push_str("        <FilesMatch \"^\\\\.well-known\">\n");
        out.push_str("            Require all granted\n");
        out.push_str("        </FilesMatch>\n");
        out.push_str("    </Directory>\n");
        out.push_str("    Header always set X-Content-Type-Options \"nosniff\"\n");
        out.push_str("    SSLEngine on\n");
        out.push_str(&format!("    SSLCertificateFile \"{cert}\"\n"));
        out.push_str(&format!("    SSLCertificateKeyFile \"{key}\"\n"));
        if site.php {
            out.push_str(&apache_php_block(php_port_situs(site, settings), "    "));
            out.push_str("    DirectoryIndex index.php index.html\n");
        } else {
            out.push_str("    DirectoryIndex index.html index.htm\n");
        }
        // Log situs juga untuk permintaan HTTPS: tanpa ini, permintaan HTTPS
        // hanya tercatat di log utama Apache dan tidak di log situsnya.
        out.push_str(&format!(
            "    ErrorLog \"{logs}/{}-error.log\"\n",
            site.name
        ));
        out.push_str(&format!(
            "    CustomLog \"{logs}/{}-access.log\" combined\n",
            site.name
        ));
        out.push_str("</VirtualHost>\n");
    }
    out
}

pub fn nginx_server(site: &Site, settings: &Settings, layout: &Layout) -> String {
    // B-19: sama seperti Apache, server block HTTPS yang sertifikatnya hilang
    // membuat nginx menolak menyala. Situsnya turun ke HTTP biasa.
    let tls = site.tls && crate::ssl::cert_aktif(layout, &site.name);
    if site.paused {
        // Sama seperti Apache: penanda di baris pertama membuat berkas ini
        // dikenali sebagai milik Larasan dan ikut dibersihkan saat situsnya
        // dihapus.
        return format!(
            "{PENANDA_LARASAN}\n# {} dijeda lewat Larasan, server block tidak aktif\n",
            site.name
        );
    }
    let root = layout.config_path(site.akar_dokumen());
    let logs = layout.config_path(&layout.logs());
    let mut out = String::new();
    out.push_str("# dibuat otomatis oleh Larasan, jangan diedit manual\n");
    out.push_str("server {\n");
    out.push_str(&format!("    listen 127.0.0.1:{};\n", settings.http_port));
    out.push_str(&format!(
        "    server_name {} www.{};\n",
        site.hostname(&settings.tld),
        site.hostname(&settings.tld)
    ));
    out.push_str(&format!("    root \"{root}\";\n"));
    out.push_str("    index index.php index.html index.htm;\n");
    out.push_str(&format!(
        "    access_log \"{logs}/{}-access.log\";\n",
        site.name
    ));
    out.push_str(&format!(
        "    error_log \"{logs}/{}-error.log\";\n",
        site.name
    ));
    // Berkas berawalan titik tidak pernah disajikan (lihat catatan yang sama
    // pada vhost Apache). .well-known dikecualikan karena dipakai penerbitan
    // sertifikat.
    out.push_str("    location ~ /\\.(?!well-known) { deny all; }\n");
    out.push_str("    location / { try_files $uri $uri/ /index.php?$query_string; }\n");
    out.push_str("    add_header X-Content-Type-Options \"nosniff\" always;\n");
    if site.php {
        out.push_str("    location ~ \\.php(/|$) {\n");
        out.push_str(&format!(
            "        fastcgi_pass 127.0.0.1:{};\n",
            php_port_situs(site, settings)
        ));
        out.push_str("        fastcgi_index index.php;\n");
        // B-08: fastcgi_params disalin ke etc/nginx oleh engine, dan include
        // relatif diselesaikan terhadap folder nginx.conf.
        out.push_str("        include fastcgi_params;\n");
        // Penjaga berkas skrip, BUKAN try_files. try_files di dalam location
        // php menulis ulang $uri menjadi nama skrip dan mengosongkan
        // $fastcgi_path_info, sehingga /index.php/artikel/1 sampai ke PHP
        // dengan PATH_INFO kosong (diukur di nginx 1.18: try_files membuat
        // PATH_INFO kosong, if (!-f ...) tidak).
        out.push_str("        fastcgi_split_path_info ^(.+\\.php)(/.+)$;\n");
        out.push_str("        if (!-f $document_root$fastcgi_script_name) { return 404; }\n");
        out.push_str("        fastcgi_param PATH_INFO $fastcgi_path_info;\n");
        out.push_str("        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n");
        out.push_str("    }\n");
    }
    out.push_str("}\n");

    if tls {
        let cert = layout.config_path(&layout.cert_dir().join(format!("{}.pem", site.name)));
        let key = layout.config_path(&layout.cert_dir().join(format!("{}-key.pem", site.name)));
        out.push_str("\nserver {\n");
        out.push_str(&format!(
            "    listen 127.0.0.1:{} ssl;\n",
            settings.https_port
        ));
        // Alias www harus ada di blok HTTPS juga: tanpa itu
        // https://www.<situs> dilayani server block lain yang kebetulan lebih
        // dulu, sehingga pengguna melihat situs yang salah di alamat www.
        out.push_str(&format!(
            "    server_name {} www.{};\n",
            site.hostname(&settings.tld),
            site.hostname(&settings.tld)
        ));
        out.push_str(&format!("    root \"{root}\";\n"));
        out.push_str(&format!("    ssl_certificate \"{cert}\";\n"));
        out.push_str(&format!("    ssl_certificate_key \"{key}\";\n"));
        out.push_str("    index index.php index.html index.htm;\n");
        // Log situs dan header keamanan harus ada di blok HTTPS juga: tanpa
        // access_log, permintaan HTTPS tidak pernah tercatat di log situsnya.
        out.push_str(&format!(
            "    access_log \"{logs}/{}-access.log\";\n",
            site.name
        ));
        out.push_str(&format!(
            "    error_log \"{logs}/{}-error.log\";\n",
            site.name
        ));
        // Blok HTTPS harus menyajikan halaman dengan cara yang sama seperti
        // blok HTTP. Tanpa try_files, jalur dalam yang tidak punya berkas
        // fisik dijawab 404 hanya pada situs HTTPS, padahal situs HTTP yang
        // sama menyajikannya lewat index.php: halaman depan tampil, lalu
        // memuat ulang di /artikel/1 memberi 404.
        // Berkas berawalan titik tidak pernah disajikan (lihat catatan yang sama
        // pada vhost Apache). .well-known dikecualikan karena dipakai penerbitan
        // sertifikat.
        out.push_str("    location ~ /\\.(?!well-known) { deny all; }\n");
        out.push_str("    location / { try_files $uri $uri/ /index.php?$query_string; }\n");
        out.push_str("    add_header X-Content-Type-Options \"nosniff\" always;\n");
        if site.php {
            out.push_str("    location ~ \\.php(/|$) {\n");
            out.push_str(&format!(
                "        fastcgi_pass 127.0.0.1:{};\n",
                php_port_situs(site, settings)
            ));
            // B-08: include relatif dicari dari prefix nginx, bukan dari folder
            // conf, sehingga nginx menolak start. Pakai path absolut.
            out.push_str("        fastcgi_index index.php;\n");
            out.push_str("        include fastcgi_params;\n");
            // Path info dipisah seperti di blok HTTP: tanpa ini URL yang
            // memuat path setelah .php (/index.php/artikel/1) diperlakukan
            // berbeda oleh blok HTTPS dan blok HTTP untuk situs yang sama.
            // Penjaganya if (!-f ...), bukan try_files, karena try_files
            // mengosongkan $fastcgi_path_info.
            out.push_str("        fastcgi_split_path_info ^(.+\\.php)(/.+)$;\n");
            out.push_str("        if (!-f $document_root$fastcgi_script_name) { return 404; }\n");
            out.push_str("        fastcgi_param PATH_INFO $fastcgi_path_info;\n");
            out.push_str(
                "        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n",
            );
            out.push_str("    }\n");
        }
        out.push_str("}\n");
    }
    out
}

pub fn hosts_entries(sites: &[Site], settings: &Settings) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for site in sites {
        if site.paused {
            continue;
        }
        entries.push(("127.0.0.1".to_string(), site.hostname(&settings.tld)));
        entries.push((
            "127.0.0.1".to_string(),
            format!("www.{}", site.hostname(&settings.tld)),
        ));
    }
    entries
}

/// Menulis semua virtual host ke `etc/vhosts/`.
/// Penanda yang ditulis Larasan di baris pertama setiap konfigurasi buatannya.
const PENANDA_LARASAN: &str = "# dibuat otomatis oleh Larasan";

/// Keterangan yang ditulis di httpd.conf ketika Listen dipaksa ke loopback.
///
/// t8: paksaan itu tidak boleh diam-diam. Pengguna yang sengaja ingin situsnya
/// bisa dibuka dari HP di jaringan yang sama harus melihat sebabnya di berkas,
/// di catatan sinkronisasi, dan di UI.
pub const KOMENTAR_LOOPBACK: &str = "# Larasan listens on 127.0.0.1 only: the local sites do not need to be reachable from the network, and binding every interface would expose Apache to the LAN.";

/// Apakah berkas konfigurasi ini ditulis Larasan.
///
/// Berkas yang tidak bisa dibaca dianggap bukan milik Larasan: lebih baik satu
/// berkas sisa tertinggal daripada berkas pengguna terhapus.
fn ditulis_larasan(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(isi) => isi.starts_with(PENANDA_LARASAN),
        Err(_) => false,
    }
}

pub fn write_vhosts(
    sites: &[Site],
    settings: &Settings,
    layout: &Layout,
) -> Result<(Vec<PathBuf>, bool, Vec<PathBuf>)> {
    write_vhosts_kecuali(sites, settings, layout, &[])
}

/// `write_vhosts` dengan daftar situs yang berkasnya TIDAK boleh disentuh.
///
/// Dipakai saat akar dokumen sebuah situs tidak lagi sah: menulis vhost baru
/// akan membuat web server menyajikan folder yang lebih luas (akar situs,
/// lengkap dengan .env dan .git), dan menghapus berkasnya sama saja mematikan
/// situs itu tanpa penjelasan. Berkas lama dipertahankan apa adanya, dan
/// pemanggil melaporkan situs yang dilewati.
pub fn write_vhosts_kecuali(
    sites: &[Site],
    settings: &Settings,
    layout: &Layout,
    lewati: &[String],
) -> Result<(Vec<PathBuf>, bool, Vec<PathBuf>)> {
    let dir = layout.vhost_dir();
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;

    // N-16: tidak ada pengosongan folder lebih dulu. Isi yang seharusnya
    // dihitung di memori, dibandingkan dengan isi folder, lalu hanya yang
    // berbeda ditulis dan hanya yang situsnya hilang dihapus. Folder yang
    // sempat kosong membuat web server bisa restart tanpa satu pun vhost.
    let mut desired: BTreeMap<String, String> = BTreeMap::new();
    let jangan_sentuh: Vec<String> = lewati
        .iter()
        .flat_map(|nama| [format!("apache-{nama}.conf"), format!("nginx-{nama}.conf")])
        .collect();
    for site in sites.iter().filter(|site| !lewati.contains(&site.name)) {
        desired.insert(
            format!("apache-{}.conf", site.name),
            apache_vhost(site, settings, layout),
        );
        desired.insert(
            format!("nginx-{}.conf", site.name),
            nginx_server(site, settings, layout),
        );
    }

    let mut written = Vec::new();
    let mut changed = false;
    // Suntingan pengguna yang tertimpa disalin lebih dulu; jalurnya dilaporkan
    // ke pemanggil supaya bisa ditampilkan dan dicatat.
    let mut cadangan: Vec<PathBuf> = Vec::new();

    // Satu langkah untuk kedua web server: kalau satu berkas gagal ditulis,
    // semua yang sudah ditulis di putaran ini dikembalikan ke isi sebelumnya.
    // Tanpa itu Apache bisa memakai vhost baru sementara Nginx masih yang lama,
    // dan pengguna melihat situs jalan di satu server tapi tidak di server lain
    // tanpa sebab yang jelas.
    let mut sebelumnya: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
    for (name, content) in &desired {
        let path = dir.join(name);
        let lama = std::fs::read(&path).ok();
        match write_if_changed_dengan_cadangan(&path, content, &layout.data()) {
            Ok((berubah, salinan)) => {
                if berubah {
                    sebelumnya.push((path.clone(), lama));
                }
                changed |= berubah;
                if let Some(salinan) = salinan {
                    cadangan.push(salinan);
                }
                written.push(path);
            }
            Err(err) => {
                pulihkan_vhost(&sebelumnya);
                return Err(err);
            }
        }
    }

    // Berkas milik Larasan yang situsnya sudah tidak ada ikut dihapus, dan itu
    // juga perubahan yang harus memicu reload.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.starts_with("apache-") || name.starts_with("nginx-")) {
                continue;
            }
            if desired.contains_key(&name) || jangan_sentuh.contains(&name) {
                continue;
            }
            // B-24: folder vhost di-Include oleh httpd.conf, jadi pengguna
            // wajar menaruh berkasnya sendiri di sana, dan nama seperti
            // `apache-toko-sendiri.conf` tidak boleh ikut terhapus hanya karena
            // berawalan sama. Yang dihapus hanya berkas yang benar-benar
            // ditulis Larasan, dikenali dari penanda di baris pertamanya.
            let path = entry.path();
            if !ditulis_larasan(&path) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                changed = true;
            }
        }
    }

    Ok((written, changed, cadangan))
}

/// Menyesuaikan httpd.conf bawaan paket Apache agar memakai folder portable
/// Larasan. Hanya baris yang relevan yang diubah.
/// Menyesuaikan `httpd.conf` bawaan paket Apache Lounge.
///
/// `server_root` adalah folder versi Apache (folder yang berisi `bin/`,
/// `conf/`, `modules/`, dan `htdocs/`). Path relatif di httpd.conf — termasuk
/// `LoadModule headers_module modules/mod_headers.so` dan
/// `Include conf/extra/proxy-html.conf` — dihitung dari ServerRoot, jadi
/// mengarahkannya ke folder aplikasi membuat Apache berhenti sebelum membuka
/// port: modul dan berkas include tidak ditemukan.
/// Apakah berkas modul yang disebut `LoadModule` benar-benar ada.
///
/// Path di httpd.conf dihitung dari ServerRoot. Kalau folder `modules` sama
/// sekali tidak ada, pertanyaan ini tidak bisa dijawab dari sini: yang
/// dilaporkan pemanggil adalah paket Apache yang tidak lengkap, bukan modul
/// satu per satu.
fn modul_ada(path: &str, server_root: &Path) -> bool {
    // httpd.conf boleh menulis path modul dengan tanda kutip:
    // LoadModule foo_module "modules/mod_foo.so". Tanpa dibuang, kutipnya
    // dianggap bagian nama berkas dan modul yang ada dilaporkan hilang.
    let path = path.trim().trim_matches('"');
    let berkas = Path::new(path);
    if berkas.is_absolute() {
        return berkas.exists();
    }
    let folder = server_root.join("modules");
    if !folder.is_dir() {
        return true;
    }
    server_root.join(berkas).exists()
}

/// Satu baris `LoadModule` yang berkasnya tidak ada tidak boleh tetap aktif:
/// Apache berhenti sebelum membuka port dan pengguna hanya melihat satu modul
/// per percobaan start. Baris itu dinonaktifkan dengan alasan yang terbaca di
/// berkasnya sendiri.
fn baris_loadmodule(line: &str, server_root: &Path) -> String {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("LoadModule ") else {
        return line.to_string();
    };
    let mut bagian = rest.split_whitespace();
    let (Some(nama), Some(path)) = (bagian.next(), bagian.next()) else {
        return line.to_string();
    };
    if modul_ada(path, server_root) {
        return line.to_string();
    }
    format!(
        "#LoadModule {nama} {path}   # not loaded: the file is not in this Apache folder, so Apache would stop before it opens a port"
    )
}

/// Argumen sebuah baris direktif Apache, kalau baris itu memang memakai
/// direktif tersebut. Direktif Apache tidak peka huruf besar-kecil, dan nama
/// direktif harus utuh: `ListenFoo` bukan `Listen`.
pub fn direktif<'a>(baris: &'a str, nama: &str) -> Option<&'a str> {
    let trimmed = baris.trim_start();
    let depan = trimmed.get(..nama.len())?;
    if !depan.eq_ignore_ascii_case(nama) {
        return None;
    }
    let sisa = &trimmed[nama.len()..];
    if sisa.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    Some(sisa)
}

/// Alamat yang hanya bisa dijangkau dari mesin ini.
fn alamat_loopback(alamat: &str) -> bool {
    alamat == "127.0.0.1"
        || alamat == "[::1]"
        || alamat == "::1"
        || alamat.eq_ignore_ascii_case("localhost")
}

/// Baris `Listen` yang mengikat antarmuka selain loopback, beserta nomor
/// barisnya (mulai 1). Dipakai pemeriksaan sebelum start: berkas include yang
/// tidak bisa ditulis ulang tidak boleh lolos diam-diam.
pub fn listen_non_loopback(text: &str) -> Vec<(usize, String)> {
    let mut hasil = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let Some(rest) = direktif(line.trim(), "Listen") else {
            continue;
        };
        let spec = rest.trim();
        if spec.is_empty() {
            continue;
        }
        let alamat = spec.rsplit_once(':').map(|(alamat, _)| alamat);
        let loopback = alamat.is_some_and(alamat_loopback);
        if !loopback {
            hasil.push((index + 1, line.trim().to_string()));
        }
    }
    hasil
}

/// Menulis ulang baris `Listen` di berkas include (mis. conf/extra/httpd-ssl.conf)
/// supaya hanya mengikat loopback.
///
/// httpd.conf yang ditambal Larasan hanya mendengarkan 127.0.0.1, tetapi berkas
/// include yang diaktifkan pengguna membawa `Listen 443` sendiri, dan baris itu
/// mengikat SEMUA antarmuka. Larasan adalah server lokal: mengubahnya menjadi
/// 127.0.0.1 mempertahankan fungsinya (SSL tetap dilayani di localhost) tanpa
/// membuka port ke jaringan. Mengembalikan `Some(isi_baru)` kalau ada yang
/// berubah, `None` kalau tidak ada yang perlu diubah.
pub fn loopback_kan_listen(text: &str) -> Option<String> {
    let mut berubah = false;
    let mut baris_baru: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        // Direktif Apache tidak peka huruf besar-kecil: "listen 443" sama
        // sahnya dengan "Listen 443", dan dulu baris huruf kecil lolos dari
        // penulisan ulang lalu mengikat semua antarmuka.
        if let Some(rest) = direktif(trimmed, "Listen") {
            let spec = rest.trim();
            let alamat = spec.rsplit_once(':').map(|(alamat, _)| alamat);
            let perlu = match alamat {
                // "Listen 443" tanpa alamat mengikat semua antarmuka.
                None => true,
                Some(alamat) => !alamat_loopback(alamat),
            };
            if perlu && !spec.is_empty() {
                let port = match spec.rsplit_once(':') {
                    Some((_, port)) => port.to_string(),
                    None => spec.to_string(),
                };
                let indent = &line[..line.len() - line.trim_start().len()];
                baris_baru.push(format!("{indent}Listen 127.0.0.1:{port}"));
                berubah = true;
                continue;
            }
        }
        baris_baru.push(line.to_string());
    }
    if !berubah {
        return None;
    }
    let mut hasil = baris_baru.join("\n");
    hasil.push('\n');
    Some(hasil)
}

/// Daftar modul yang diminta sebuah httpd.conf tetapi berkasnya tidak ada di
/// folder Apache itu. Dipakai untuk memutuskan konfigurasi perlu ditulis ulang
/// dan untuk melaporkan isi paket yang tidak lengkap.
pub fn modul_yang_hilang(text: &str, server_root: &Path) -> Vec<String> {
    let mut hilang: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("LoadModule ") else {
            continue;
        };
        let mut bagian = rest.split_whitespace();
        let (Some(nama), Some(path)) = (bagian.next(), bagian.next()) else {
            continue;
        };
        if !modul_ada(path, server_root) {
            hilang.push(format!("{nama} ({path})"));
        }
    }
    hilang
}

pub fn patch_httpd_conf(
    text: &str,
    settings: &Settings,
    layout: &Layout,
    server_root: &Path,
) -> String {
    let folder_modul = server_root.to_path_buf();
    let server_root = layout.config_path(server_root);
    let www = layout.config_path(&layout.www());
    let vhosts = layout.config_path(&layout.vhost_dir().join("apache-*.conf"));
    let logs = layout.config_path(&layout.logs());

    let mut lines: Vec<String> = Vec::new();
    let mut listen_written = false;
    let mut has_include = false;

    for line in text.lines() {
        let trimmed = line.trim();
        // Direktif Apache tidak peka huruf besar-kecil: "listen 80" huruf kecil
        // harus diganti juga, kalau tidak baris loopback disisipkan di atasnya
        // dan Apache tetap mengikat 0.0.0.0:80.
        if direktif(trimmed, "Listen").is_some() {
            if !listen_written {
                // t8: sebabnya ditulis di berkas, bukan hanya di kode.
                if !text.contains(KOMENTAR_LOOPBACK) {
                    lines.push(KOMENTAR_LOOPBACK.to_string());
                }
                lines.push(format!("Listen 127.0.0.1:{}", settings.http_port));
                // B-11: tanpa Listen di port HTTPS, blok <VirtualHost *:443>
                // tidak pernah dilayani dan SSL mustahil walau sertifikat ada.
                lines.push(format!("Listen 127.0.0.1:{}", settings.https_port));
                listen_written = true;
            }
            continue;
        }
        // Paket Apache Lounge memakai `Define SRVROOT "C:/Apache24"` lalu
        // `ServerRoot "${SRVROOT}"`. Keduanya harus menunjuk folder versi
        // Apache, kalau tidak path relatif di bawah ini menunjuk tempat lain.
        if trimmed.starts_with("Define SRVROOT") {
            lines.push(format!("Define SRVROOT \"{server_root}\""));
            continue;
        }
        if trimmed.starts_with("ServerRoot ") {
            lines.push(format!("ServerRoot \"{server_root}\""));
            continue;
        }
        // Blok <Directory> bawaan menunjuk htdocs milik Apache. DocumentRoot
        // diarahkan ke www, jadi blok aksesnya ikut diarahkan ke sana.
        if trimmed.starts_with("<Directory") && trimmed.contains("${SRVROOT}/htdocs") {
            lines.push(format!("<Directory \"{www}\">"));
            continue;
        }
        if trimmed.starts_with("DocumentRoot ") {
            lines.push(format!("DocumentRoot \"{www}\""));
            continue;
        }
        if trimmed.starts_with("ErrorLog ") {
            lines.push(format!("ErrorLog \"{logs}/apache-error.log\""));
            continue;
        }
        if trimmed.starts_with("Include") && trimmed.contains("apache-*.conf") {
            has_include = true;
        }
        // Baris komentar di httpd.conf Apache Lounge ditulis "# LoadModule ..."
        // (spasi sesudah tanda pagar). Pola lama menulis "#LoadModule" tanpa
        // spasi, jadi tidak pernah cocok: mod_rewrite, mod_proxy,
        // mod_proxy_fcgi, mod_ssl, dan mod_socache_shmcb tidak pernah
        // dinyalakan, dan direktif vhost yang membutuhkannya gagal.
        let uncomment = [
            "LoadModule rewrite_module",
            "LoadModule proxy_module",
            "LoadModule proxy_fcgi_module",
            "LoadModule headers_module",
            // B-11: mod_ssl dibutuhkan setiap blok <VirtualHost *:443>.
            "LoadModule ssl_module",
            "LoadModule socache_shmcb_module",
        ];
        let mut handled = false;
        if let Some(sisa) = trimmed.strip_prefix('#') {
            let aktif = sisa.trim_start();
            if uncomment.iter().any(|pattern| aktif.starts_with(pattern)) {
                lines.push(baris_loadmodule(aktif, &folder_modul));
                handled = true;
            }
        }
        if handled {
            continue;
        }
        lines.push(baris_loadmodule(line, &folder_modul));
    }

    if !listen_written {
        lines.insert(0, format!("Listen 127.0.0.1:{}", settings.https_port));
        lines.insert(0, format!("Listen 127.0.0.1:{}", settings.http_port));
    }
    if !has_include {
        lines.push(format!("IncludeOptional \"{vhosts}\""));
    }

    let mut joined = lines.join("\n");
    joined.push('\n');
    joined
}

/// Menyesuaikan nginx.conf bawaan paket Nginx.
pub fn patch_nginx_conf(text: &str, settings: &Settings, layout: &Layout) -> String {
    let www = layout.config_path(&layout.www());
    let vhosts = layout.config_path(&layout.vhost_dir().join("nginx-*.conf"));
    let logs = layout.config_path(&layout.logs());

    let mut lines: Vec<String> = Vec::new();
    let mut listen_written = false;
    let mut has_include = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("listen ") && !listen_written {
            lines.push(format!("        listen 127.0.0.1:{};", settings.http_port));
            listen_written = true;
            continue;
        }
        if trimmed.starts_with("root ") && !trimmed.starts_with("root\t") {
            lines.push(format!("        root \"{www}\";"));
            continue;
        }
        if trimmed.starts_with("access_log ") {
            lines.push(format!("    access_log \"{logs}/nginx-access.log\";"));
            continue;
        }
        if trimmed.starts_with("error_log ") {
            lines.push(format!("error_log \"{logs}/nginx-error.log\";"));
            continue;
        }
        if trimmed.starts_with("include") && trimmed.contains("nginx-*.conf") {
            has_include = true;
        }
        lines.push(line.to_string());
    }

    if !has_include {
        if let Some(last_close) = lines.iter().rposition(|l| l.trim() == "}") {
            lines.insert(last_close, format!("    include \"{vhosts}\";"));
        } else {
            lines.push(format!("include \"{vhosts}\";"));
        }
    }

    let mut joined = lines.join("\n");
    joined.push('\n');
    joined
}

/// Menulis berkas hanya kalau isinya berubah. Dipakai untuk vhost: hasil
/// "berubah" menentukan apakah web server perlu dimuat ulang, dan memuat ulang
/// Apache berarti menghentikan lalu menyalakannya lagi.
/// Sama seperti write_if_changed, tetapi mengembalikan jalur salinan cadangan
/// kalau berkas yang ditimpa berisi suntingan pengguna.
///
/// Suntingan pengguna pada vhost buatan Larasan dulu hilang tanpa jejak. Sekarang
/// isi lama disalin ke `<data>/vhost-backup/<tanggal-jam>/<nama>` sebelum ditimpa, dan jalurnya
/// dilaporkan supaya pengguna bisa mengambil kembali suntingannya.
/// Mengembalikan berkas vhost ke isi sebelum sinkronisasi ini.
///
/// Berkas yang tadinya tidak ada dihapus lagi, berkas yang tadinya ada ditulis
/// kembali apa adanya. Kegagalan saat memulihkan tidak dilaporkan terpisah
/// supaya galat aslinya tidak tertutupi: yang masih bisa dipulihkan, dipulihkan.
fn pulihkan_vhost(daftar: &[(PathBuf, Option<Vec<u8>>)]) {
    for (path, lama) in daftar.iter().rev() {
        match lama {
            Some(isi) => {
                let _ = crate::paths::write_atomic(path, isi);
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Folder cadangan vhost untuk satu cap waktu: `<data>/vhost-backup/<tanggal>/`.
pub fn folder_cadangan(data: &std::path::Path, tanggal: &str) -> PathBuf {
    data.join("vhost-backup").join(tanggal)
}

/// Menulis satu cadangan. Gagal berarti pemanggil tidak mencatat cadangan, dan
/// berkas aslinya tidak disentuh.
fn tulis_cadangan(tujuan: &std::path::Path, isi: &[u8]) -> std::io::Result<()> {
    if let Some(induk) = tujuan.parent() {
        std::fs::create_dir_all(induk)?;
    }
    std::fs::write(tujuan, isi)
}

/// Apakah cadangan lama di folder vhost boleh dihapus sesudah disalin.
///
/// Hanya kalau salinannya benar-benar ada dan ukurannya sama. Ragu berarti
/// berkas lama dibiarkan: kehilangan vhost pengguna jauh lebih mahal daripada
/// satu berkas sisa.
pub fn cadangan_lama_boleh_dihapus(ukuran_lama: u64, ukuran_salinan: Option<u64>) -> bool {
    matches!(ukuran_salinan, Some(ukuran) if ukuran == ukuran_lama)
}

/// Apakah bagian cap waktu pada nama cadangan lama boleh dipakai sebagai nama
/// folder: hanya angka dan tanda hubung, dengan panjang yang wajar.
pub fn cap_waktu_cadangan_sah(tanggal: &str) -> bool {
    if tanggal.len() < 8 || tanggal.len() > 20 {
        return false;
    }
    tanggal
        .chars()
        .all(|huruf| huruf.is_ascii_digit() || huruf == '-')
}

/// Memindahkan cadangan `*.bak-<tanggal>` yang masih tertinggal di folder vhost
/// ke folder data.
///
/// Versi lama menulis cadangan di sebelah berkasnya, di dalam folder yang ikut
/// terhapus saat pencopotan. Sekali jalan, berkas lama disalin lalu dihapus
/// hanya kalau salinannya terbukti ada dan ukurannya sama.
pub fn migrasi_cadangan(layout: &Layout) -> Vec<String> {
    let mut catatan = Vec::new();
    let dir = layout.vhost_dir();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return catatan,
    };
    for entry in entries.flatten() {
        let nama = entry.file_name().to_string_lossy().to_string();
        let Some((asli, tanggal)) = nama.split_once(".bak-") else {
            continue;
        };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        // Cap waktu dipakai sebagai NAMA FOLDER, jadi hanya angka dan tanda
        // hubung yang diterima. Tanpa ini nama seperti "x.bak-.." menulis ke
        // data/vhost-backup/../x, yaitu di luar folder cadangan.
        if !cap_waktu_cadangan_sah(tanggal) {
            catatan.push(format!(
                "an old vhost backup was left in place because its timestamp is not a date: {}",
                path.display()
            ));
            continue;
        }
        if asli.is_empty() || asli == "." || asli == ".." {
            catatan.push(format!(
                "an old vhost backup was left in place because its name has no file name before the timestamp: {}",
                path.display()
            ));
            continue;
        }
        let tujuan = folder_cadangan(&layout.data(), tanggal).join(asli);
        // Berkas yang tidak bisa dibaca diperlakukan seperti galat tulis: tidak
        // ada salinan yang ditulis. Dulu galat baca menjadi isi kosong, jadi
        // salinan 0 byte tertinggal dan catatannya menyalahkan ukuran.
        let isi = match std::fs::read(&path) {
            Ok(isi) => isi,
            Err(err) => {
                catatan.push(format!(
                    "an old vhost backup could not be read and was left in place ({err}): {}",
                    path.display()
                ));
                continue;
            }
        };
        if tulis_cadangan(&tujuan, &isi).is_err() {
            catatan.push(format!(
                "an old vhost backup could not be copied and was left in place: {}",
                path.display()
            ));
            continue;
        }
        let ukuran_lama = match std::fs::metadata(&path) {
            Ok(meta) => Some(meta.len()),
            Err(err) => {
                // Tanpa ukuran asli, "salinannya sama" tidak bisa dibuktikan,
                // jadi berkas lama tidak dihapus.
                catatan.push(format!(
                    "an old vhost backup was copied but left in place because its size could not be read ({err}): {}",
                    path.display()
                ));
                continue;
            }
        };
        let ukuran_salinan = std::fs::metadata(&tujuan).map(|m| m.len()).ok();
        if !cadangan_lama_boleh_dihapus(ukuran_lama.unwrap_or(0), ukuran_salinan) {
            catatan.push(format!(
                "an old vhost backup was copied but left in place because its size could not be confirmed: {}",
                path.display()
            ));
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            catatan.push(format!(
                "an old vhost backup was moved to {}",
                tujuan.display()
            ));
        }
    }
    catatan
}

fn write_if_changed_dengan_cadangan(
    path: &std::path::Path,
    content: &str,
    data: &std::path::Path,
) -> Result<(bool, Option<PathBuf>)> {
    let mut cadangan = None;
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok((false, None));
        }
        if existing.starts_with(PENANDA_LARASAN) {
            let nama = path
                .file_name()
                .map(|nama| nama.to_string_lossy().to_string())
                .unwrap_or_else(|| "vhost".to_string());
            // Cadangan disimpan di folder data, BUKAN di sebelah berkasnya.
            // Folder vhost ikut terhapus saat pencopotan dan saat pemasangan
            // ulang, sedangkan folder data tidak; cadangan yang tidak bisa
            // ditemukan pengguna sama saja dengan tidak ada.
            let tujuan = folder_cadangan(data, &crate::state::timestamp_nama_berkas()).join(nama);
            if tulis_cadangan(&tujuan, existing.as_bytes()).is_ok() {
                cadangan = Some(tujuan);
            }
        }
    }
    // Berkas vhost dibaca Apache saat restart, jadi tidak boleh pernah
    // terlihat setengah tertulis.
    crate::paths::write_atomic(path, content.as_bytes())?;
    Ok((true, cadangan))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site_uji(name: &str) -> Site {
        Site {
            name: name.to_string(),
            root: std::path::PathBuf::from("C:/larasan/www").join(name),
            docroot: None,
            php: true,
            tls: false,
            paused: false,
            php_version: None,
            php_port: None,
        }
    }

    fn layout_for(dir: &Path) -> Layout {
        Layout::new(dir)
    }

    /// Sertifikat uji yang benar-benar terbaca `ssl::cert_aktif`: isi DER yang
    /// sama di berkas sertifikat dan kuncinya.
    fn pasang_sertifikat(layout: &Layout, nama: &str) {
        std::fs::create_dir_all(layout.cert_dir()).expect("folder sertifikat");
        let badan = "BwcH".repeat(32);
        std::fs::write(
            layout.cert_dir().join(format!("{nama}.pem")),
            format!("-----BEGIN CERTIFICATE-----\n{badan}\n-----END CERTIFICATE-----\n"),
        )
        .expect("cert");
        std::fs::write(
            layout.cert_dir().join(format!("{nama}-key.pem")),
            format!("-----BEGIN PRIVATE KEY-----\n{badan}\n-----END PRIVATE KEY-----\n"),
        )
        .expect("key");
    }

    /// Berkas berawalan titik tidak boleh disajikan, di kedua web server dan
    /// di kedua blok (HTTP dan HTTPS).
    ///
    /// Folder situs berisi .env dengan kata sandi database dan .git dengan
    /// seluruh riwayat. Dulu catatan situs juga ada di sana. Aturan ini lapis
    /// kedua; lapis pertama adalah tidak menyimpan berkas sensitif di folder
    /// situs.
    #[test]
    fn berkas_berawalan_titik_ditolak_di_semua_vhost() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        pasang_sertifikat(&layout, "blog");
        for (nama, teks) in [
            ("apache", apache_vhost(&site, &settings, &layout)),
            ("nginx", nginx_server(&site, &settings, &layout)),
        ] {
            // Setiap blok (HTTP dan HTTPS) harus menolak. Hitungannya diperiksa
            // supaya blok kedua tidak lolos hanya karena blok pertama benar.
            let tolak =
                teks.matches("Require all denied").count() + teks.matches("deny all").count();
            assert_eq!(
                tolak, 2,
                "vhost {nama} harus menolak berkas bertitik di blok HTTP dan HTTPS:\n{teks}"
            );
            // Apache memakai dua blok (tolak, lalu buka .well-known lagi),
            // nginx memakai satu pola dengan lookahead. Keduanya sah.
            assert!(
                teks.contains("<FilesMatch \"^\\\\.\">") || teks.contains("/\\.(?!well-known)"),
                "vhost {nama} harus menolak berkas berawalan titik:\n{teks}"
            );
            // .well-known dikecualikan di KEDUA web server: folder itu dipakai
            // penerbitan sertifikat, dan aturan yang menolaknya membuat
            // sertifikat situs Apache tidak bisa diperbarui.
            assert_eq!(
                teks.matches("well-known").count(),
                2,
                "vhost {nama} harus mengecualikan .well-known di blok HTTP dan HTTPS:\n{teks}"
            );
        }
    }

    /// Regresi: Apache sempat menolak SEMUA berkas berawalan titik, termasuk
    /// .well-known, padahal komentar di sini menyebut pengecualiannya ada.
    /// Uji ini merah kalau pengecualian itu hilang lagi.
    #[test]
    fn apache_mengecualikan_well_known() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        pasang_sertifikat(&layout, "blog");
        let teks = apache_vhost(&site, &settings, &layout);
        // Dua blok per blok vhost (HTTP dan HTTPS): tolak semua berkas
        // bertitik, lalu buka lagi .well-known. Tidak ada lookahead: pola itu
        // tidak boleh bergantung pada mesin regex httpd.
        assert_eq!(
            teks.matches("<FilesMatch \"^\\\\.\">").count(),
            2,
            "Apache harus menolak berkas bertitik di blok HTTP dan HTTPS:\n{teks}"
        );
        assert_eq!(
            teks.matches("<FilesMatch \"^\\\\.well-known\">").count(),
            2,
            "Apache harus membuka .well-known lagi di blok HTTP dan HTTPS:\n{teks}"
        );
        assert!(
            !teks.contains("(?!"),
            "pola Apache tidak boleh memakai lookahead:\n{teks}"
        );
    }

    /// Tidak ada blok yang boleh memasang HSTS.
    ///
    /// Keputusan pemilik 2026-12-20: HSTS setahun pada domain .test bisa
    /// mengunci pengguna dari http:// setelah sertifikat situs dihapus, dan
    /// HSTS yang dikirim lewat HTTP memang diabaikan peramban. Jadi header itu
    /// tidak ditulis di blok mana pun, termasuk blok HTTPS.
    #[test]
    fn tidak_ada_blok_yang_memasang_hsts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        pasang_sertifikat(&layout, "blog");
        for (nama, teks) in [
            ("apache", apache_vhost(&site, &settings, &layout)),
            ("nginx", nginx_server(&site, &settings, &layout)),
        ] {
            assert!(
                !teks.contains("Strict-Transport-Security"),
                "{nama} tidak boleh memasang HSTS: {teks}"
            );
        }
    }

    /// Blok HTTPS nginx harus membawa header keamanan dan log situs yang sama
    /// dengan blok HTTP. Tanpa itu situs yang dibuka lewat HTTPS tidak punya
    /// nosniff, dan permintaan HTTPS-nya tidak tercatat di log situs.
    #[test]
    fn nginx_https_membawa_header_dan_log_seperti_http() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        pasang_sertifikat(&layout, "blog");
        let teks = nginx_server(&site, &settings, &layout);
        assert!(
            teks.contains("ssl_certificate"),
            "prasyarat: blok HTTPS ada: {teks}"
        );
        assert_eq!(
            teks.matches("X-Content-Type-Options").count(),
            2,
            "header nosniff harus ada di blok HTTP dan HTTPS: {teks}"
        );
        assert_eq!(
            teks.matches("-access.log").count(),
            2,
            "access_log situs harus ada di kedua blok: {teks}"
        );
        assert_eq!(
            teks.matches("-error.log").count(),
            2,
            "error_log situs harus ada di kedua blok: {teks}"
        );
        assert_eq!(
            teks.matches("server_name blog.test www.blog.test;").count(),
            2,
            "alias www harus ada di blok HTTP dan HTTPS: {teks}"
        );
    }

    /// Virtual host HTTPS Apache harus memakai aturan folder, DirectoryIndex,
    /// header, dan log yang sama dengan blok HTTP-nya.
    ///
    /// Tanpa `<Directory>` di blok HTTPS, berkas httpd.conf bawaan
    /// (`AllowOverride None`) yang berlaku: .htaccess diabaikan, jadi tautan
    /// permanen WordPress/Laravel mati hanya pada situs HTTPS. Tanpa
    /// DirectoryIndex, alamat "/" menampilkan daftar berkas alih-alih
    /// index.php.
    #[test]
    fn apache_https_membawa_aturan_folder_dan_index_seperti_http() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        pasang_sertifikat(&layout, "blog");
        let teks = apache_vhost(&site, &settings, &layout);
        assert!(
            teks.contains("SSLEngine on"),
            "prasyarat: vhost HTTPS ada: {teks}"
        );
        assert_eq!(
            teks.matches("AllowOverride All").count(),
            2,
            "blok Directory harus ada di kedua vhost: {teks}"
        );
        assert_eq!(
            teks.matches("DirectoryIndex").count(),
            2,
            "DirectoryIndex harus ada di kedua vhost: {teks}"
        );
        assert_eq!(
            teks.matches("X-Content-Type-Options").count(),
            2,
            "header nosniff harus ada di kedua vhost: {teks}"
        );
        assert_eq!(
            teks.matches("ServerAlias www.").count(),
            2,
            "alias www harus ada di kedua vhost: {teks}"
        );
        assert_eq!(
            teks.matches("-error.log").count(),
            2,
            "ErrorLog situs harus ada di kedua vhost: {teks}"
        );
        assert_eq!(
            teks.matches("-access.log").count(),
            2,
            "CustomLog situs harus ada di kedua vhost: {teks}"
        );
    }

    /// Berkas vhost situs yang dijeda tetap ditulis dengan penanda Larasan.
    ///
    /// Penanda itu yang membuat berkasnya dikenali sebagai milik Larasan, jadi
    /// tanpa penanda berkas vhost situs yang dihapus tidak pernah dibersihkan
    /// dan menumpuk di folder vhost selamanya.
    #[test]
    fn vhost_situs_dijeda_berpenanda_dan_ikut_dibersihkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = site_uji("toko");
        site.paused = true;
        write_vhosts(&[site], &settings, &layout).expect("tulis vhost");
        let apache = layout.vhost_dir().join("apache-toko.conf");
        let nginx = layout.vhost_dir().join("nginx-toko.conf");
        for path in [&apache, &nginx] {
            let isi = std::fs::read_to_string(path).expect("vhost situs dijeda");
            assert!(
                isi.starts_with(PENANDA_LARASAN),
                "berkas vhost situs dijeda harus berpenanda Larasan: {isi}"
            );
        }
        let (_, changed, _) = write_vhosts(&[], &settings, &layout).expect("sinkronisasi");
        assert!(
            changed,
            "menghapus situs harus dilaporkan sebagai perubahan"
        );
        assert!(
            !apache.exists(),
            "vhost Apache situs yang dihapus harus hilang"
        );
        assert!(
            !nginx.exists(),
            "vhost nginx situs yang dihapus harus hilang"
        );
    }

    #[test]
    fn nama_proyek_divalidasi() {
        assert_eq!(validate_name("Blog").expect("valid"), "blog");
        assert!(validate_name("toko-online").is_ok());
        assert!(validate_name("toko online").is_err());
        assert!(validate_name("").is_err());
        assert!(validate_name("-awal").is_err());
    }

    /// B-19: situs yang meminta HTTPS tetapi sertifikatnya hilang tidak boleh
    /// tetap menghasilkan vhost HTTPS. Dulu web server menolak menyala sama
    /// sekali karena berkas sertifikat yang dirujuk tidak ada, dan SEMUA situs
    /// ikut mati. Uji ini merah kalau syarat has_cert dicabut.
    #[test]
    fn situs_tls_tanpa_sertifikat_turun_ke_http() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = crate::paths::Layout::with_home(
            dir.path(),
            dir.path().join("home"),
            dir.path().join("home/www"),
        );
        let settings = Settings::default();
        let mut site = site_uji("blog");
        site.tls = true;
        assert!(
            !crate::ssl::has_cert(&layout, "blog"),
            "prasyarat: sertifikat belum ada"
        );
        let apache = apache_vhost(&site, &settings, &layout);
        assert!(
            !apache.contains("SSLEngine on"),
            "tanpa sertifikat tidak boleh ada vhost HTTPS: {apache}"
        );
        assert!(!apache.contains("SSLCertificateFile"), "{apache}");
        let nginx = nginx_server(&site, &settings, &layout);
        assert!(
            !nginx.contains("ssl_certificate"),
            "tanpa sertifikat tidak boleh ada server block HTTPS: {nginx}"
        );

        // Dengan sertifikat yang benar-benar ada, vhost HTTPS kembali dibuat.
        std::fs::create_dir_all(layout.cert_dir()).expect("folder sertifikat");
        // Isi DER yang sama di kedua berkas: pasangan cocok, dan has_cert
        // menerimanya seperti sertifikat mkcert yang sah.
        let badan = "BwcH".repeat(32);
        std::fs::write(
            layout.cert_dir().join("blog.pem"),
            format!("-----BEGIN CERTIFICATE-----\n{badan}\n-----END CERTIFICATE-----\n"),
        )
        .expect("cert");
        std::fs::write(
            layout.cert_dir().join("blog-key.pem"),
            format!("-----BEGIN PRIVATE KEY-----\n{badan}\n-----END PRIVATE KEY-----\n"),
        )
        .expect("key");
        assert!(
            crate::ssl::has_cert(&layout, "blog"),
            "sertifikat uji harus terbaca"
        );
        let apache = apache_vhost(&site, &settings, &layout);
        assert!(apache.contains("SSLEngine on"), "{apache}");
    }

    /// B-24: berkas vhost buatan pengguna tidak dihapus oleh sinkronisasi.
    /// Uji ini merah kalau syarat penanda dicabut.
    /// Sinkronisasi apache+nginx satu langkah: kalau berkas kedua gagal
    /// ditulis, berkas pertama yang sudah ditimpa dikembalikan.
    #[test]
    fn sinkronisasi_gagal_mengembalikan_berkas_yang_sudah_ditulis() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let apache = vdir.join("apache-a.conf");
        let lama = format!("{PENANDA_LARASAN}\n# vhost apache lama\n");
        std::fs::write(&apache, &lama).expect("tulis vhost apache lama");
        // Nama berkas nginx dibuat sebagai FOLDER, jadi penulisannya pasti
        // gagal. Urutan BTreeMap menulis apache lebih dulu, jadi apache sudah
        // tertimpa saat nginx gagal.
        std::fs::create_dir_all(vdir.join("nginx-a.conf")).expect("folder nginx");

        let hasil = write_vhosts(&[site_uji("a")], &Settings::default(), &layout);
        assert!(hasil.is_err(), "sinkronisasi harus gagal, bukan diam-diam");
        assert_eq!(
            std::fs::read_to_string(&apache).expect("baca apache"),
            lama,
            "apache harus dikembalikan ke isi sebelum sinkronisasi"
        );
    }

    /// Cadangan vhost pindah ke folder data, bukan ke sebelah berkasnya.
    #[test]
    fn cadangan_vhost_ditulis_ke_folder_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let path = vdir.join("apache-a.conf");
        let lama = format!("{PENANDA_LARASAN}\n# suntingan pengguna\n");
        std::fs::write(&path, &lama).expect("tulis vhost lama");

        let (_, _, cadangan) =
            write_vhosts(&[site_uji("a")], &Settings::default(), &layout).expect("sinkronisasi");
        assert_eq!(cadangan.len(), 1, "satu vhost berubah, satu cadangan");
        let salinan = &cadangan[0];
        assert!(
            salinan.starts_with(layout.data().join("vhost-backup")),
            "cadangan harus di folder data, bukan di folder vhost: {}",
            salinan.display()
        );
        assert!(
            !salinan.starts_with(&vdir),
            "cadangan tidak boleh di folder vhost"
        );
        assert_eq!(
            std::fs::read_to_string(salinan).expect("baca cadangan"),
            lama,
            "isi cadangan harus isi lama apa adanya"
        );
    }

    /// Nama berkas dipakai sebagai nama folder cadangan. Cap waktu yang bukan
    /// tanggal tidak boleh menulis di luar folder cadangan: "x.bak-.." dulu
    /// menghasilkan data/vhost-backup/../x.
    #[test]
    fn migrasi_cadangan_menolak_cap_waktu_yang_bukan_tanggal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let lama = vdir.join("x.bak-..");
        std::fs::write(&lama, "isi lama\n").expect("tulis");

        let catatan = migrasi_cadangan(&layout);
        assert!(
            !layout.data().join("x").exists(),
            "tidak boleh ada berkas di luar folder cadangan"
        );
        assert!(lama.exists(), "berkas lama harus dibiarkan");
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("timestamp is not a date")),
            "catatan harus menyebut cap waktunya bukan tanggal: {catatan:?}"
        );
        assert!(!cap_waktu_cadangan_sah(".."), "\"..\" bukan tanggal");
        assert!(
            !cap_waktu_cadangan_sah("2026/01/01"),
            "garis miring bukan tanggal"
        );
        assert!(cap_waktu_cadangan_sah("20260101-101500"));
    }

    /// Berkas lama yang tidak bisa dibaca tidak boleh menghasilkan salinan 0
    /// byte dengan catatan yang menyalahkan ukuran.
    #[cfg(unix)]
    #[test]
    fn migrasi_cadangan_tidak_menulis_salinan_kosong_saat_berkas_tidak_terbaca() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let lama = vdir.join("apache-b.test.conf.bak-20260101-101500");
        std::fs::write(&lama, "isi lama\n").expect("tulis");
        std::fs::set_permissions(&lama, std::fs::Permissions::from_mode(0o000)).expect("chmod");

        let catatan = migrasi_cadangan(&layout);
        std::fs::set_permissions(&lama, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let salinan = layout
            .data()
            .join("vhost-backup")
            .join("20260101-101500")
            .join("apache-b.test.conf");
        assert!(
            !salinan.exists(),
            "tidak boleh ada salinan untuk berkas yang tidak terbaca"
        );
        assert!(lama.exists(), "berkas lama harus dibiarkan");
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("could not be read")),
            "catatan harus menyebut berkasnya tidak terbaca: {catatan:?}"
        );
        assert!(
            !catatan
                .iter()
                .any(|baris| baris.contains("size could not be confirmed")),
            "catatan tidak boleh menyalahkan ukuran: {catatan:?}"
        );
    }

    /// Migrasi sekali jalan: cadangan lama di folder vhost pindah ke folder
    /// data, isinya identik, dan berkas lama hilang hanya setelah salinannya
    /// terbukti ada.
    #[test]
    fn cadangan_lama_dipindah_ke_folder_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let isi = format!("{PENANDA_LARASAN}\n# vhost lama\n");
        let lama = vdir.join("apache-a.test.conf.bak-20260101-101500");
        std::fs::write(&lama, &isi).expect("tulis cadangan lama");

        let catatan = migrasi_cadangan(&layout);
        assert_eq!(catatan.len(), 1, "satu cadangan dipindah: {catatan:?}");
        let baru = layout
            .data()
            .join("vhost-backup")
            .join("20260101-101500")
            .join("apache-a.test.conf");
        assert_eq!(
            std::fs::read_to_string(&baru).expect("baca cadangan baru"),
            isi,
            "isi harus identik"
        );
        assert!(
            !lama.exists(),
            "berkas lama harus hilang setelah salinannya ada"
        );
    }

    /// Kalau salinan gagal, tidak ada yang dihapus dan pengguna diberi tahu.
    #[test]
    fn cadangan_lama_tidak_dihapus_kalau_salinan_gagal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let vdir = layout.vhost_dir();
        std::fs::create_dir_all(&vdir).expect("folder vhost");
        let isi = format!("{PENANDA_LARASAN}\n# vhost lama\n");
        let lama = vdir.join("apache-a.test.conf.bak-20260101-101500");
        std::fs::write(&lama, &isi).expect("tulis cadangan lama");
        // Tujuan dibuat sebagai FOLDER, jadi penulisan salinan pasti gagal.
        std::fs::create_dir_all(
            layout
                .data()
                .join("vhost-backup")
                .join("20260101-101500")
                .join("apache-a.test.conf"),
        )
        .expect("folder tujuan");

        let catatan = migrasi_cadangan(&layout);
        assert!(
            lama.exists(),
            "cadangan lama tidak boleh hilang kalau salinannya gagal"
        );
        assert_eq!(
            std::fs::read_to_string(&lama).expect("baca cadangan lama"),
            isi
        );
        assert!(
            catatan.iter().any(|baris| baris.contains("left in place")),
            "pengguna harus diberi tahu berkasnya dibiarkan: {catatan:?}"
        );
    }

    #[test]
    fn cadangan_lama_hanya_boleh_dihapus_kalau_ukurannya_sama() {
        assert!(cadangan_lama_boleh_dihapus(10, Some(10)));
        assert!(!cadangan_lama_boleh_dihapus(10, Some(9)));
        assert!(!cadangan_lama_boleh_dihapus(10, None));
    }

    #[test]
    fn vhost_buatan_pengguna_tidak_dihapus_sinkronisasi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = crate::paths::Layout::with_home(
            dir.path(),
            dir.path().join("home"),
            dir.path().join("home/www"),
        );
        let settings = Settings::default();
        std::fs::create_dir_all(layout.vhost_dir()).expect("folder");
        let milik_pengguna = layout.vhost_dir().join("apache-toko-sendiri.conf");
        let isi = "# vhost buatan saya sendiri\n<VirtualHost *:80>\n  ServerName toko.local\n</VirtualHost>\n";
        std::fs::write(&milik_pengguna, isi).expect("tulis");
        // Berkas Larasan untuk situs yang sudah tidak ada tetap dibersihkan.
        let sisa = layout.vhost_dir().join("apache-situs-lama.conf");
        std::fs::write(
            &sisa,
            format!(
                "{PENANDA_LARASAN}, jangan diedit manual\n<VirtualHost *:80>\n</VirtualHost>\n"
            ),
        )
        .expect("tulis sisa");

        let _ = write_vhosts(&[site_uji("blog")], &settings, &layout);

        assert!(milik_pengguna.is_file(), "vhost pengguna terhapus");
        assert_eq!(
            std::fs::read_to_string(&milik_pengguna).expect("baca"),
            isi,
            "isi vhost pengguna berubah"
        );
        assert!(
            !sisa.exists(),
            "vhost buatan Larasan yang situsnya hilang harus dibersihkan"
        );
    }

    #[test]
    fn apache_vhost_berisi_document_root_dan_php() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let site = Site::new("blog", dir.path().join("www").join("blog"));
        let conf = apache_vhost(&site, &settings, &layout);

        assert!(conf.contains("ServerName blog.test"));
        assert!(conf.contains("DocumentRoot"));
        assert!(conf.contains("proxy:fcgi://127.0.0.1:9000"));
        assert!(conf.contains("AllowOverride All"));
    }

    #[test]
    fn situs_php_dikenali_tanpa_index_di_akar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let www = dir.path();
        std::fs::create_dir_all(www.join("laravel/public")).expect("mkdir");
        std::fs::write(www.join("laravel/artisan"), b"").expect("tulis");
        std::fs::write(www.join("laravel/public/index.php"), b"").expect("tulis");
        assert!(site_uses_php(&www.join("laravel")));

        std::fs::create_dir_all(www.join("polos")).expect("mkdir");
        std::fs::write(www.join("polos/halaman.php"), b"").expect("tulis");
        assert!(site_uses_php(&www.join("polos")));

        std::fs::create_dir_all(www.join("statis")).expect("mkdir");
        std::fs::write(www.join("statis/index.html"), b"").expect("tulis");
        assert!(!site_uses_php(&www.join("statis")));
    }

    #[test]
    fn url_situs_memuat_port_non_standar() {
        assert_eq!(
            site_url_with_port("blog", "test", false, 80),
            "http://blog.test"
        );
        assert_eq!(
            site_url_with_port("blog", "test", false, 8080),
            "http://blog.test:8080"
        );
        assert_eq!(
            site_url_with_port("blog", "test", true, 8443),
            "https://blog.test:8443"
        );
        assert_eq!(
            site_url_with_port("blog", "test", true, 443),
            "https://blog.test"
        );
    }

    #[test]
    fn apache_vhost_tanpa_directory_listing_dan_dengan_header_keamanan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let site = Site::new("blog", dir.path().join("www").join("blog"));
        let conf = apache_vhost(&site, &settings, &layout);
        assert!(
            !conf.contains("Indexes"),
            "directory listing tidak boleh aktif secara bawaan"
        );
        assert!(conf.contains("Options FollowSymLinks"));
        assert!(conf.contains("X-Content-Type-Options"));
    }

    /// Penjaga skrip php harus if (!-f ...), bukan try_files.
    ///
    /// Diukur di nginx 1.18: try_files di dalam location php menulis ulang
    /// $uri menjadi nama skrip dan mengosongkan $fastcgi_path_info, sehingga
    /// /index.php/artikel/1 sampai ke PHP dengan PATH_INFO kosong. Dengan
    /// if (!-f ...) PATH_INFO berisi /artikel/1 dan berkas .php yang tidak ada
    /// tetap dijawab 404 oleh nginx.
    #[test]
    fn nginx_php_memakai_path_info_dan_penjaga_berkas() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let site = Site::new("blog", dir.path().join("www").join("blog"));
        let conf = nginx_server(&site, &settings, &layout);
        assert!(
            conf.contains("location ~ \\.php(/|$) {"),
            "location php harus cocok juga untuk /index.php/jalur: {conf}"
        );
        assert!(
            conf.contains("if (!-f $document_root$fastcgi_script_name) { return 404; }"),
            "penjaga berkas skrip harus ada: {conf}"
        );
        assert!(
            !conf.contains("try_files $fastcgi_script_name"),
            "try_files di location php mengosongkan PATH_INFO: {conf}"
        );
        assert!(conf.contains("fastcgi_split_path_info"));
        assert!(conf.contains("fastcgi_param PATH_INFO $fastcgi_path_info;"));
    }

    #[test]
    fn nginx_server_berisi_fastcgi_dan_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let site = Site::new("blog", dir.path().join("www").join("blog"));
        let conf = nginx_server(&site, &settings, &layout);

        assert!(conf.contains("server_name blog.test www.blog.test;"));
        assert!(conf.contains("fastcgi_pass 127.0.0.1:9000;"));
        assert!(conf.contains("$document_root$fastcgi_script_name"));
    }

    #[test]
    fn situs_dijeda_tidak_membuat_vhost_aktif() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let mut site = Site::new("blog", dir.path().join("www").join("blog"));
        site.paused = true;
        let conf = apache_vhost(&site, &settings, &layout);
        assert!(!conf.contains("<VirtualHost"));
    }

    #[test]
    fn discover_sites_memindai_folder_www() {
        let dir = tempfile::tempdir().expect("tempdir");
        let www = dir.path().join("www");
        std::fs::create_dir_all(www.join("blog")).expect("mkdir");
        std::fs::create_dir_all(www.join("Toko Besar")).expect("mkdir");
        std::fs::write(www.join("blog").join("index.php"), "<?php echo 1;").expect("tulis");

        let discovery = discover_sites(&www).expect("discover");
        assert_eq!(discovery.sites.len(), 1);
        assert_eq!(discovery.sites[0].name, "blog");
        assert!(discovery.sites[0].php);
        assert_eq!(discovery.skipped, vec!["Toko Besar".to_string()]);
    }

    // Teks UI pernah menyatakan folder tanpa index file dilewati. Yang
    // menentukan hanya nama folder, jadi folder tanpa satu pun berkas index
    // tetap menjadi situs. Tes ini menjaga pernyataan itu tetap benar.
    #[test]
    fn folder_tanpa_index_tetap_jadi_situs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let www = dir.path().join("www");
        std::fs::create_dir_all(www.join("kosong")).expect("mkdir");
        std::fs::write(www.join("kosong").join("catatan.txt"), "bukan index").expect("tulis");
        std::fs::create_dir_all(www.join("hanya-folder")).expect("mkdir");

        let discovery = discover_sites(&www).expect("discover");
        let nama: Vec<&str> = discovery.sites.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            nama,
            vec!["hanya-folder", "kosong"],
            "semua folder bernama sah jadi situs"
        );
        assert!(
            discovery.skipped.is_empty(),
            "tidak ada yang dilewati: {:?}",
            discovery.skipped
        );
        assert!(
            discovery.sites.iter().all(|site| !site.php),
            "tanpa penanda PHP, situsnya bukan situs PHP"
        );
    }

    #[test]
    fn hosts_entries_berisi_domain_dan_www() {
        let settings = Settings::default();
        let sites = vec![Site::new("blog", "/tmp/blog")];
        let entries = hosts_entries(&sites, &settings);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].1, "blog.test");
        assert_eq!(entries[1].1, "www.blog.test");
    }

    #[test]
    fn patch_httpd_mengubah_port_dan_menambah_include() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let sample = "ServerRoot \"C:/Apache24\"\nListen 80\n#LoadModule rewrite_module modules/mod_rewrite.so\nDocumentRoot \"C:/Apache24/htdocs\"\n";
        let patched = patch_httpd_conf(
            sample,
            &settings,
            &layout,
            Path::new("C:/larasan/bin/apache/2.4.72"),
        );

        assert!(patched.contains("Listen 127.0.0.1:80"));
        // Dua baris Listen memang benar (HTTP dan HTTPS), tetapi port yang
        // sama tidak boleh muncul dua kali.
        assert_eq!(
            patched.matches("Listen 127.0.0.1:80\n").count(),
            1,
            "port HTTP tidak boleh ditulis dua kali, isinya: {patched}"
        );
        assert!(patched.contains("LoadModule rewrite_module modules/mod_rewrite.so"));
        assert!(patched.contains("IncludeOptional"));
        assert!(patched.contains("apache-*.conf"));
    }

    // httpd.conf Apache Lounge menulis komentar sebagai "# LoadModule ..."
    // (dengan spasi). Pola lama "#LoadModule" tidak pernah cocok, sehingga
    // mod_rewrite dan mod_ssl tidak pernah menyala di pemasangan sungguhan.
    #[test]
    fn modul_bawaan_apache_lounge_dinyalakan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let sample = "ServerRoot \"C:/Apache24\"\nListen 80\n# LoadModule rewrite_module modules/mod_rewrite.so\n# LoadModule ssl_module modules/mod_ssl.so\n# LoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so\n";
        let patched = patch_httpd_conf(
            sample,
            &settings,
            &layout,
            Path::new("C:/larasan/bin/apache/2.4.72"),
        );
        assert!(
            patched.contains("\nLoadModule rewrite_module modules/mod_rewrite.so"),
            "mod_rewrite harus aktif, isinya: {patched}"
        );
        assert!(
            patched.contains("\nLoadModule ssl_module modules/mod_ssl.so"),
            "mod_ssl harus aktif, isinya: {patched}"
        );
        assert!(
            patched.contains("\nLoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so"),
            "mod_proxy_fcgi harus aktif, isinya: {patched}"
        );
        assert!(!patched.contains("# LoadModule rewrite_module"));
    }

    #[test]
    fn modul_dengan_tanda_kutip_tetap_dikenali() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("modules")).expect("modules");
        std::fs::write(root.join("modules").join("mod_ssl.so"), "stub").expect("modul");
        let layout = layout_for(root);
        let sample = "ServerRoot \"C:/Apache24\"\nListen 80\nLoadModule ssl_module \"modules/mod_ssl.so\"\nLoadModule rewrite_module \"modules/mod_rewrite.so\"\n";
        let patched = patch_httpd_conf(sample, &Settings::default(), &layout, root);
        assert!(
            patched.contains("LoadModule ssl_module \"modules/mod_ssl.so\""),
            "modul yang ada tidak boleh dinonaktifkan hanya karena dikutip, isinya: {patched}"
        );
        assert!(
            patched.contains("#LoadModule rewrite_module"),
            "modul yang benar-benar hilang tetap dinonaktifkan, isinya: {patched}"
        );
    }

    #[test]
    fn loopback_kan_listen_mengubah_baris_yang_mengikat_semua_antarmuka() {
        let sample = "Listen 443\nListen 0.0.0.0:8443\nListen 127.0.0.1:9443\nListen localhost:10443\nSSLEngine on\n";
        let hasil = loopback_kan_listen(sample).expect("ada yang berubah");
        assert!(hasil.contains("Listen 127.0.0.1:443"));
        assert!(hasil.contains("Listen 127.0.0.1:8443"));
        assert!(hasil.contains("Listen 127.0.0.1:9443"));
        // localhost sudah loopback: tidak diubah.
        assert!(hasil.contains("Listen localhost:10443"));
        assert!(hasil.contains("SSLEngine on"));
        assert_eq!(loopback_kan_listen("Listen 127.0.0.1:443\n"), None);
    }

    /// Direktif Apache tidak peka huruf besar-kecil: "listen 443" sama sahnya
    /// dengan "Listen 443", dan dulu baris huruf kecil lolos dari penulisan
    /// ulang lalu mengikat semua antarmuka.
    #[test]
    fn loopback_kan_listen_tidak_peka_huruf_besar_kecil() {
        let sample = "listen 443\nLISTEN 0.0.0.0:8443\nListen 127.0.0.1:9443\n";
        let hasil = loopback_kan_listen(sample).expect("ada yang berubah");
        assert!(
            hasil.contains("Listen 127.0.0.1:443") && hasil.contains("Listen 127.0.0.1:8443"),
            "baris huruf kecil harus diubah, isinya: {hasil}"
        );
        assert_eq!(loopback_kan_listen("listen 127.0.0.1:443\n"), None);
        // IPv6 loopback juga loopback.
        assert_eq!(loopback_kan_listen("Listen [::1]:443\n"), None);
    }

    #[test]
    fn listen_non_loopback_melaporkan_baris_dan_nomornya() {
        let sample = "SSLEngine on\nListen 127.0.0.1:443\nlisten 8443\nListen 0.0.0.0:9443 # semua antarmuka\n";
        let sisa = listen_non_loopback(sample);
        assert_eq!(
            sisa.len(),
            2,
            "hanya dua baris yang mengikat antarmuka lain: {sisa:?}"
        );
        assert_eq!(sisa[0].0, 3);
        assert!(sisa[0].1.contains("8443"));
        assert_eq!(sisa[1].0, 4);
        assert!(listen_non_loopback(
            "Listen 127.0.0.1:443\nListen [::1]:443\nListen localhost:443\n"
        )
        .is_empty());
    }

    #[test]
    fn direktif_hanya_cocok_dengan_nama_yang_utuh() {
        assert!(direktif("Listen 443", "Listen").is_some());
        assert!(direktif("  listen 443", "Listen").is_some());
        assert!(direktif("ListenFoo 443", "Listen").is_none());
        assert!(direktif("#Listen 443", "Listen").is_none());
        assert!(direktif("Listen", "Listen").is_some());
    }

    /// Conf vendor dengan "listen" huruf kecil harus diganti juga: kalau tidak,
    /// baris loopback disisipkan di atasnya dan Apache tetap mengikat 0.0.0.0.
    #[test]
    fn patch_httpd_mengganti_listen_huruf_kecil() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let sample = "ServerRoot \"C:/Apache24\"\nlisten 80\n# komentar\n";
        let patched = patch_httpd_conf(sample, &settings, &layout, dir.path());
        assert!(
            !patched.lines().any(|baris| baris.trim() == "listen 80"),
            "baris listen huruf kecil harus diganti, isinya: {patched}"
        );
        assert!(patched.contains(&format!("Listen 127.0.0.1:{}", settings.http_port)));
    }

    #[test]
    fn patch_nginx_menambah_include_di_dalam_http() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let sample = "events {}\nhttp {\n    server {\n        listen       80;\n        root   html;\n    }\n}\n";
        let patched = patch_nginx_conf(sample, &settings, &layout);

        assert!(patched.contains("include"));
        assert!(patched.contains("nginx-*.conf"));
        let include_pos = patched.find("nginx-*.conf").expect("include ada");
        let last_close = patched.rfind('}').expect("kurung tutup");
        assert!(include_pos < last_close);
    }

    #[test]
    fn sync_kedua_tanpa_perubahan_tidak_menulis_ulang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let settings = Settings::default();
        let sites = vec![site_uji("blog")];

        let (_, pertama, _) = write_vhosts(&sites, &settings, &layout).expect("tulis pertama");
        assert!(pertama, "penulisan pertama harus dianggap berubah");

        let (_, kedua, _) = write_vhosts(&sites, &settings, &layout).expect("tulis kedua");
        assert!(!kedua, "isi sama, jadi tidak ada yang berubah");
    }

    #[test]
    fn situs_yang_dihapus_menandai_berubah_dan_berkasnya_hilang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let settings = Settings::default();

        let (_, awal, _) = write_vhosts(&[site_uji("blog")], &settings, &layout).expect("awal");
        assert!(awal);
        let berkas = layout.vhost_dir().join("apache-blog.conf");
        assert!(berkas.is_file());

        let (_, sesudah, _) = write_vhosts(&[], &settings, &layout).expect("kosong");
        assert!(sesudah, "menghapus situs adalah perubahan");
        assert!(
            !berkas.exists(),
            "berkas vhost situs yang hilang harus dihapus"
        );
    }

    #[test]
    fn httpd_conf_memakai_folder_apache_sebagai_server_root() {
        // Bentuk asli paket Apache Lounge: Define SRVROOT, ServerRoot memakai
        // variabel itu, LoadModule dan Include memakai path relatif.
        let sample = "Define SRVROOT \"C:/Apache24\"\nServerRoot \"${SRVROOT}\"\nListen 80\nDocumentRoot \"${SRVROOT}/htdocs\"\n<Directory \"${SRVROOT}/htdocs\">\n    Require all granted\n</Directory>\nLoadModule headers_module modules/mod_headers.so\nInclude conf/extra/proxy-html.conf\n";
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let apache = layout.component_version_dir("apache", "2.4.72");
        let conf = patch_httpd_conf(sample, &Settings::default(), &layout, &apache);
        let apache_conf = layout.config_path(&apache);
        assert!(
            conf.contains(&format!("Define SRVROOT \"{apache_conf}\"")),
            "Define SRVROOT harus menunjuk folder Apache: {conf}"
        );
        assert!(
            conf.contains(&format!("ServerRoot \"{apache_conf}\"")),
            "ServerRoot harus menunjuk folder Apache: {conf}"
        );
        assert!(
            conf.contains(&format!(
                "DocumentRoot \"{}\"",
                layout.config_path(&layout.www())
            )),
            "DocumentRoot tetap ke www: {conf}"
        );
        assert!(
            conf.contains(&format!(
                "<Directory \"{}\"",
                layout.config_path(&layout.www())
            )),
            "blok Directory ikut ke www: {conf}"
        );
        assert!(
            !conf.contains("C:/Apache24"),
            "tidak boleh ada sisa path bawaan paket: {conf}"
        );
    }

    #[test]
    fn port_berubah_menandai_berubah_dan_isi_berkas_diperbarui() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let sites = vec![site_uji("blog")];

        let mut settings = Settings {
            http_port: 80,
            ..Default::default()
        };
        let (_, pertama, _) = write_vhosts(&sites, &settings, &layout).expect("awal");
        assert!(pertama);

        settings.http_port = 8080;
        let (_, kedua, _) = write_vhosts(&sites, &settings, &layout).expect("port baru");
        assert!(kedua, "port berubah berarti konfigurasi berubah");
        let isi =
            std::fs::read_to_string(layout.vhost_dir().join("apache-blog.conf")).expect("baca");
        assert!(
            isi.contains("8080"),
            "berkas harus memuat port baru, isinya: {isi}"
        );
    }

    #[test]
    fn httpd_conf_mendengarkan_port_https_dan_mengaktifkan_mod_ssl() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let settings = Settings {
            http_port: 80,
            https_port: 443,
            ..Default::default()
        };
        let sample =
            "ServerRoot \"C:/Apache24\"\n#LoadModule ssl_module modules/mod_ssl.so\nListen 80\n";
        let conf = patch_httpd_conf(
            sample,
            &settings,
            &layout,
            Path::new("C:/larasan/bin/apache/2.4.72"),
        );
        assert!(
            conf.contains("Listen 127.0.0.1:443"),
            "port HTTPS harus didengarkan, isinya: {conf}"
        );
        assert!(
            conf.contains("LoadModule ssl_module"),
            "mod_ssl harus aktif"
        );
        assert!(!conf.contains("#LoadModule ssl_module"));
    }

    /// Situs uji dengan sertifikat yang terbaca, supaya blok HTTPS ikut dibuat.
    fn site_https_uji(dir: &Path, layout: &Layout, nama: &str) -> Site {
        std::fs::create_dir_all(layout.cert_dir()).expect("folder sertifikat");
        // Sertifikat uji dengan struktur ASN.1 yang benar dan tanggal berlaku
        // di 2040: cert_aktif harus menerimanya, bukan sekadar has_cert, karena
        // vhost HTTPS hanya dibuat untuk sertifikat yang masih berlaku.
        let (cert, kunci) = crate::ssl::uji_kedaluwarsa::sertifikat_uji("400101000000Z");
        std::fs::write(layout.cert_dir().join(format!("{nama}.pem")), cert).expect("cert");
        std::fs::write(layout.cert_dir().join(format!("{nama}-key.pem")), kunci).expect("key");
        assert!(
            crate::ssl::cert_aktif(layout, nama),
            "prasyarat: sertifikat uji harus aktif, kalau tidak blok HTTPS tidak dibuat"
        );
        let mut site = Site::new(nama, dir.join("www").join(nama));
        site.tls = true;
        site
    }

    /// Blok HTTPS membawa try_files yang sama dengan blok HTTP.
    ///
    /// Ini penjaga yang selalu jalan, juga di mesin tanpa nginx: tanpa
    /// try_files di `location /`, jalur dalam yang tidak punya berkas fisik
    /// dijawab 404 hanya pada situs HTTPS. Blok HTTP tidak boleh berubah, jadi
    /// keduanya diperiksa.
    #[test]
    fn nginx_https_membawa_try_files_yang_sama_dengan_http() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let settings = Settings::default();
        let site = site_https_uji(dir.path(), &layout, "blog");
        let conf = nginx_server(&site, &settings, &layout);

        let blok_https = conf
            .rsplit("\nserver {\n")
            .next()
            .expect("blok HTTPS harus ada");
        assert!(
            conf.matches("location / { try_files $uri $uri/ /index.php?$query_string; }")
                .count()
                == 2,
            "blok HTTP dan HTTPS sama-sama harus punya try_files di location /: {conf}"
        );
        assert!(
            blok_https.contains("if (!-f $document_root$fastcgi_script_name) { return 404; }"),
            "location php di blok HTTPS harus punya penjaga berkas: {blok_https}"
        );
        assert!(
            conf.matches("if (!-f $document_root$fastcgi_script_name) { return 404; }")
                .count()
                == 2,
            "location php di kedua blok harus sama: {conf}"
        );

        // Bukan hanya try_files: seluruh blok location php dibandingkan baris
        // per baris. Dua blok yang menyajikan halaman yang sama tidak boleh
        // berbeda satu baris pun, dan perbedaan sekecil apa pun harus terlihat
        // sebagai baris yang hilang atau berlebih, bukan sebagai "lulus".
        let blok_php = |teks: &str| -> Vec<String> {
            let mut hasil: Vec<String> = Vec::new();
            let mut di_dalam = false;
            for baris in teks.lines() {
                if baris.trim() == "location ~ \\.php(/|$) {" {
                    di_dalam = true;
                }
                if di_dalam {
                    hasil.push(baris.to_string());
                }
                if di_dalam && baris.trim() == "}" {
                    break;
                }
            }
            hasil
        };
        let php_http = blok_php(&conf);
        let php_https = blok_php(
            conf.rsplit("\nserver {\n")
                .next()
                .expect("blok HTTPS harus ada"),
        );
        assert_eq!(
            php_http.len(),
            9,
            "prasyarat: blok php HTTP punya 9 baris: {php_http:#?}"
        );
        assert_eq!(
            php_https, php_http,
            "location php di blok HTTPS harus sama baris per baris dengan blok HTTP"
        );
    }

    /// nginx sungguhan menyajikan jalur dalam lewat index.php dan berkas statis
    /// dari blok HTTPS hasil generator.
    ///
    /// Uji nginx yang lain hanya menjalankan `nginx -t`, jadi ia membuktikan
    /// conf-nya sah, bukan bahwa halaman dilayani. Uji ini benar-benar menyajikan:
    /// satu jalur dalam tanpa berkas fisik harus dijawab index.php (bukan 404),
    /// dan satu berkas statis harus terkirim isinya.
    ///
    /// Dua hal pada conf diubah, dan hanya ini: baris `listen ... ssl` diganti
    /// listen biasa dan baris ssl_certificate dibuang, karena klien di uji ini
    /// tidak berbicara TLS. Blok lokasi yang diuji dipakai apa adanya, dan
    /// upstream PHP diganti stub FastCGI kecil di dalam uji ini - stub itu
    /// hanya menjawab, keputusan 404 atau tidak tetap milik nginx.
    ///
    /// Dilewati dengan pesan jelas kalau nginx tidak ada di mesin uji; arahkan
    /// LARASAN_NGINX ke berkas nginx untuk menjalankannya. Di CI nginx tidak
    /// terpasang, jadi di sana penjaganya adalah uji bentuk di atas.
    #[test]
    fn nginx_https_menyajikan_jalur_dalam_lewat_index_php() {
        let Some(nginx) = cari_nginx() else {
            eprintln!(
                "dilewati: nginx tidak ada di mesin ini; set LARASAN_NGINX untuk menjalankan uji perilaku ini"
            );
            return;
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_for(dir.path());
        let mut settings = Settings::default();
        let site = site_https_uji(dir.path(), &layout, "blog");

        // Berkas situs: index.php (dijawab stub) dan satu berkas statis.
        let akar = layout.www().join("blog");
        std::fs::create_dir_all(&akar).expect("folder situs");
        std::fs::write(akar.join("index.php"), "<?php echo 'halo';").expect("index.php");
        let isi_statis = "body { color: #123456; }";
        std::fs::write(akar.join("gaya.css"), isi_statis).expect("gaya.css");

        let http_port = port_bebas();
        let https_port = port_bebas();
        let fastcgi_port = port_bebas();
        settings.http_port = http_port;
        settings.https_port = https_port;
        settings.php_fastcgi_port = fastcgi_port;

        // Stub FastCGI: menjawab setiap permintaan dengan 200 dan penanda.
        let penanda = "index.php reached";
        let pendengar =
            std::net::TcpListener::bind(("127.0.0.1", fastcgi_port)).expect("stub bind");
        let stub = std::thread::spawn(move || {
            for koneksi in pendengar.incoming() {
                let Ok(mut aliran) = koneksi else { break };
                if jawab_fastcgi(&mut aliran, penanda).is_err() {
                    break;
                }
            }
        });

        // Conf apa adanya, lalu hanya listener dan sertifikatnya yang diganti.
        let conf = nginx_server(&site, &settings, &layout);
        let conf = conf
            .replace(
                &format!("    listen 127.0.0.1:{https_port} ssl;\n"),
                &format!("    listen 127.0.0.1:{https_port};\n"),
            )
            .lines()
            .filter(|baris| {
                !baris.trim_start().starts_with("ssl_certificate ")
                    && !baris.contains("ssl_certificate_key")
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !conf.contains(" ssl;") && !conf.contains("ssl_certificate"),
            "penyesuaian uji gagal: {conf}"
        );

        let prefix = dir.path().join("nginx");
        std::fs::create_dir_all(prefix.join("conf")).expect("conf");
        std::fs::create_dir_all(prefix.join("logs")).expect("logs");
        std::fs::create_dir_all(layout.logs()).expect("log larasan");
        std::fs::write(prefix.join("conf").join("fastcgi_params"), "").expect("fastcgi_params");
        // Generator menulis satu server block saja; di produksi blok itu
        // disisipkan ke konteks http di nginx.conf. Pembungkus ini yang
        // menyediakannya, tanpa mengubah isi bloknya.
        let conf_penuh = format!(
            "worker_processes 1;\npid \"{}/logs/nginx.pid\";\nerror_log \"{}/logs/error.log\";\nevents {{ worker_connections 64; }}\nhttp {{\n    access_log off;\n{conf}}}\n",
            prefix.display(),
            prefix.display()
        );
        let conf_path = prefix.join("conf").join("nginx.conf");
        std::fs::write(&conf_path, &conf_penuh).expect("nginx.conf");

        let anak = std::process::Command::new(&nginx)
            .arg("-p")
            .arg(format!("{}/", prefix.display()))
            .arg("-c")
            .arg(&conf_path)
            .arg("-g")
            .arg("daemon off;")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("nginx harus bisa dijalankan");
        // Penjaga: nginx dimatikan juga kalau salah satu pemeriksaan di bawah
        // gagal, supaya uji yang merah tidak meninggalkan proses yang menahan
        // port di mesin pengembang.
        struct PenjagaNginx(std::process::Child);
        impl Drop for PenjagaNginx {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut penjaga = PenjagaNginx(anak);

        // Tunggu portnya siap; kalau nginx mati, sebabnya dibaca dari stderr.
        let siap = tunggu_port(https_port, std::time::Duration::from_secs(10));
        if !siap {
            let _ = penjaga.0.kill();
            let keluaran = penjaga
                .0
                .stderr
                .take()
                .map(|mut aliran| {
                    let mut teks = String::new();
                    let _ = std::io::Read::read_to_string(&mut aliran, &mut teks);
                    teks
                })
                .unwrap_or_default();
            panic!("nginx tidak menyala. conf:\n{conf}\nkeluaran nginx:\n{keluaran}");
        }

        // Jalur dalam tanpa berkas fisik: harus dijawab index.php, bukan 404.
        let (status, badan) = minta_http(https_port, "/artikel/2026/desember");
        assert_ne!(
            status, 404,
            "jalur dalam tidak boleh 404 di situs HTTPS: {badan}"
        );
        assert_eq!(status, 200, "jalur dalam harus dilayani index.php: {badan}");
        assert!(
            badan.contains(penanda),
            "jawaban harus datang dari index.php: {badan}"
        );

        // Berkas statis yang ada harus terkirim isinya.
        let (status, badan) = minta_http(https_port, "/gaya.css");
        assert_eq!(status, 200, "berkas statis harus dilayani: {badan}");
        assert!(
            badan.contains(isi_statis),
            "isi berkas statis harus terkirim: {badan}"
        );

        drop(stub);
    }

    /// nginx dari LARASAN_NGINX atau dari PATH.
    fn cari_nginx() -> Option<std::path::PathBuf> {
        if let Some(jalur) = std::env::var_os("LARASAN_NGINX") {
            let jalur = std::path::PathBuf::from(jalur);
            if jalur.is_file() {
                return Some(jalur);
            }
        }
        let kandidat = [
            "/usr/sbin/nginx",
            "/usr/local/sbin/nginx",
            "/usr/bin/nginx",
            "/usr/local/bin/nginx",
            "/opt/homebrew/bin/nginx",
        ];
        for jalur in kandidat {
            let jalur = std::path::PathBuf::from(jalur);
            if jalur.is_file() {
                return Some(jalur);
            }
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|folder| folder.join("nginx"))
            .find(|jalur| jalur.is_file())
    }

    /// Port yang kemungkinan bebas: diambil dari bind sementara lalu dilepas.
    fn port_bebas() -> u16 {
        let pendengar = std::net::TcpListener::bind("127.0.0.1:0").expect("port bebas");
        let port = pendengar.local_addr().expect("alamat").port();
        drop(pendengar);
        port
    }

    fn tunggu_port(port: u16, batas: std::time::Duration) -> bool {
        let mulai = std::time::Instant::now();
        while mulai.elapsed() < batas {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    /// Satu permintaan HTTP sederhana: status dan badan.
    fn minta_http(port: u16, jalur: &str) -> (u16, String) {
        use std::io::{Read, Write};
        let mut aliran = std::net::TcpStream::connect(("127.0.0.1", port)).expect("koneksi");
        aliran
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .expect("timeout");
        write!(
            aliran,
            "GET {jalur} HTTP/1.1\r\nHost: blog.test\r\nConnection: close\r\n\r\n"
        )
        .expect("kirim");
        let mut jawaban = Vec::new();
        aliran.read_to_end(&mut jawaban).expect("baca");
        let teks = String::from_utf8_lossy(&jawaban).to_string();
        let status = teks
            .split_whitespace()
            .nth(1)
            .and_then(|kode| kode.parse().ok())
            .unwrap_or(0);
        (status, teks)
    }

    /// Stub FastCGI: baca permintaan sampai STDIN kosong, lalu jawab 200.
    ///
    /// Bukan PHP: hanya cukup untuk membuat nginx menyelesaikan permintaan,
    /// sehingga keputusan 404 atau tidak tetap milik nginx.
    fn jawab_fastcgi(aliran: &mut std::net::TcpStream, penanda: &str) -> std::io::Result<()> {
        use std::io::{Read, Write};
        loop {
            let mut kepala = [0u8; 8];
            aliran.read_exact(&mut kepala)?;
            let tipe = kepala[1];
            let panjang = u16::from_be_bytes([kepala[4], kepala[5]]) as usize;
            let padding = kepala[6] as usize;
            let mut isi = vec![0u8; panjang + padding];
            aliran.read_exact(&mut isi)?;
            // STDIN kosong: permintaan selesai dikirim nginx.
            if tipe == 5 && panjang == 0 {
                break;
            }
        }
        let badan = format!("Status: 200 OK\r\nContent-Type: text/html\r\n\r\n{penanda}");
        kirim_record(aliran, 6, badan.as_bytes())?;
        kirim_record(aliran, 6, &[])?;
        let mut akhir = vec![0u8; 8];
        akhir[4] = 0;
        kirim_record(aliran, 3, &akhir)?;
        aliran.flush()
    }

    fn kirim_record(aliran: &mut std::net::TcpStream, tipe: u8, isi: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let panjang = isi.len() as u16;
        let padding = (8 - (isi.len() % 8)) % 8;
        let mut kepala = [0u8; 8];
        kepala[0] = 1;
        kepala[1] = tipe;
        kepala[2] = 0;
        kepala[3] = 1;
        kepala[4] = (panjang >> 8) as u8;
        kepala[5] = panjang as u8;
        kepala[6] = padding as u8;
        aliran.write_all(&kepala)?;
        aliran.write_all(isi)?;
        if padding > 0 {
            aliran.write_all(&vec![0u8; padding])?;
        }
        Ok(())
    }
}
