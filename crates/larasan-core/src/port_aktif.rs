//! Port yang benar-benar dipakai service dan situs.
//!
//! Angka di `Settings` adalah NIAT pengguna, bukan keadaan. Berkas konfigurasi
//! yang dibaca service bisa berbeda: pengguna menyuntingnya sendiri, penulisan
//! ulang gagal, atau berkasnya belum pernah dibuat. Modul ini membaca port dari
//! berkas yang benar-benar dipakai service, dan mengembalikan daftar port
//! kosong kalau tidak terbaca - bukan nilai pengaturan yang berpura-pura
//! menjadi keadaan.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths::Layout;

/// Hasil pembacaan port dari konfigurasi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortTerbaca {
    /// Port yang tertulis di konfigurasi, berurutan seperti di berkasnya.
    /// Kosong berarti port tidak terbaca, dan UI wajib menulis "unknown".
    pub ports: Vec<u16>,
    /// Berkas yang dibaca. Kalau `ports` kosong, ini daftar berkas yang
    /// dicoba, supaya pengguna tahu ke mana Larasan melihat.
    pub berkas: Vec<String>,
    /// Sebab port tidak terbaca; `None` kalau `ports` berisi.
    pub galat: Option<String>,
}

impl PortTerbaca {
    fn terbaca(ports: Vec<u16>, path: &Path) -> Self {
        Self {
            ports,
            berkas: vec![path.to_string_lossy().to_string()],
            galat: None,
        }
    }

    fn gagal(path: &Path, sebab: impl Into<String>) -> Self {
        Self {
            ports: Vec::new(),
            berkas: vec![path.to_string_lossy().to_string()],
            galat: Some(sebab.into()),
        }
    }

    /// Port yang dibaca pemanggil dari berkas lain, memakai bentuk yang sama
    /// dengan pembaca di modul ini.
    ///
    /// PostgreSQL punya pembacanya sendiri (postgresql.conf), tetapi tipe yang
    /// dilaporkan ke UI harus satu: dua tipe dengan medan sama berarti UI punya
    /// dua cara membaca keadaan yang sama.
    pub fn dari_berkas(ports: Vec<u16>, berkas: impl Into<String>) -> Self {
        Self {
            ports,
            berkas: vec![berkas.into()],
            galat: None,
        }
    }

    /// Menambahkan sebab ketika port tidak terbaca.
    pub fn dengan_galat(mut self, sebab: impl Into<String>) -> Self {
        self.galat = Some(sebab.into());
        self
    }

    /// Port utama: yang pertama tertulis di berkas. `None` kalau tidak terbaca.
    pub fn utama(&self) -> Option<u16> {
        self.ports.first().copied()
    }

    pub fn ada(&self) -> bool {
        !self.ports.is_empty()
    }
}

/// Membuang komentar pada satu baris konfigurasi.
///
/// Apache dan nginx memakai `#`, my.ini memakai `#` dan `;`. Baris yang
/// dikomentari berarti tidak dibaca service, jadi port di dalamnya bukan
/// keadaan sebenarnya.
fn tanpa_komentar(baris: &str) -> &str {
    let potong = baris
        .char_indices()
        .find(|(_, c)| *c == '#' || *c == ';')
        .map(|(i, _)| i)
        .unwrap_or(baris.len());
    &baris[..potong]
}

/// Port dari satu alamat: `80`, `127.0.0.1:8080`, `[::]:443`, `*:80`.
fn port_dari_alamat(alamat: &str) -> Option<u16> {
    let bersih = alamat.trim().trim_matches('"').trim_end_matches(';').trim();
    let terakhir = bersih.rsplit(':').next().unwrap_or(bersih);
    terakhir.parse::<u16>().ok()
}

fn baris_listen(teks: &str) -> impl Iterator<Item = &str> {
    teks.lines().filter_map(|baris| {
        let isi = tanpa_komentar(baris).trim();
        let mut bagian = isi.split_whitespace();
        let nama = bagian.next()?;
        if !nama.eq_ignore_ascii_case("listen") {
            return None;
        }
        bagian.next()
    })
}

/// Semua port `Listen` di httpd.conf, berurutan.
pub fn listen_apache(teks: &str) -> Vec<u16> {
    let mut hasil: Vec<u16> = Vec::new();
    for alamat in baris_listen(teks) {
        if let Some(port) = port_dari_alamat(alamat) {
            if !hasil.contains(&port) {
                hasil.push(port);
            }
        }
    }
    hasil
}

