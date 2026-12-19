//! Pencabutan CA lokal mkcert saat pencopotan: berkas NSIS-nya harus
//! memanggil aplikasi, menjaga pembaruan, dan menyebut CA terpisah dari
//! sertifikat situs.
//!
//! Aturannya sendiri diuji di `larasan_core::copot`. Berkas NSIS tidak bisa
//! dijalankan di mesin Linux, jadi uji ini memeriksa isi berkasnya: bahwa
//! panggilannya ada, bahwa panggilan itu tidak berjalan saat pembaruan, dan
//! bahwa pesan yang dibaca pengguna membedakan CA di trust store Windows dari
//! berkas sertifikat situs. Bukti perilakunya hanya bisa datang dari build
//! installer di Windows.

use std::path::{Path, PathBuf};

fn hooks() -> String {
    let akar = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let berkas: PathBuf = akar.join("src-tauri").join("installer-hooks.nsh");
    std::fs::read_to_string(&berkas)
        .unwrap_or_else(|err| panic!("baca {}: {err}", berkas.display()))
}

/// Isi satu makro NSIS, dari `!macro <nama>` sampai `!macroend` berikutnya.
fn makro(isi: &str, nama: &str) -> String {
    let awal = isi
        .find(&format!("!macro {nama}"))
        .unwrap_or_else(|| panic!("makro {nama} harus ada"));
    let sesudah = &isi[awal..];
    let akhir = sesudah
        .find("!macroend")
        .expect("setiap makro ditutup !macroend");
    sesudah[..akhir].to_string()
}

#[test]
fn ca_dicabut_lewat_aplikasi_sebelum_berkas_program_dihapus() {
    let isi = hooks();
    let pra = makro(&isi, "NSIS_HOOK_PREUNINSTALL");
    let panggil = pra
        .find("--cabut-ca")
        .expect("PREUNINSTALL harus memanggil aplikasi dengan --cabut-ca");
    let pesan = pra
        .find("MessageBox MB_OK \"Larasan keeps your work")
        .expect("pesan PREUNINSTALL harus tetap ada");
    assert!(
        panggil < pesan,
        "pencabutan harus terjadi sebelum pesan, dan selalu sebelum uninstaller \
         menghapus $INSTDIR\\bin tempat mkcert berada"
    );
    assert!(
        pra.contains("ExecWait"),
        "pencabutan harus ditunggu; kalau tidak, berkas mkcert bisa terhapus \
         saat mkcert -uninstall masih berjalan"
    );
    assert!(
        pra.contains("$INSTDIR\\${MAINBINARYNAME}.exe"),
        "yang dipanggil harus aplikasi di folder pemasangan ini, bukan path lain"
    );
}

#[test]
fn pencabutan_tidak_berjalan_saat_pembaruan() {
    // Pembaruan menjalankan uninstaller lama dengan $UpdateMode = 1. Mencabut
    // CA di tengah pembaruan mematikan HTTPS semua situs sampai CA dipasang
    // ulang.
    let isi = hooks();
    let pra = makro(&isi, "NSIS_HOOK_PREUNINSTALL");
    let penjaga = pra
        .find("${If} $UpdateMode <> 1")
        .expect("PREUNINSTALL harus menjaga $UpdateMode");
    let panggil = pra.find("--cabut-ca").expect("panggilan harus ada");
    assert!(
        penjaga < panggil,
        "penjaga pembaruan harus diperiksa sebelum CA dicabut"
    );
}

#[test]
fn kode_keluar_salinan_lain_dibedakan_dari_gagal() {
    // CA dipakai bersama semua salinan Larasan di mesin. Kalau salinan lain
    // masih ada, CA dibiarkan dan uninstaller mencatatnya sebagai dilewati,
    // bukan sebagai kegagalan yang memunculkan kalimat cara mencabut.
    let isi = hooks();
    let pra = makro(&isi, "NSIS_HOOK_PREUNINSTALL");
    let gagal = pra
        .find("$R0 == 1")
        .expect("kode 1 harus dibaca sebagai kegagalan");
    let dilewati = pra
        .find("$R0 == 3")
        .expect("kode 3 harus dibaca sebagai sengaja dibiarkan");
    assert!(gagal < dilewati, "urutan pembacaan kode keluar berubah");
    assert!(
        pra.contains("another copy of Larasan is installed"),
        "log harus menyebut sebab CA dibiarkan"
    );
}

