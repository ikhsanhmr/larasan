#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(message) = larasan_lib::run() {
        eprintln!("Larasan gagal dijalankan: {message}");
        std::process::exit(1);
    }
}
