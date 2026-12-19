//! Mode pencopotan yang dipanggil uninstaller.
//!
//! Uninstaller NSIS tidak bisa dijalankan di mesin pengembangan, jadi ia tidak
//! berisi aturan apa pun: ia memanggil aplikasi ini dengan satu argumen dan
//! membaca kode keluarnya. Aturannya ada di `larasan_core::copot` dan diuji
//! di sana.
//!
//! Kode keluar yang dibaca uninstaller:
//!   0  selesai, atau tidak ada yang perlu dicabut
//!   1  gagal; pengguna diberi satu kalimat berisi cara mencabut sendiri
//!   3  sengaja dibiarkan karena masih ada salinan Larasan lain

use larasan_core::copot::{self, PenjalanSistem};

pub const SELESAI: i32 = 0;
pub const GAGAL: i32 = 1;
pub const SALINAN_LAIN: i32 = 3;

/// Menjalankan mode pencopotan kalau argumennya ada.
///
/// `None` berarti bukan mode pencopotan, dan aplikasi berjalan seperti biasa.
/// Dipanggil sebelum Tauri dibuka: pada pencopotan tidak boleh ada jendela yang
/// menunggu pengguna.
pub fn jalankan_dari_argumen<I: Iterator<Item = String>>(args: I) -> Option<i32> {
    let args: Vec<String> = args.collect();
    if args.iter().any(|arg| arg == "--cabut-ca") {
        return Some(cabut_ca());
    }
    if args.iter().any(|arg| arg == "--copot-hosts") {
        return Some(copot_hosts());
    }
    if args.iter().any(|arg| arg == "--hapus-data") {
        return Some(hapus_data());
    }
    None
}

/// Kotak "Delete app data": menghapus data aplikasi seperti yang dijanjikan
/// daftar di halaman konfirmasi uninstaller.
///
/// Daftar dan penghapusannya sama-sama dari `larasan_core::copot`, jadi yang
/// dijanjikan tidak bisa berbeda dari yang dihapus. Dipanggil dari
/// PREUNINSTALL, selagi berkas aplikasi masih ada.
fn hapus_data() -> i32 {
    let layout = match larasan_core::Layout::discover() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!(
                "Larasan: the data folder could not be found, so app data was not deleted: {err}"
            );
            return GAGAL;
        }
    };
    let state = larasan_core::State::load(&layout.state_file()).unwrap_or_default();
    let hasil = copot::hapus_data(&layout, &state);
    for baris in &hasil.catatan {
        catat(&layout, &format!("uninstall: delete app data: {baris}"));
    }
    if hasil.berhasil {
        SELESAI
    } else {
        GAGAL
    }
}

/// Membuang blok hosts milik salinan ini.
///
/// Blok itu tidak boleh ditinggal: nama situs akan terus menunjuk ke mesin
/// lokal padahal Apache-nya sudah tidak ada, dan pengguna melihat situs yang
/// tidak bisa dibuka tanpa tahu sebabnya. Yang dibuang hanya blok dengan
/// identitas yang tercatat di state; blok salinan lain dan baris pengguna
/// dibiarkan byte demi byte.
fn copot_hosts() -> i32 {
    let layout = match larasan_core::Layout::discover() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!(
                "Larasan: the data folder could not be found, so the hosts file was not touched: {err}"
            );
            return GAGAL;
        }
    };
    let state = match larasan_core::State::load(&layout.state_file()) {
        Ok(state) => state,
        Err(err) => {
            catat(
                &layout,
                &format!("the saved settings could not be read, so the hosts block was left in place: {err}"),
            );
            return GAGAL;
        }
    };
    let path = state
        .settings
        .hosts_path
        .clone()
        .unwrap_or_else(larasan_core::platform::default_hosts_path);
    let hasil = copot::copot_hosts(&path, state.hosts_identitas.as_deref());
    for baris in &hasil.catatan {
        catat(&layout, &format!("uninstall: {baris}"));
    }
    if hasil.berhasil {
        SELESAI
    } else {
        GAGAL
    }
}

fn cabut_ca() -> i32 {
    let layout = match larasan_core::Layout::discover() {
        Ok(layout) => layout,
        Err(err) => {
            // Tanpa folder data tidak ada penanda, dan tanpa penanda Larasan
            // tidak punya hak mencabut CA apa pun. Gagal di sini berarti
            // uninstaller menampilkan kalimat cara mencabut sendiri.
            eprintln!(
                "Larasan: the data folder could not be found, so the local certificate authority was not revoked: {err}"
            );
            return GAGAL;
        }
    };
    // State yang tidak terbaca dibaca sebagai state kosong: itu sama dengan
    // "tidak ada penanda", jadi CA dibiarkan dan pengguna diberi tahu caranya.
    let state = match larasan_core::State::load(&layout.state_file()) {
        Ok(state) => state,
        Err(err) => {
            catat(
                &layout,
                &format!("the saved settings could not be read, so no certificate authority was revoked: {err}"),
            );
            return GAGAL;
        }
    };
    let mkcert = copot::cari_mkcert(&layout);
    let salinan = match std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|folder| folder.to_path_buf()))
    {
        Some(folder) => copot::salinan_lain_di_mesin(&folder),
        None => Vec::new(),
    };
    let hasil = copot::cabut(
        state.mkcert_ca.as_ref(),
        mkcert.as_deref(),
        &salinan,
        &PenjalanSistem,
    );
    for baris in &hasil.catatan {
        catat(&layout, &format!("uninstall: {baris}"));
    }
    if hasil.dilewati {
        SALINAN_LAIN
    } else if hasil.berhasil {
        SELESAI
    } else {
        GAGAL
    }
}

/// Menulis satu baris ke log Larasan. Dipakai supaya kegagalan pencabutan
/// tetap bisa diperiksa sesudah folder pemasangan hilang.
fn catat(layout: &larasan_core::Layout, pesan: &str) {
    larasan_core::cleanup::catat(layout, pesan);
}
