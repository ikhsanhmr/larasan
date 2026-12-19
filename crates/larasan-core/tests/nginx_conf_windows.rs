// Uji konfigurasi nginx dengan nginx sungguhan. Hanya jalan di Windows,
// karena nginx.exe yang dipakai adalah biner Windows; di Linux berkas ini
// tidak berisi tes apa pun.
//
// Yang dibuktikan: nginx.conf hasil generator Larasan DAN server block situs
// (termasuk blok HTTPS) diterima nginx. Kalau nginx menolak satu direktif,
// semua situs mati - bukan hanya yang HTTPS - jadi ini pemeriksaan yang
// sepadan dengan risikonya.
//
// Folder nginx diambil dari variabel lingkungan LARASAN_NGINX_ROOT, yaitu
// folder hasil ekstrak paket nginx untuk Windows (berisi nginx.exe, conf/,
// html/, logs/). Kalau variabel itu kosong DI CI, tes ini GAGAL, bukan
// dilewati: tes yang dilewati di CI lulus tanpa menguji apa pun.
#![cfg(windows)]

use std::path::{Path, PathBuf};

use larasan_core::paths::Layout;
use larasan_core::state::Settings;
use larasan_core::vhost::{nginx_server, patch_nginx_conf, Site};

/// Folder nginx dari lingkungan. Gagal keras di CI kalau kosong.
fn folder_nginx() -> Option<PathBuf> {
    let nilai = std::env::var("LARASAN_NGINX_ROOT").unwrap_or_default();
    if nilai.trim().is_empty() {
        let di_ci = std::env::var("CI")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        assert!(
            !di_ci,
            "LARASAN_NGINX_ROOT kosong di CI: tes ini tidak boleh dilewati di job Windows. \
             Langkah CI harus mengunduh paket nginx untuk Windows dan menyetel variabel ini."
        );
        return None;
    }
    Some(PathBuf::from(nilai))
}

/// Menyiapkan folder kerja: layout Larasan tiruan, nginx.conf hasil generator,
/// dan satu server block situs.
fn siapkan(root: &Path, nginx: &Path) -> (PathBuf, PathBuf) {
    // Jalur temp di Windows bisa berbentuk nama pendek (RUNNER~1). nginx
    // menggabungkan -p dan -c dengan caranya sendiri, dan pada bentuk pendek
    // itu berkas conf tidak ditemukan walau sudah ditulis. Jalur panjang
    // (canonical) dipakai supaya yang ditulis dan yang dibaca nginx sama.
    //
    // canonicalize hanya berhasil pada folder yang sudah ada, jadi foldernya
    // dibuat lebih dulu; kalau tidak, jalur pendek yang dipakai lagi. Rust
    // mengembalikan bentuk \\?\C:\... dan nginx tidak menerima awalan itu,
    // jadi awalannya dibuang.
    std::fs::create_dir_all(root).expect("folder akar");
    let panjang = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let teks = panjang.to_string_lossy().to_string();
    let teks = match teks.strip_prefix(r"\\?\") {
        Some(sisa) => sisa.to_string(),
        None => teks,
    };
    let root = PathBuf::from(teks);
    let root = root.as_path();
    let layout = Layout::new(root);
    layout.ensure().expect("folder layout");
    for folder in [
        layout.logs(),
        layout.www(),
        layout.vhost_dir(),
        layout.etc(),
    ] {
        std::fs::create_dir_all(&folder).expect("folder layout");
    }

    // nginx butuh folder kerja ini ada, kalau tidak ia menolak menyala.
    std::fs::create_dir_all(root.join("temp")).expect("folder temp");
    std::fs::create_dir_all(root.join("logs")).expect("folder logs");

    // nginx.conf hasil generator meng-include berkas pendukung dari paket
    // (mime.types, fastcgi_params, dan kawan-kawannya). Engine menyalinnya
    // lebih dulu ke folder conf; nginx menyelesaikan include relatif terhadap
    // folder berkas conf utamanya, jadi uji ini pun harus menyalinnya ke sana.
    // Tanpa ini nginx berhenti dengan "CreateFile() ... mime.types failed",
    // yang tampak seperti conf salah padahal berkas pendukungnya tidak ada.
    for nama in [
        "mime.types",
        "fastcgi_params",
        "fastcgi.conf",
        "scgi_params",
        "uwsgi_params",
    ] {
        let asal = nginx.join("conf").join(nama);
        if !asal.is_file() {
            assert!(
                nama != "mime.types" && nama != "fastcgi_params",
                "paket nginx tidak memuat conf/{nama}; konfigurasi hasil generator tidak bisa diuji"
            );
            continue;
        }
        std::fs::copy(&asal, layout.etc().join(nama)).expect("salin berkas pendukung nginx");
    }

    let templat = nginx.join("conf").join("nginx.conf");
    let teks = std::fs::read_to_string(&templat).expect("nginx.conf bawaan paket");

    // nginx -t ikut MENGIKAT soket listen-nya, bukan hanya membaca berkas. Di
    // runner Windows port 80 kadang masuk rentang yang dicadangkan sistem,
    // sehingga nginx berhenti dengan "bind() to 127.0.0.1:80 failed (10013:
    // An attempt was made to access a socket in a way forbidden by its access
    // permissions)" - itu soal port mesin, bukan soal isi conf. Port tinggi
    // dipakai supaya yang diuji tetap conf hasil generator.
    let settings = Settings {
        http_port: 18080,
        https_port: 18443,
        ..Settings::default()
    };
    let conf_isi = patch_nginx_conf(&teks, &settings, &layout);

    // Server block situs, termasuk blok HTTPS kalau sertifikatnya ada.
    let situs = Site::new("uji", layout.www().join("uji"));
    let blok = nginx_server(&situs, &settings, &layout);
    let berkas_situs = layout.vhost_dir().join("nginx-uji.conf");
    std::fs::write(&berkas_situs, blok).expect("tulis server block situs");

    let conf = layout.etc().join("nginx.conf");
    std::fs::write(&conf, conf_isi).expect("tulis nginx.conf");
    // Kalau berkas ini tidak ada, kegagalan nginx bukan soal isi conf. Pesannya
    // harus membedakan keduanya.
    assert!(
        conf.is_file(),
        "nginx.conf hasil generator tidak ada di {} sesudah ditulis",
        conf.display()
    );
    (root.to_path_buf(), conf)
}