/// Semua port `listen` di nginx.conf atau satu server block nginx, berurutan.
pub fn listen_nginx(teks: &str) -> Vec<u16> {
    listen_apache(teks)
}

/// Port dari bagian `[mysqld]` my.ini.
///
/// Bagian lain (`[client]`, `[mariadb]`) sengaja diabaikan: klien boleh
/// menunjuk port lain, tetapi yang menentukan port server adalah `[mysqld]`.
pub fn port_mysql(teks: &str) -> Option<u16> {
    let mut di_mysqld = false;
    for baris in teks.lines() {
        let isi = tanpa_komentar(baris).trim();
        if isi.is_empty() {
            continue;
        }
        if isi.starts_with('[') {
            di_mysqld = isi
                .split(']')
                .next()
                .map(|nama| {
                    nama.trim_start_matches('[')
                        .trim()
                        .eq_ignore_ascii_case("mysqld")
                })
                .unwrap_or(false);
            continue;
        }
        if !di_mysqld {
            continue;
        }
        if let Some((kunci, nilai)) = isi.split_once('=') {
            if kunci.trim().eq_ignore_ascii_case("port") {
                return nilai.trim().parse::<u16>().ok();
            }
        }
    }
    None
}

/// Port blok `<VirtualHost *:port>` di berkas vhost Apache.
pub fn port_vhost_apache(teks: &str) -> Option<u16> {
    for baris in teks.lines() {
        let isi = tanpa_komentar(baris).trim();
        let lower = isi.to_ascii_lowercase();
        if !lower.starts_with("<virtualhost") {
            continue;
        }
        let tutup = match isi.find('>') {
            Some(tutup) => tutup,
            None => continue,
        };
        let sisa = isi["<virtualhost".len()..tutup].trim();
        if let Some(alamat) = sisa.split_whitespace().next() {
            if let Some(port) = port_dari_alamat(alamat) {
                return Some(port);
            }
        }
    }
    None
}

/// Port `listen` pertama di berkas server block nginx.
pub fn port_vhost_nginx(teks: &str) -> Option<u16> {
    listen_nginx(teks).first().copied()
}

/// Port FastCGI yang ditulis Apache sebagai `SetHandler "proxy:fcgi://host:port"`.
pub fn port_fastcgi_apache(teks: &str) -> Option<u16> {
    const AWALAN: &str = "proxy:fcgi://";
    for baris in teks.lines() {
        let isi = tanpa_komentar(baris);
        let idx = match isi.find(AWALAN) {
            Some(idx) => idx,
            None => continue,
        };
        let sisa = &isi[idx + AWALAN.len()..];
        let alamat: String = sisa
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '>')
            .collect();
        if let Some(port) = port_dari_alamat(&alamat) {
            return Some(port);
        }
    }
    None
}

/// Port `fastcgi_pass host:port;` di server block nginx.
pub fn port_fastcgi_nginx(teks: &str) -> Option<u16> {
    for baris in teks.lines() {
        let isi = tanpa_komentar(baris).trim();
        let mut bagian = isi.split_whitespace();
        let nama = match bagian.next() {
            Some(nama) => nama,
            None => continue,
        };
        if !nama.eq_ignore_ascii_case("fastcgi_pass") {
            continue;
        }
        let alamat = match bagian.next() {
            Some(alamat) => alamat,
            None => continue,
        };
        // `unix:/run/php.sock` bukan port TCP.
        if alamat.starts_with("unix:") {
            return None;
        }
        if let Some(port) = port_dari_alamat(alamat) {
            return Some(port);
        }
    }
    None
}

/// Port FastCGI dari argumen peluncuran `php-cgi -b 127.0.0.1:9000`.
///
/// php.ini tidak memuat port FastCGI: port itu hanya ada di argumen perintah,
/// jadi argumen yang dipakai Larasan saat menyalakan versi itu adalah sumber
/// yang benar.
pub fn port_fastcgi_argumen(args: &[String]) -> Option<u16> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg != "-b" {
            continue;
        }
        if let Some(alamat) = iter.next() {
            return port_dari_alamat(alamat);
        }
    }
    None
}

/// Port FastCGI satu versi PHP, dibaca dari perintah yang dipakai Larasan
/// menyalakannya. `php.ini` tidak memuat port FastCGI, jadi perintah itu satu-
/// satunya tempat angka tersebut benar-benar dipakai.
pub fn baca_fastcgi_argumen(args: &[String], program: &Path) -> PortTerbaca {
    let sumber = format!(
        "{} -b (the command Larasan starts it with)",
        program.display()
    );
    match port_fastcgi_argumen(args) {
        Some(port) => PortTerbaca {
            ports: vec![port],
            berkas: vec![sumber],
            galat: None,
        },
        None => PortTerbaca {
            ports: Vec::new(),
            berkas: vec![sumber],
            galat: Some(
                "the start command has no -b address, so its FastCGI port is unknown".to_string(),
            ),
        },
    }
}

