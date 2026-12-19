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

/// Setiap macro FileFunc yang dipakai di hook wajib punya `!insertmacro`.
///
/// FileFunc.nsh memang di-include templat Tauri, tetapi macro di dalamnya
/// tidak otomatis tersedia. Tanpa baris insert, NSIS berhenti dengan
/// "Invalid command" saat installer dibangun - dan build itu tidak jalan di
/// Linux, jadi hanya uji teks inilah yang bisa menangkapnya sebelum CI.
/// Include FileFunc harus ada di berkas hook, sebelum insertmacro pertama.
///
/// Memeriksa `!insertmacro` saja tidak cukup: build installer sempat gagal
/// dengan "!insertmacro: macro named GetFullPathName not found" karena skrip
/// yang dihasilkan Tauri memuat berkas hook sebelum FileFunc tersedia.
/// Urutan di skrip hasil generate tidak bisa dijamin dari templat, jadi
/// berkas hook wajib membawa include-nya sendiri - dan include itu harus
/// datang sebelum macro pertama dipakai. FileFunc.nsh punya penjaga include,
/// jadi include kedua dari templat tidak menggandakan apa pun.
#[test]
fn include_filefunc_ada_di_berkas_hook_sebelum_insertmacro_pertama() {
    let hook = hooks();
    let include = hook.find("!include FileFunc.nsh").expect(
        "berkas hook harus meng-include FileFunc sendiri; urutan di skrip hasil generate tidak bisa diandalkan",
    );
    let insert_pertama = hook
        .find("!insertmacro GetFullPathName")
        .expect("hook harus meng-insert GetFullPathName");
    assert!(
        include < insert_pertama,
        "include FileFunc harus datang sebelum insertmacro pertama"
    );
}

#[test]
fn setiap_macro_filefunc_yang_dipakai_sudah_di_insert() {
    let isi = hooks();
    let mut hilang: Vec<&str> = Vec::new();
    for nama in MACRO_FILEFUNC {
        if !isi.contains(&format!("${{{nama}}}")) {
            continue;
        }
        let dideklarasikan = isi.lines().any(|baris| {
            let baris = baris.trim();
            match baris.strip_prefix("!insertmacro") {
                Some(sisa) => sisa.split_whitespace().next() == Some(nama),
                None => false,
            }
        });
        if !dideklarasikan {
            hilang.push(nama);
        }
    }
    assert!(
        hilang.is_empty(),
        "macro FileFunc dipakai tetapi tidak di-insert (installer akan gagal dibangun): {hilang:?}"
    );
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
