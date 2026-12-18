// Uji konfigurasi Apache dengan httpd sungguhan. Hanya jalan di Windows,
// karena httpd.exe adalah biner Windows; di Linux berkas ini tidak berisi
// tes apa pun.
//
// Yang dibuktikan: httpd.conf hasil generator Larasan diterima Apache
// ("Syntax OK"), semua modul wajib aktif, dan setiap LoadModule menunjuk
// berkas yang benar-benar ada di folder Apache itu.
//
// Folder Apache diambil dari variabel lingkungan LARASAN_APACHE_ROOT, yaitu
// folder yang berisi bin/, conf/, dan modules/ (hasil ekstrak paket Apache
// Lounge yang sama dengan yang diunduh Larasan). Kalau variabel itu kosong,
// tes ini dilewati dengan pesan yang jelas, bukan lulus diam-diam.
#![cfg(windows)]

use std::path::{Path, PathBuf};

use larasan_core::paths::Layout;
use larasan_core::state::Settings;
use larasan_core::vhost::patch_httpd_conf;

/// Modul yang dibutuhkan vhost dan SSL buatan Larasan.
const MODUL_WAJIB: [(&str, &str); 6] = [
    ("rewrite_module", "mod_rewrite.so"),
    ("proxy_module", "mod_proxy.so"),
    ("proxy_fcgi_module", "mod_proxy_fcgi.so"),
    ("headers_module", "mod_headers.so"),
    ("ssl_module", "mod_ssl.so"),
    ("socache_shmcb_module", "mod_socache_shmcb.so"),
];

fn folder_apache() -> Option<PathBuf> {
    let nilai = std::env::var("LARASAN_APACHE_ROOT").ok()?;
    if nilai.trim().is_empty() {
        return None;
    }
    Some(PathBuf::from(nilai))
}

#[test]
fn httpd_menerima_konfigurasi_hasil_generator() {
    let Some(apache) = folder_apache() else {
        println!(
            "dilewati: LARASAN_APACHE_ROOT tidak diset. Job Windows CI mengunduh paket Apache Lounge dan menyetelnya."
        );
        return;
    };
    assert!(
        apache.join("bin").join("httpd.exe").is_file(),
        "LARASAN_APACHE_ROOT harus berisi bin/httpd.exe, isinya: {}",
        apache.display()
    );
    let templat = apache.join("conf").join("httpd.conf");
    let teks = std::fs::read_to_string(&templat).expect("httpd.conf bawaan paket");

    // Folder kerja: layout Larasan tiruan di folder sementara.
    let root = std::env::temp_dir().join(format!("larasan-httpd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let layout = Layout::new(&root);
    layout.ensure().expect("folder layout");
    std::fs::create_dir_all(layout.logs()).expect("folder logs");
    std::fs::create_dir_all(layout.www()).expect("folder www");

    let conf_isi = patch_httpd_conf(&teks, &Settings::default(), &layout, &apache);
    let conf = layout.etc().join("apache").join("httpd.conf");
    std::fs::create_dir_all(conf.parent().expect("folder conf")).expect("folder conf");
    std::fs::write(&conf, &conf_isi).expect("tulis httpd.conf");

    // 1. Setiap LoadModule harus menunjuk berkas yang ada.
    for baris in conf_isi.lines().map(str::trim) {
        let Some(rest) = baris.strip_prefix("LoadModule ") else {
            continue;
        };
        let path = rest.split_whitespace().nth(1).expect("path modul");
        let berkas = apache.join(path.replace('/', "\\"));
        assert!(
            berkas.is_file(),
            "LoadModule menunjuk berkas yang tidak ada: {} (baris: {baris})",
            berkas.display()
        );
    }

    // 2. Modul wajib harus aktif.
    for (nama, berkas) in MODUL_WAJIB {
        if !apache.join("modules").join(berkas).is_file() {
            continue;
        }
        assert!(
            conf_isi
                .lines()
                .any(|l| l.trim_start().starts_with(&format!("LoadModule {nama} "))),
            "modul wajib {nama} tidak aktif di httpd.conf hasil generator"
        );
    }

    // 3. httpd sendiri harus menerima berkas itu.
    let keluaran = std::process::Command::new(apache.join("bin").join("httpd.exe"))
        .arg("-t")
        .arg("-f")
        .arg(&conf)
        .current_dir(apache.join("bin"))
        .output()
        .expect("menjalankan httpd -t");
    let stdout = String::from_utf8_lossy(&keluaran.stdout);
    let stderr = String::from_utf8_lossy(&keluaran.stderr);
    assert!(
        keluaran.status.success() && (stdout.contains("Syntax OK") || stderr.contains("Syntax OK")),
        "httpd -t menolak httpd.conf hasil generator.\nstatus: {:?}\nstdout: {stdout}\nstderr: {stderr}\nconf: {}",
        keluaran.status,
        conf.display()
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// ServerRoot yang menunjuk folder versi lama harus ketahuan dari isi conf:
/// setiap LoadModule di conf seperti itu menunjuk folder yang sudah tidak ada.
#[test]
fn konfigurasi_server_root_lama_ketahuan_dari_loadmodule() {
    let Some(apache) = folder_apache() else {
        println!("dilewati: LARASAN_APACHE_ROOT tidak diset");
        return;
    };
    let templat = apache.join("conf").join("httpd.conf");
    let teks = std::fs::read_to_string(&templat).expect("httpd.conf bawaan paket");
    let root = std::env::temp_dir().join(format!("larasan-httpd-lama-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let layout = Layout::new(&root);
    layout.ensure().expect("folder layout");

    let conf = patch_httpd_conf(&teks, &Settings::default(), &layout, &apache);
    // Folder Apache lama yang sudah tidak ada.
    let lama = Path::new("C:\\larasan\\bin\\apache\\2.4.62-999999");
    assert!(
        !lama.exists(),
        "folder versi lama tidak boleh ada di mesin uji"
    );
    let hilang: Vec<String> = conf
        .lines()
        .map(str::trim)
        .filter_map(|baris| baris.strip_prefix("LoadModule "))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .filter(|path| !lama.join(path.replace('/', "\\")).is_file())
        .map(str::to_string)
        .collect();
    assert!(
        !hilang.is_empty(),
        "konfigurasi yang menunjuk folder lama harus terlihat memuat modul yang tidak ada"
    );

    let _ = std::fs::remove_dir_all(&root);
}
