//! Halaman lisensi installer harus benar-benar ada dan memuat lisensi setiap
//! paket bawaan.
//!
//! Dulu `bundle.licenseFile` di tauri.conf.json kosong, jadi templat NSIS
//! melewati halaman lisensi sama sekali. Untuk Larasan itu bukan kosmetik:
//! Apache (Apache 2.0), PHP (PHP License 3.01), dan MariaDB (GPLv2) ikut
//! didistribusikan di installer.

use std::path::{Path, PathBuf};

fn akar_repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("akar repo")
}

#[test]
fn installer_menunjuk_berkas_lisensi_yang_ada_dan_lengkap() {
    let akar = akar_repo();
    let conf_path = akar.join("src-tauri").join("tauri.conf.json");
    let conf: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&conf_path).expect("baca tauri.conf.json"))
            .expect("tauri.conf.json harus JSON yang sah");

    let lisensi = conf
        .get("bundle")
        .and_then(|bundle| bundle.get("licenseFile"))
        .and_then(|nilai| nilai.as_str())
        .unwrap_or_default();
    assert!(
        !lisensi.trim().is_empty(),
        "bundle.licenseFile kosong: halaman lisensi akan dilewati installer"
    );

    // Path di tauri.conf.json relatif terhadap folder src-tauri.
    let berkas = akar.join("src-tauri").join(lisensi);
    let berkas = berkas
        .canonicalize()
        .unwrap_or_else(|err| panic!("berkas lisensi {} tidak ada: {err}", berkas.display()));
    let isi = std::fs::read_to_string(&berkas).expect("baca berkas lisensi");
    assert!(
        isi.len() > 10_000,
        "berkas lisensi terlalu pendek untuk memuat tiga lisensi: {} byte",
        isi.len()
    );
    for wajib in [
        "Apache License",
        "Version 2.0",
        "PHP License",
        "3.01",
        "GNU GENERAL PUBLIC LICENSE",
        "Version 2, June 1991",
    ] {
        assert!(
            isi.contains(wajib),
            "berkas lisensi harus memuat \"{wajib}\""
        );
    }
    assert!(
        isi.contains("archive.mariadb.org/mariadb-11.4.9/source/"),
        "sumber MariaDB versi yang didistribusikan harus disebut (GPLv2)"
    );
}
