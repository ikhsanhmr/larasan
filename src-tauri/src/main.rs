#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Mode pencopotan: dipanggil uninstaller SEBELUM berkas program dihapus,
    // karena `mkcert -uninstall` butuh program mkcert yang ada di folder
    // pemasangan. Tidak ada jendela yang dibuka di mode ini.
    if let Some(kode) = larasan_lib::copot::jalankan_dari_argumen(std::env::args().skip(1)) {
        std::process::exit(kode);
    }
    if let Err(message) = larasan_lib::run() {
        eprintln!("Larasan failed to start: {message}");
        std::process::exit(1);
    }
}