fn baca_port<F>(path: &Path, nama: &str, baca: F) -> PortTerbaca
where
    F: Fn(&str) -> Vec<u16>,
{
    match std::fs::read_to_string(path) {
        Ok(teks) => {
            let ports = baca(&teks);
            if ports.is_empty() {
                PortTerbaca::gagal(
                    path,
                    format!("{nama} has no port line in it, so the port it uses is unknown"),
                )
            } else {
                PortTerbaca::terbaca(ports, path)
            }
        }
        Err(err) => PortTerbaca::gagal(path, format!("{nama} could not be read: {err}")),
    }
}

/// Port PostgreSQL, dibaca dari `postgresql.conf` di data directory.
///
/// Sama seperti pembaca lain di modul ini: yang dilaporkan adalah angka di
/// berkas yang benar-benar dipakai server, dan berkas yang tidak terbaca
/// menghasilkan port kosong beserta sebabnya - bukan angka pengaturan.
pub fn baca_postgres(layout: &Layout) -> PortTerbaca {
    let path = crate::postgres::conf_path(layout);
    baca_port(&path, "postgresql.conf", |teks| {
        port_postgres(teks).into_iter().collect()
    })
}

/// Port aktif di `postgresql.conf`: baris `port = N`, komentar diabaikan.
pub fn port_postgres(teks: &str) -> Option<u16> {
    for baris in teks.lines() {
        let isi = match baris.find('#') {
            Some(potong) => &baris[..potong],
            None => baris,
        };
        let isi = isi.trim();
        if isi.is_empty() {
            continue;
        }
        let (kunci, nilai) = match isi.split_once('=') {
            Some(pasangan) => pasangan,
            None => continue,
        };
        if !kunci.trim().eq_ignore_ascii_case("port") {
            continue;
        }
        // Nilai bisa diikuti satuan atau tanda kutip: "5432", '5432', 5432.
        let bersih = nilai.trim().trim_matches('\'').trim_matches('"').trim();
        let angka: String = bersih.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(port) = angka.parse::<u16>() {
            return Some(port);
        }
    }
    None
}

/// Port web server dari konfigurasi yang dipakai: httpd.conf atau nginx.conf.
pub fn baca_http(layout: &Layout, web_server: &str) -> PortTerbaca {
    if web_server == "nginx" {
        let path = layout.etc().join("nginx").join("nginx.conf");
        baca_port(&path, "nginx.conf", listen_nginx)
    } else {
        let path = layout.etc().join("apache").join("httpd.conf");
        baca_port(&path, "httpd.conf", listen_apache)
    }
}

/// Port MariaDB dari `etc/mysql/my.ini`, berkas yang dipakai `--defaults-file`.
pub fn baca_mysql(layout: &Layout) -> PortTerbaca {
    let path = layout.etc().join("mysql").join("my.ini");
    baca_port(&path, "my.ini", |teks| {
        port_mysql(teks).into_iter().collect()
    })
}

fn berkas_vhost(layout: &Layout, web_server: &str, nama: &str) -> std::path::PathBuf {
    let awalan = if web_server == "nginx" {
        "nginx"
    } else {
        "apache"
    };
    layout.vhost_dir().join(format!("{awalan}-{nama}.conf"))
}

/// Port web satu situs, dibaca dari berkas virtual host-nya.
pub fn baca_situs(layout: &Layout, web_server: &str, nama: &str) -> PortTerbaca {
    let path = berkas_vhost(layout, web_server, nama);
    if web_server == "nginx" {
        baca_port(&path, &format!("{nama} virtual host"), |teks| {
            port_vhost_nginx(teks).into_iter().collect()
        })
    } else {
        baca_port(&path, &format!("{nama} virtual host"), |teks| {
            port_vhost_apache(teks).into_iter().collect()
        })
    }
}

