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
    // Folder data pengguna hanya boleh dihapus di dalam blok kotak
    // "Delete app data", dan hanya sebagai jalan terakhir kalau aplikasinya
    // sudah tidak ada (jalur normal memakai --hapus-data, yang menghitung
    // folder data yang benar-benar dipakai salinan ini).
    let (awal, akhir) = blok_hapus_data(&hooks);
    for baris in hooks.lines() {
        let isi = baris.trim_start();
        if !(isi.starts_with("RmDir") || isi.starts_with("RMDir")) {
            continue;
        }
        if !baris.contains("$APPDATA\\Larasan") {
            continue;
        }
        let offset = baris.as_ptr() as usize - hooks.as_ptr() as usize;
        assert!(
            offset >= awal && offset <= akhir,
            "folder data pengguna hanya boleh dihapus di blok Delete app data: {baris}"
        );
    }
    assert!(
        hooks.contains("--hapus-data"),
        "jalur normal kotak Delete app data harus lewat aplikasi, bukan RmDir buta"
    );
}

/// Baris NSIS tidak boleh berakhir dengan `$` diikuti akhir baris.
///
/// NSIS membaca `$` sebagai awal escape, jadi `$` yang menempel di akhir baris
/// membuat string dianggap tidak ditutup dan makensis gagal: "unterminated
/// string parsing line". Pemisah baris di dalam string harus ditulis sebagai
/// $\r$\n di baris yang sama, bukan baris baru sungguhan.
#[test]
fn hook_nsis_tidak_memakai_baris_baru_di_dalam_string() {
    let hooks = baca("src-tauri/installer-hooks.nsh");
    assert!(
        !hooks.contains('\r'),
        "hook tidak boleh memuat karakter CR sungguhan"
    );
    for (nomor, baris) in hooks.lines().enumerate() {
        let tanpa_spasi = baris.trim_end();
        assert!(
            !tanpa_spasi.ends_with('$'),
            "baris {} berakhir dengan '$', dan itu membuat string tidak ditutup: {tanpa_spasi}",
            nomor + 1
        );
        let isi = baris.trim_start();
        if isi.starts_with(';') || isi.is_empty() {
            continue;
        }
        let kutip = baris.matches('"').count();
        assert!(
            kutip % 2 == 0,
            "baris {} membuka string tanpa menutupnya di baris yang sama: {baris}",
            nomor + 1
        );
    }
}

/// Batas blok kotak "Delete app data" di dalam hook: dari syarat kotaknya
/// sampai label selesainya.
fn blok_hapus_data(hooks: &str) -> (usize, usize) {
    let awal = hooks
        .find("${If} $DeleteAppDataCheckboxState = 1")
        .expect("blok kotak Delete app data harus ada di hook");
    let akhir = hooks[awal..]
        .find("larasan_hapus_selesai:")
        .map(|offset| awal + offset)
        .expect("blok Delete app data harus punya label selesai");
    (awal, akhir)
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
        if !baris.contains("$APPDATA") && !baris.contains("$PROFILE") {
            continue;
        }
        // Satu-satunya pengecualian: blok kotak "Delete app data", yang hanya
        // berjalan kalau pengguna mencentangnya, dan yang daftarnya sudah
        // ditampilkan lebih dulu di halaman konfirmasi.
        let (awal, akhir) = blok_hapus_data(&hooks);
        let offset = baris.as_ptr() as usize - hooks.as_ptr() as usize;
        assert!(
            offset >= awal && offset <= akhir,
            "hook tidak boleh menghapus di folder pengguna di luar blok Delete app data: {baris}"
        );
    }
    // Daftar IZIN, bukan daftar larangan. Perbandingan jalur persis dulu
    // meloloskan apa pun yang lebih dalam dari folder pengguna
    // (Documents\Larasan, Desktop, OneDrive\Dokumen), jadi syaratnya sekarang
    // dua-duanya wajib: folder pemasangan berada di bawah folder aplikasi
    // pengguna atau Program Files, DAN nama folder terakhirnya sama dengan
    // nama produk.
    for awalan in ["$LOCALAPPDATA", "$PROGRAMFILES", "$PROGRAMFILES64"] {
        assert!(
            hooks.contains(&format!("$R5 == \"{awalan}\\")),
            "hook harus menuntut folder pemasangan berada di bawah {awalan}"
        );
    }
    assert!(
        hooks.contains("StrCpy $R5 $INSTDIR $R2"),
        "hook harus membandingkan awalan jalur, bukan jalur persis"
    );
    assert!(
        hooks.contains("StrCpy $R7 $INSTDIR \"\" $R1")
            && hooks.contains("$R7 == \"${PRODUCTNAME}\""),
        "hook harus menuntut nama folder terakhir sama dengan nama produk"
    );
    assert!(
        hooks.contains("\"${PRODUCTNAME}\" != \"\""),
        "hook harus menolak menghapus kalau nama produk kosong"
    );
    assert!(
        !hooks.contains("$INSTDIR == \"$APPDATA\"") && !hooks.contains("$INSTDIR == \"$PROFILE\""),
        "daftar larangan jalur persis tidak boleh kembali"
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