/// Menjalankan `nginx -t` terhadap satu berkas conf.
fn periksa(nginx: &Path, prefix: &Path, conf: &Path) -> (bool, String) {
    let keluaran = std::process::Command::new(nginx.join("nginx.exe"))
        .arg("-t")
        .arg("-c")
        .arg(conf)
        .arg("-p")
        .arg(prefix)
        .current_dir(nginx)
        .output()
        .expect("menjalankan nginx -t");
    let stdout = String::from_utf8_lossy(&keluaran.stdout).to_string();
    let stderr = String::from_utf8_lossy(&keluaran.stderr).to_string();
    let ringkas = format!(
        "status: {:?}\nstdout: {stdout}\nstderr: {stderr}",
        keluaran.status
    );
    (keluaran.status.success(), ringkas)
}

#[test]
fn nginx_menerima_konfigurasi_hasil_generator() {
    let Some(nginx) = folder_nginx() else {
        println!("dilewati: LARASAN_NGINX_ROOT tidak diset (di luar CI)");
        return;
    };
    assert!(
        nginx.join("nginx.exe").is_file(),
        "LARASAN_NGINX_ROOT harus berisi nginx.exe, isinya: {}",
        nginx.display()
    );

    let root = std::env::temp_dir().join(format!("larasan-nginx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (root, conf) = siapkan(&root, &nginx);

    let (ok, keluaran) = periksa(&nginx, &root, &conf);
    assert!(
        ok,
        "nginx -t menolak konfigurasi hasil generator.\n{keluaran}\nconf: {}",
        conf.display()
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Bukti bahwa uji di atas benar-benar hidup: konfigurasi yang sengaja
/// dirusak harus DITOLAK. Kalau uji ini lulus padahal conf rusaknya diterima,
/// berarti pemeriksaannya tidak menguji apa pun.
#[test]
fn nginx_menolak_konfigurasi_yang_sengaja_dirusak() {
    let Some(nginx) = folder_nginx() else {
        println!("dilewati: LARASAN_NGINX_ROOT tidak diset (di luar CI)");
        return;
    };

    let root = std::env::temp_dir().join(format!("larasan-nginx-rusak-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (root, conf) = siapkan(&root, &nginx);

    // Direktif yang tidak ada di nginx, di dalam blok http, tempat server block
    // situs berada. Kalau nginx menerima ini, pemeriksaannya tidak berarti.
    let isi = std::fs::read_to_string(&conf).expect("baca conf");
    let rusak = format!("{isi}\nini_bukan_direktif_nginx on;\n");
    std::fs::write(&conf, rusak).expect("tulis conf rusak");

    let (ok, keluaran) = periksa(&nginx, &root, &conf);
    assert!(
        !ok,
        "nginx MENERIMA konfigurasi yang sengaja dirusak; pemeriksaan ini tidak menguji apa pun.\n{keluaran}"
    );

    let _ = std::fs::remove_dir_all(&root);
}
