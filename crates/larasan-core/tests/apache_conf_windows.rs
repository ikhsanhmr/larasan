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

/// Folder Apache dari lingkungan. Di CI variabel ini WAJIB ada: tes yang
/// dilewati di CI akan lulus tanpa menguji apa pun, dan itu yang dulu
/// membuat langkah ini tidak berguna.
fn folder_apache() -> Option<PathBuf> {
    let nilai = std::env::var("LARASAN_APACHE_ROOT").unwrap_or_default();
    if nilai.trim().is_empty() {
        let di_ci = std::env::var("CI")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        assert!(
            !di_ci,
            "LARASAN_APACHE_ROOT kosong di CI: tes ini tidak boleh dilewati di job Windows. Langkah CI harus mengunduh paket Apache Lounge dan menyetel variabel ini."
        );
        println!(
            "dilewati: LARASAN_APACHE_ROOT tidak diset (di luar CI). Job Windows CI menyetelnya."
        );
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

    // 2. Modul wajib harus ada di paket DAN aktif. Paket yang kehilangan
    // satu modul tidak boleh lolos diam-diam.
    for (nama, berkas) in MODUL_WAJIB {
        let jalur = apache.join("modules").join(berkas);
        assert!(
            jalur.is_file(),
            "paket Apache tidak punya {berkas}; modul wajib {nama} tidak bisa dimuat dari {}",
            apache.display()
        );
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

/// Kasus negatif: folder Apache yang kehilangan satu berkas modul harus
/// menghasilkan konfigurasi yang tidak memuat modul itu, dan alasannya harus
/// menyebut nama berkasnya. Ini tidak butuh httpd, jadi jalan di mana saja.
#[test]
fn modul_yang_hilang_disebut_dalam_konfigurasi() {
    let root = std::env::temp_dir().join(format!("larasan-apache-kurang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let apache = root.join("Apache24");
    std::fs::create_dir_all(apache.join("bin")).expect("bin");
    std::fs::create_dir_all(apache.join("conf")).expect("conf");
    std::fs::create_dir_all(apache.join("modules")).expect("modules");
    std::fs::write(apache.join("bin").join("httpd.exe"), "stub").expect("exe");
    // mod_ssl.so sengaja tidak dibuat: paket yang tidak lengkap.
    std::fs::write(apache.join("modules").join("mod_rewrite.so"), "stub").expect("mod_rewrite");
    std::fs::write(
        apache.join("conf").join("httpd.conf"),
        "ServerRoot \"C:/Apache24\"\nListen 80\n# LoadModule rewrite_module modules/mod_rewrite.so\n# LoadModule ssl_module modules/mod_ssl.so\n",
    )
    .expect("conf");
    let teks = std::fs::read_to_string(apache.join("conf").join("httpd.conf")).expect("conf");

    let layout_root = root.join("larasan");
    let layout = Layout::new(&layout_root);
    layout.ensure().expect("layout");
    let conf = patch_httpd_conf(&teks, &Settings::default(), &layout, &apache);

    assert!(
        conf.lines()
            .any(|l| l.trim() == "LoadModule rewrite_module modules/mod_rewrite.so"),
        "modul yang ada harus tetap dimuat, isinya: {conf}"
    );
    assert!(
        !conf
            .lines()
            .any(|l| l.trim() == "LoadModule ssl_module modules/mod_ssl.so"),
        "modul yang berkasnya tidak ada tidak boleh dimuat, isinya: {conf}"
    );
    assert!(
        conf.contains("#LoadModule ssl_module modules/mod_ssl.so") && conf.contains("mod_ssl.so"),
        "alasan harus menyebut berkas yang hilang, isinya: {conf}"
    );

    let _ = std::fs::remove_dir_all(&root);
}