/// Port FastCGI PHP satu situs, dibaca dari berkas virtual host-nya.
pub fn baca_situs_php(layout: &Layout, web_server: &str, nama: &str) -> PortTerbaca {
    let path = berkas_vhost(layout, web_server, nama);
    if web_server == "nginx" {
        baca_port(&path, &format!("{nama} virtual host"), |teks| {
            port_fastcgi_nginx(teks).into_iter().collect()
        })
    } else {
        baca_port(&path, &format!("{nama} virtual host"), |teks| {
            port_fastcgi_apache(teks).into_iter().collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_apache_dibaca_berurutan_dan_komentar_diabaikan() {
        let teks = "ServerRoot \"C:/Apache24\"\n# Listen 0.0.0.0:80\nListen 127.0.0.1:8080\nlisten 127.0.0.1:8443\nListen [::]:9090\n";
        assert_eq!(listen_apache(teks), vec![8080, 8443, 9090]);
    }

    #[test]
    fn listen_nginx_mengabaikan_komentar_dan_parameter() {
        let teks =
            "server {\n    # listen 80;\n    listen 127.0.0.1:8081;\n    listen 443 ssl;\n}\n";
        assert_eq!(listen_nginx(teks), vec![8081, 443]);
    }

    #[test]
    fn port_mysql_hanya_dari_bagian_mysqld() {
        let teks =
            "[client]\nport=3307\n\n[mysqld]\nport = 3310\n# port=3399\n\n[mysql]\nport=3320\n";
        assert_eq!(port_mysql(teks), Some(3310));
        // Tanpa [mysqld] tidak ada port server yang bisa dibaca.
        assert_eq!(port_mysql("[client]\nport=3307\n"), None);
    }

    #[test]
    fn port_vhost_apache_dan_nginx() {
        let apache = "# dibuat otomatis oleh Larasan\n<VirtualHost *:8080>\n    ServerName blog.test\n</VirtualHost>\n<VirtualHost *:8443>\n";
        assert_eq!(port_vhost_apache(apache), Some(8080));
        // Berkas situs yang dijeda seluruhnya berupa komentar: tidak ada port.
        assert_eq!(port_vhost_apache("# blog dijeda lewat Larasan\n"), None);
        let nginx = "server {\n    listen 127.0.0.1:8080;\n    server_name blog.test;\n}\n";
        assert_eq!(port_vhost_nginx(nginx), Some(8080));
    }

    #[test]
    fn port_fastcgi_dibaca_dari_kedua_web_server() {
        let apache = "    <FilesMatch \"\\.php$\">\n        SetHandler \"proxy:fcgi://127.0.0.1:9001\"\n    </FilesMatch>\n";
        assert_eq!(port_fastcgi_apache(apache), Some(9001));
        // Contoh mengikuti pola yang benar-benar ditulis generator sekarang
        // (lihat vhost::nginx_server): location php dengan fastcgi_index,
        // include, try_files, split_path_info, PATH_INFO, dan SCRIPT_FILENAME.
        // Yang diuji tetap sama: port FastCGI dibaca dari baris fastcgi_pass.
        let nginx = concat!(
            "    location ~ \\.php$ {\n",
            "        fastcgi_pass 127.0.0.1:9002;\n",
            "        fastcgi_index index.php;\n",
            "        include fastcgi_params;\n",
            "        try_files $fastcgi_script_name =404;\n",
            "        fastcgi_split_path_info ^(.+\\.php)(/.+)$;\n",
            "        fastcgi_param PATH_INFO $fastcgi_path_info;\n",
            "        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n",
            "    }\n",
        );
        assert_eq!(port_fastcgi_nginx(nginx), Some(9002));
        // Socket unix bukan port TCP, jadi tidak ada angka yang bisa dilaporkan.
        assert_eq!(
            port_fastcgi_nginx("    fastcgi_pass unix:/run/php.sock;\n"),
            None
        );
    }

    #[test]
    fn port_fastcgi_dari_argumen_peluncuran() {
        let args: Vec<String> = ["-b", "127.0.0.1:9100", "-c", "php.ini"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(port_fastcgi_argumen(&args), Some(9100));
        let tanpa: Vec<String> = ["-c", "php.ini"].iter().map(|s| s.to_string()).collect();
        assert_eq!(port_fastcgi_argumen(&tanpa), None);
    }

    #[test]
    fn berkas_yang_tidak_ada_menghasilkan_unknown_beserta_berkas_yang_dicoba() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let hasil = baca_http(&layout, "apache");
        assert!(hasil.ports.is_empty());
        assert_eq!(hasil.utama(), None);
        let galat = hasil.galat.clone().unwrap_or_default();
        assert!(
            galat.contains("httpd.conf") && galat.contains("could not be read"),
            "galat harus menyebut berkasnya: {galat}"
        );
        assert!(
            hasil.berkas[0].ends_with("httpd.conf"),
            "berkas yang dicoba harus dilaporkan: {:?}",
            hasil.berkas
        );
    }
}
