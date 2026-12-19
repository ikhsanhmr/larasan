//! Satu sumber kebenaran untuk nomor versi.
//!
//! About pernah menampilkan 0.1.13 pada bundel sesudah v0.1.14, karena UI
//! membaca angka yang ditulis terpisah di ui/package.json. Uji ini merah kalau
//! salah satu tempat menyimpang dari versi biner, jadi rilis berikutnya tidak
//! bisa mengulanginya tanpa ada yang gagal lebih dulu.

use std::path::{Path, PathBuf};

/// Versi biner: yang benar-benar dicetak aplikasi ini.
const VERSI_BINER: &str = env!("CARGO_PKG_VERSION");

fn akar_repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("akar repo")
}

fn baca(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// Versi dari blok `[workspace.package]` atau `[package]` sebuah Cargo.toml.
fn versi_cargo(teks: &str) -> Option<String> {
    let mut di_bagian = false;
    for baris in teks.lines() {
        let rapi = baris.trim();
        if rapi.starts_with('[') {
            di_bagian = rapi == "[workspace.package]" || rapi == "[package]";
            continue;
        }
        if di_bagian {
            if let Some(sisa) = rapi.strip_prefix("version") {
                let sisa = sisa.trim_start();
                // `version.workspace = true`: versinya ikut workspace.
                if sisa.starts_with(".workspace") {
                    return Some("workspace".to_string());
                }
                if let Some(nilai) = sisa.strip_prefix('=') {
                    let nilai = nilai.trim();
                    // `version.workspace = true`: versinya ikut workspace, dan
                    // itu sudah diperiksa lewat Cargo.toml akar.
                    if nilai.starts_with("true") {
                        return Some("workspace".to_string());
                    }
                    return Some(nilai.trim_matches('"').to_string());
                }
            }
        }
    }
    None
}

fn versi_json(teks: &str) -> Option<String> {
    // Cukup untuk satu kunci "version" tingkat atas.
    for baris in teks.lines() {
        let rapi = baris.trim();
        if let Some(sisa) = rapi.strip_prefix("\"version\"") {
            let sisa = sisa.trim_start();
            if let Some(nilai) = sisa.strip_prefix(':') {
                return Some(
                    nilai
                        .trim()
                        .trim_matches(|c| c == '"' || c == ',')
                        .to_string(),
                );
            }
        }
    }
    None
}

/// Satu tempat yang menyebut nomor versi: nama untuk laporan, berkasnya, dan
/// cara membacanya.
type Tempat = (&'static str, PathBuf, fn(&str) -> Option<String>);

fn versi_ts(teks: &str) -> Option<String> {
    for baris in teks.lines() {
        let rapi = baris.trim();
        if let Some(sisa) = rapi.strip_prefix("export const VERSION") {
            if let Some(nilai) = sisa.split('"').nth(1) {
                return Some(nilai.to_string());
            }
        }
    }
    None
}

#[test]
fn versi_about_sama_dengan_versi_biner() {
    let akar = akar_repo();
    let mut menyimpang: Vec<String> = Vec::new();

    let tempat: Vec<Tempat> = vec![
        ("Cargo.toml akar", akar.join("Cargo.toml"), versi_cargo),
        (
            "crates/larasan-core/Cargo.toml",
            akar.join("crates/larasan-core/Cargo.toml"),
            versi_cargo,
        ),
        (
            "src-tauri/Cargo.toml",
            akar.join("src-tauri/Cargo.toml"),
            versi_cargo,
        ),
        (
            "src-tauri/tauri.conf.json",
            akar.join("src-tauri/tauri.conf.json"),
            versi_json,
        ),
        ("ui/package.json", akar.join("ui/package.json"), versi_json),
        (
            "ui/src/version.ts",
            akar.join("ui/src/version.ts"),
            versi_ts,
        ),
    ];

    for (nama, path, ambil) in tempat {
        let teks = baca(&path);
        match ambil(&teks) {
            Some(versi) if versi == VERSI_BINER || versi == "workspace" => {}
            Some(versi) => menyimpang.push(format!("{nama} menulis {versi}")),
            None => menyimpang.push(format!("{nama} tidak menyebut versi sama sekali")),
        }
    }

    assert!(
        menyimpang.is_empty(),
        "nomor versi harus sama dengan versi biner {VERSI_BINER}: {}",
        menyimpang.join(", ")
    );
}