#[test]
fn pesan_membedakan_ca_trust_store_dari_sertifikat_situs() {
    let isi = hooks();
    let pra = makro(&isi, "NSIS_HOOK_PREUNINSTALL");
    assert!(
        pra.contains("local certificate authority"),
        "pesan harus menyebut CA lokal"
    );
    assert!(
        pra.contains("mkcert -install"),
        "pesan harus menyebut cara CA itu dipasang"
    );
    assert!(
        pra.contains("$APPDATA\\Larasan\\certs"),
        "pesan harus menyebut tempat sertifikat situs"
    );
    assert!(
        pra.contains("They stay unless you ticked Delete app data"),
        "pesan harus menyebut bahwa sertifikat situs hanya hilang bersama data aplikasi"
    );
}

#[test]
fn kegagalan_mencabut_memberi_satu_kalimat_cara_manual() {
    let isi = hooks();
    let pasca = makro(&isi, "NSIS_HOOK_POSTUNINSTALL");
    assert!(
        pasca.contains("$LarasanCaGagal == \"1\""),
        "kalimat manual hanya muncul kalau pencabutan gagal"
    );
    assert!(
        pasca.contains("certmgr.msc"),
        "kalimat manual harus menyebut tempat mencabutnya sendiri"
    );
    assert!(
        pasca.contains("Trusted Root Certification Authorities"),
        "kalimat manual harus menyebut lokasi CA di trust store"
    );
    assert!(
        pasca.matches("MessageBox").count() >= 1,
        "kalimat manual ditampilkan di akhir pencopotan"
    );
}

#[test]
fn kotak_pesan_tetap_aman_untuk_pencopotan_senyap() {
    // Tanpa /SD, "uninstall.exe /S" menunggu klik yang tidak akan datang.
    let isi = hooks();
    for nama in ["NSIS_HOOK_PREUNINSTALL", "NSIS_HOOK_POSTUNINSTALL"] {
        let bagian = makro(&isi, nama);
        let kotak: Vec<&str> = bagian
            .lines()
            .filter(|baris| baris.contains("MessageBox"))
            .collect();
        assert!(!kotak.is_empty(), "{nama} harus punya kotak pesan");
        for baris in kotak {
            assert!(
                baris.contains("/SD IDOK"),
                "setiap MessageBox di {nama} harus punya /SD IDOK: {baris}"
            );
        }
    }
}

#[test]
fn blok_hosts_dibuang_saat_copot_sebelum_berkas_program_dihapus() {
    // Nomor 2 antrean: nama situs tidak boleh terus menunjuk ke mesin lokal
    // padahal Apache-nya sudah tidak ada.
    let isi = hooks();
    let pra = makro(&isi, "NSIS_HOOK_PREUNINSTALL");
    let panggil = pra
        .find("--copot-hosts")
        .expect("PREUNINSTALL harus memanggil aplikasi dengan --copot-hosts");
    let pesan = pra
        .find("MessageBox MB_OK \"Larasan keeps your work")
        .expect("pesan PREUNINSTALL harus tetap ada");
    assert!(
        panggil < pesan,
        "pembuangan blok hosts harus terjadi sebelum pesan, dan selalu sebelum \
         aplikasi dihapus dari $INSTDIR"
    );
    assert!(
        pra.contains("ExecWait '\"$INSTDIR\\${MAINBINARYNAME}.exe\" --copot-hosts'"),
        "panggilan hosts harus ditunggu, seperti panggilan CA"
    );
}

#[test]
fn kegagalan_membuang_blok_hosts_diberitahukan_di_akhir() {
    // Tanpa Administrator berkas hosts tidak bisa ditulis. Pengguna harus tahu
    // nama situsnya masih tercantum, bukan dibiarkan menebak.
    let isi = hooks();
    let pasca = makro(&isi, "NSIS_HOOK_POSTUNINSTALL");
    assert!(
        pasca.contains("$LarasanHostsGagal == \"1\""),
        "kalimat hosts hanya muncul kalau pembuangannya gagal"
    );
    assert!(
        pasca.contains("drivers\\etc\\hosts"),
        "kalimat hosts harus menunjuk berkas yang harus disunting sendiri"
    );
}
