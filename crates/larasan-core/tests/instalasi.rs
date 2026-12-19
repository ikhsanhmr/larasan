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
    assert!(
        hooks.contains("RMDir /r \"$INSTDIR\\bin\""),
        "folder program bin harus ikut dibersihkan"
    );
    assert!(
        !hooks.contains("RMDir /r \"$PROFILE") && !hooks.contains("Delete \"$PROFILE"),
        "hook tidak boleh menghapus folder proyek pengguna"
    );
    // Vhost buatan pengguna dan salinan bertanggalnya ada di etc/vhosts, dan
    // tidak pernah disalin ke folder data. Menghapus etc/ berarti menghapus
    // satu-satunya salinannya, jadi folder itu harus dibiarkan.
    assert!(
        !hooks.contains("RMDir /r \"$INSTDIR\\etc\""),
        "etc/ tidak boleh dihapus: salinan vhost pengguna ada di dalamnya"
    );
    assert!(
        hooks.contains("etc\\vhosts"),
        "pesan pencopotan harus menyebut lokasi vhost dan salinannya"
    );
    assert!(
        !hooks.contains("$APPDATA\\Larasan\""),
        "hook tidak boleh menghapus folder data pengguna"
    );
}
