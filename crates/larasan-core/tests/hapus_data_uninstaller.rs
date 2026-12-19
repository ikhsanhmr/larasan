//! Kotak "Delete app data" harus menyebutkan apa yang akan dihapus SEBELUM
//! dicentang, dan yang dihapus harus mencakup data aplikasi Larasan sendiri
//! (state, sertifikat situs, log), bukan hanya folder WebView2.
//!
//! Daftar di halaman konfirmasi tidak bisa dihitung dari Rust saat itu (NSIS
//! yang menggambar halamannya), jadi uji ini menjaga dua hal: teksnya ada di
//! halaman konfirmasi, dan penghapusan sungguhannya lewat `--hapus-data` yang
//! daftarnya dihitung dari folder data salinan ini. Bukti perilakunya hanya
//! bisa datang dari build installer di Windows.

use std::path::{Path, PathBuf};

fn akar() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn baca(relatif: &str) -> String {
    let berkas = akar().join(relatif);
    std::fs::read_to_string(&berkas)
        .unwrap_or_else(|err| panic!("baca {}: {err}", berkas.display()))
}

#[test]
fn daftar_hapus_tampil_di_halaman_konfirmasi_sebelum_dicentang() {
    let nsi = baca("src-tauri/nsis/installer.nsi");
    let teks = nsi
        .find("MUI_UNCONFIRMPAGE_TEXT_TOP")
        .expect("halaman konfirmasi harus memuat daftar apa yang dihapus");
    let halaman = nsi
        .find("!insertmacro MUI_UNPAGE_CONFIRM")
        .expect("halaman konfirmasi harus dipasang");
    assert!(
        teks < halaman,
        "daftar harus didefinisikan sebelum halaman konfirmasi dipasang"
    );
    let baris = nsi[teks..halaman].to_string();
    for wajib in [
        "$APPDATA\\Larasan",
        "Documents\\Larasan\\www",
        "certificates",
        "mkcert",
        "$TEMP",
    ] {
        assert!(
            baris.contains(wajib),
            "daftar yang dibaca pengguna harus menyebut {wajib}: {baris}"
        );
    }
    assert!(
        baris.contains("If you tick Delete app data"),
        "daftar harus jelas hanya berlaku kalau kotaknya dicentang"
    );
}

#[test]
fn penghapusan_data_lewat_aplikasi_di_dalam_kotak() {
    let hooks = baca("src-tauri/installer-hooks.nsh");
    let kotak = hooks
        .find("${If} $DeleteAppDataCheckboxState = 1")
        .expect("hook harus membaca kotak Delete app data");
    let panggil = hooks
        .find("--hapus-data")
        .expect("penghapusan harus lewat aplikasi, yang menghitung folder data salinan ini");
    assert!(kotak < panggil, "panggilan harus di dalam blok kotaknya");
    let label = hooks
        .find("larasan_hapus_selesai:")
        .expect("blok kotak harus punya label selesai");
    assert!(
        panggil < label,
        "panggilan --hapus-data harus di dalam blok, bukan sesudahnya"
    );
    assert!(
        hooks.contains("RmDir /r \"$APPDATA\\Larasan\""),
        "harus ada jalan terakhir untuk folder data baku kalau aplikasinya sudah tidak ada"
    );
}

#[test]
fn template_masih_menghapus_data_webview2() {
    // Kotak itu dulu hanya menghapus folder BUNDLEID (data WebView2). Itu tetap
    // perlu, tetapi bukan lagi satu-satunya yang dihapus.
    let nsi = baca("src-tauri/nsis/installer.nsi");
    assert!(
        nsi.contains("RmDir /r \"$APPDATA\\${BUNDLEID}\""),
        "data WebView2 aplikasi tetap dibersihkan"
    );
}
