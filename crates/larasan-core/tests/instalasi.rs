//! Penjaga berkas pemasangan.
//!
//! Berkas NSIS tidak bisa dikompilasi di mesin pengembangan Linux, jadi yang
//! dijaga di sini adalah isi yang menentukan perilaku pemasangan senyap dan
//! kebersihan pencopotan. Uji ini gagal kalau perbaikannya dicabut.

use std::path::{Path, PathBuf};

fn akar_proyek() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("akar proyek")
}

fn baca(jalur: &str) -> String {
    let path = akar_proyek().join(jalur);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("baca {}: {e}", path.display()))
}

/// P6: MessageBox "WebView2 gagal dipasang" wajib punya /SD.
///
/// Tanpa /SD, "setup.exe /S" menunggu tombol yang tidak akan pernah ditekan
/// kalau pembaruan WebView2 gagal. Template bawaan Tauri tidak punya /SD, jadi
/// template kustom di repo ini yang harus memuatnya.
#[test]
fn pesan_gagal_webview2_punya_default_silent() {
    let template = baca("src-tauri/nsis/installer.nsi");
    let baris = template
        .lines()
        .find(|baris| baris.contains("MessageBox") && baris.contains("webview2InstallError"))
        .unwrap_or_else(|| panic!("template harus memuat pesan webview2InstallError"));
    assert!(
        baris.contains("/SD"),
        "pesan gagal WebView2 harus punya /SD supaya pemasangan senyap tidak menggantung: {baris}"
    );
    assert!(
        template.contains("!include \"{{installer_hooks}}\""),
        "template harus tetap memuat hook installer"
    );
    let konfigurasi = baca("src-tauri/tauri.conf.json");
    assert!(
        konfigurasi.contains("\"template\": \"nsis/installer.nsi\""),
        "tauri.conf.json harus memakai template kustom ini"
    );
}

/// P2 dan P1: pencopotan membersihkan kunci registry dan berkas program.
#[test]
fn copot_membersihkan_kunci_registry_dan_berkas_program() {
    let hooks = baca("src-tauri/installer-hooks.nsh");
    assert!(
        hooks.contains("NSIS_HOOK_POSTUNINSTALL"),
        "hook pencopotan harus ada"
    );
    assert!(
        hooks.contains("DeleteRegKey SHCTX \"${MANUPRODUCTKEY}\""),
        "kunci InstallLocation harus dihapus tanpa menunggu kotak Delete app data"
    );
    assert!(
        hooks.contains("\"Installer Language\""),
        "nilai Installer Language harus ikut dihapus"
    );
    // Seluruh folder pemasangan dihapus, bukan hanya bin/: pemasangan di atas
    // versi lama meninggalkan berkas versi lama yang tidak dikenal uninstaller
    // baru, dan folder pemasangannya tetap ada sesudah copot.
    assert!(
        hooks.contains("RMDir /r \"$INSTDIR\""),
        "seluruh folder pemasangan harus dibersihkan"
    );
    assert!(
        !hooks.contains("RMDir /r \"$INSTDIR\\bin\""),
        "cukup satu RMDir untuk seluruh folder, bukan per subfolder"
    );
    assert!(
        !hooks.contains("RMDir /r \"$PROFILE") && !hooks.contains("Delete \"$PROFILE"),
        "hook tidak boleh menghapus folder proyek pengguna"
    );
    // Cadangan vhost sekarang ada di folder data, jadi etc/ ikut terhapus
    // bersama seluruh folder pemasangan.
    assert!(
        hooks.contains("RMDir /r \"$INSTDIR\""),
        "etc/ ikut terhapus bersama folder pemasangan; cadangan vhost ada di folder data"
    );
    assert!(
        hooks.contains("vhost-backup"),
        "pesan pencopotan harus menyebut lokasi cadangan vhost yang baru"
    );
    assert!(
        !hooks.contains("$APPDATA\\Larasan\""),
        "hook tidak boleh menghapus folder data pengguna"
    );
}

/// Berkas hook tidak boleh menghapus apa pun di folder pengguna, dan template
/// hanya boleh menghapus folder appdata di dalam blok kotak "Delete app data".
#[test]
fn copot_tidak_menyentuh_folder_pengguna() {
    let hooks = baca("src-tauri/installer-hooks.nsh");
    for baris in hooks.lines() {
        let baris = baris.trim();
        if !(baris.starts_with("RMDir")
            || baris.starts_with("RmDir")
            || baris.starts_with("Delete "))
        {
            continue;
        }
        assert!(
            !baris.contains("$APPDATA") && !baris.contains("$PROFILE"),
            "hook tidak boleh menghapus di folder pengguna: {baris}"
        );
    }
    assert!(
        hooks.contains("$INSTDIR == \"$APPDATA\"") && hooks.contains("$INSTDIR == \"$PROFILE\""),
        "hook harus menolak menghapus kalau folder pemasangan menunjuk folder pengguna"
    );
    // Dua syarat murah tambahan: nama produk tidak kosong, dan jalur punya
    // sekurangnya tiga pemisah, jadi akar drive dan folder tingkat satu tidak
    // pernah dihapus.
    assert!(
        hooks.contains("\"${PRODUCTNAME}\" == \"\""),
        "hook harus menolak menghapus kalau nama produk kosong"
    );
    assert!(
        hooks.contains("StrLen $R2 $INSTDIR") && hooks.contains("$R0 < 3"),
        "hook harus menghitung pemisah jalur dan menolak jalur dengan kurang dari tiga"
    );

    let template = baca("src-tauri/nsis/installer.nsi");
    let posisi_centang = template
        .find("${If} $DeleteAppDataCheckboxState = 1")
        .expect("template harus memuat blok kotak Delete app data");
    for pola in [
        "RmDir /r \"$APPDATA\\${BUNDLEID}\"",
        "RmDir /r \"$LOCALAPPDATA\\${BUNDLEID}\"",
    ] {
        let posisi = template
            .find(pola)
            .unwrap_or_else(|| panic!("template harus memuat {pola}"));
        assert!(
            posisi > posisi_centang,
            "{pola} harus berada di dalam blok Delete app data, bukan di luar"
        );
    }
}
