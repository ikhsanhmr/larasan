//! Penjaga folder pemasangan di uninstaller harus menolak jalur yang memuat
//! ".." dan memeriksa jalur yang sudah dinormalkan.
//!
//! Tanpa itu, $INSTDIR seperti C:\Users\bob\AppData\Local\..\Roaming\Larasan
//! lolos pemeriksaan teks (awalnya cocok dengan $LOCALAPPDATA) padahal Windows
//! menormalkannya menjadi %APPDATA%\Larasan, yaitu folder data pengguna.
//!
//! Berkas NSIS tidak bisa dijalankan di mesin Linux, jadi uji ini memeriksa
//! urutan dan isi berkasnya. Bukti perilakunya hanya bisa datang dari build
//! installer di Windows.

use std::path::{Path, PathBuf};

fn hooks() -> String {
    let akar = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let berkas: PathBuf = akar.join("src-tauri").join("installer-hooks.nsh");
    std::fs::read_to_string(&berkas)
        .unwrap_or_else(|err| panic!("baca {}: {err}", berkas.display()))
}

#[test]
fn penjaga_installdir_menolak_titik_titik_dan_menormalkan_jalur() {
    let isi = hooks();
    let titik = isi
        .find("larasan_cari_titik_titik:")
        .expect("penolakan \"..\" harus ada di penjaga uninstaller");
    let normal = isi
        .find("${GetFullPathName} $INSTDIR $R4")
        .expect("jalur harus dinormalkan dengan GetFullPathName");
    let izin = isi
        .find("StrLen $R2 \"$LOCALAPPDATA\\\"")
        .expect("pemeriksaan izin $LOCALAPPDATA harus ada");
    assert!(
        titik < normal,
        "penolakan \"..\" harus diperiksa sebelum penormalan jalur"
    );
    assert!(
        normal < izin,
        "penormalan jalur harus terjadi sebelum syarat izin diperiksa"
    );
    assert!(
        isi.contains("StrCpy $INSTDIR $R4"),
        "hasil penormalan harus dipakai sebagai $INSTDIR"
    );
}
