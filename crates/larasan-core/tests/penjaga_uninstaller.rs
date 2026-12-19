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

/// Macro FileFunc yang dikenal. Daftarnya sengaja tetap: macro baru yang
/// dipakai tanpa di-insert harus menambah namanya di sini, dan itu keputusan
/// yang terlihat di diff.
const MACRO_FILEFUNC: [&str; 12] = [
    "GetFullPathName",
    "GetParent",
    "GetFileName",
    "GetRoot",
    "GetTempFileName",
    "GetSize",
    "GetDrives",
    "GetTime",
    "GetFileVersion",
    "GetExeName",
    "GetExePath",
    "GetOptions",
];

/// Berkas hook tidak boleh memakai macro FileFunc sama sekali.
///
/// Berkas hook dimuat di dalam badan macro NSIS. Definisi macro FileFunc yang
/// di-include dari dalam hook masuk ke lingkup yang salah, dan build installer
/// gagal dengan "macro named GetFullPathName not found" - itulah yang terjadi
/// pada tiga percobaan berturut-turut. Karena normalisasi jalur di hook bisa
/// dikerjakan dengan instruksi NSIS biasa (StrCpy, StrCmp, StrLen, IntCmp),
/// ketergantungan itu dihapus, dan uji ini menjaganya tetap begitu: satu macro
/// FileFunc yang muncul lagi di hook membuat uji ini merah.
#[test]
fn hook_tidak_memakai_macro_filefunc() {
    let isi = hooks();
    let dipakai: Vec<&str> = MACRO_FILEFUNC
        .iter()
        .copied()
        .filter(|nama| isi.contains(&format!("${{{nama}}}")))
        .collect();
    assert!(
        dipakai.is_empty(),
        "hook memakai macro FileFunc {dipakai:?}; macro itu tidak tersedia di lingkup hook, pakai instruksi NSIS biasa"
    );
}

#[test]
fn penjaga_installdir_menolak_titik_titik_dan_menormalkan_jalur() {
    let isi = hooks();
    let titik = isi
        .find("larasan_cari_titik_titik:")
        .expect("penolakan \"..\" harus ada di penjaga uninstaller");
    // Penormalan jalur sekarang dikerjakan dengan instruksi NSIS biasa; label
    // ini penandanya, dan urutannya tetap harus sesudah penolakan ".." dan
    // sebelum pemeriksaan izin.
    let normal = isi
        .find("larasan_rapikan_akhiran:")
        .expect("jalur harus dirapikan sebelum pemeriksaan izin");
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
