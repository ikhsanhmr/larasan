//! Node.js dan Python: versi yang terpasang dan versi yang bisa dipasang.
//!
//! Keduanya bukan layanan: tidak ada yang menyala dan mati di blok Services.
//! Yang dibutuhkan pengguna adalah tahu versi mana yang ada, versi mana yang
//! bisa dipasang, dan memakai biner itu dari terminal Larasan. PATH untuk
//! proses sudah disusun `komponen_path`, jadi modul ini mengurus dua yang
//! pertama.
//!
//! Daftar versi diambil dari indeks resmi vendor, bukan dari daftar yang
//! ditulis di kode: nodejs.org menerbitkan `dist/index.json`, dan python.org
//! menerbitkan daftar folder versi di FTP-nya. Penguraiannya fungsi murni
//! supaya bisa diuji tanpa jaringan.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::download::Fetcher;
use crate::error::Result;
use crate::paths::Layout;

/// Indeks versi Node.js resmi.
pub const NODE_INDEX_URL: &str = "https://nodejs.org/dist/index.json";
/// Daftar folder versi Python di FTP resmi.
pub const PYTHON_INDEX_URL: &str = "https://www.python.org/ftp/python/";

/// Satu versi yang bisa dipasang.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersiRuntime {
    /// Nomor versi tanpa awalan `v`, mis. "22.11.0" atau "3.13.1".
    pub versi: String,
    pub url: String,
    /// Berkas checksum resmi vendor, kalau ada.
    pub checksum_url: Option<String>,
    /// Catatan yang perlu dilihat pengguna sebelum memasang versi ini.
    pub catatan: Option<String>,
}

/// Nama biner penanda untuk satu komponen.
fn biner(id: &str) -> &'static [&'static str] {
    match id {
        "node" => &["node.exe", "node"],
        "python" => &["python.exe", "python"],
        _ => &[],
    }
}

/// Folder bin satu versi yang benar-benar berisi programnya.
fn folder_bin(dasar: &Path, id: &str) -> Option<PathBuf> {
    let ada = |dir: &Path| biner(id).iter().any(|nama| dir.join(nama).is_file());
    if ada(dasar) {
        return Some(dasar.to_path_buf());
    }
    // Arsip Node dan Python berisi satu folder pembungkus.
    let mut isi: Vec<PathBuf> = std::fs::read_dir(dasar)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && ada(path))
        .collect();
    isi.sort();
    if isi.len() == 1 {
        return isi.pop();
    }
    None
}

/// Satu versi yang terpasang di mesin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terpasang {
    pub versi: String,
    /// Folder yang berisi programnya; inilah yang masuk PATH terminal.
    pub bin: PathBuf,
    /// Dipasang lewat Larasan, atau ditemukan di PATH mesin.
    pub sumber: Sumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sumber {
    Larasan,
    Sistem,
}

/// Versi yang terpasang lewat Larasan, terbaru lebih dulu.
///
/// Folder versi tanpa programnya tidak dihitung: itu sisa unduhan, dan
/// menawarkannya sebagai terpasang membuat terminal memakai folder kosong.
pub fn terpasang_larasan(layout: &Layout, id: &str) -> Vec<Terpasang> {
    let dasar = layout.component_dir(id);
    let mut hasil: Vec<Terpasang> = Vec::new();
    let entries = match std::fs::read_dir(&dasar) {
        Ok(entries) => entries,
        Err(_) => return hasil,
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if let Some(bin) = folder_bin(&dir, id) {
            hasil.push(Terpasang {
                versi: entry.file_name().to_string_lossy().to_string(),
                bin,
                sumber: Sumber::Larasan,
            });
        }
    }
    hasil.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
    hasil
}

/// Versi yang sudah ada di PATH mesin, di luar Larasan.
///
/// `path_var` diberikan pemanggil supaya bisa diuji tanpa bergantung pada PATH
/// mesin yang menjalankan tes.
pub fn terpasang_sistem(id: &str, path_var: &str) -> Option<Terpasang> {
    for nama in biner(id) {
        let Some(file) = crate::bootstrap::find_in_path(nama, path_var) else {
            continue;
        };
        let bin = Path::new(&file)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(&file));
        // Nomor versinya tidak ditebak dari nama berkas: yang bisa dipastikan
        // hanya bahwa programnya ada di PATH.
        return Some(Terpasang {
            versi: "system".to_string(),
            bin,
            sumber: Sumber::Sistem,
        });
    }
    None
}

/// Versi Node.js yang bisa dipasang, dari `dist/index.json`.
///
/// Hanya rilis yang benar-benar menyediakan arsip Windows x64: rilis lama
/// tidak punya `win-x64-zip`, dan menawarkannya berarti tautan yang mati.
pub fn parse_node_index(json: &str) -> Vec<VersiRuntime> {
    #[derive(Deserialize)]
    struct Rilis {
        version: String,
        #[serde(default)]
        files: Vec<String>,
    }
    let rilis: Vec<Rilis> = match serde_json::from_str(json) {
        Ok(rilis) => rilis,
        Err(_) => return Vec::new(),
    };
    let mut hasil: Vec<VersiRuntime> = rilis
        .into_iter()
        .filter(|satu| satu.files.iter().any(|file| file == "win-x64-zip"))
        .filter_map(|satu| {
            let versi = satu.version.trim_start_matches('v').to_string();
            if versi.is_empty() {
                return None;
            }
            Some(VersiRuntime {
                url: format!("https://nodejs.org/dist/v{versi}/node-v{versi}-win-x64.zip"),
                checksum_url: Some(format!("https://nodejs.org/dist/v{versi}/SHASUMS256.txt")),
                catatan: None,
                versi,
            })
        })
        .collect();
    hasil.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
    hasil
}

/// Versi Python yang bisa dipasang, dari daftar folder FTP resmi.
///
/// python.org tidak menerbitkan berkas checksum untuk paket embeddable, jadi
/// `checksum_url` kosong dan catatannya menyebut bahwa checksum harus diisi
/// sendiri. Itu lebih jujur daripada menawarkan versi yang tidak bisa
/// diverifikasi tanpa memberi tahu.
pub fn parse_python_index(html: &str) -> Vec<VersiRuntime> {
    let mut hasil: Vec<VersiRuntime> = Vec::new();
    for bagian in html.split("href=\"").skip(1) {
        let nama: String = bagian.chars().take_while(|c| *c != '"').collect();
        let versi = nama.trim_end_matches('/');
        let angka: Vec<&str> = versi.split('.').collect();
        if angka.len() != 3
            || !angka
                .iter()
                .all(|bagian| !bagian.is_empty() && bagian.chars().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        if !versi.starts_with('3') {
            continue;
        }
        if hasil.iter().any(|satu| satu.versi == versi) {
            continue;
        }
        hasil.push(VersiRuntime {
            versi: versi.to_string(),
            url: format!(
                "https://www.python.org/ftp/python/{versi}/python-{versi}-embed-amd64.zip"
            ),
            checksum_url: None,
            catatan: Some(
                "python.org publishes no checksum file for the embeddable package, so paste its SHA256 before installing. The package has no pip."
                    .to_string(),
            ),
        });
    }
    hasil.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
    hasil
}

/// Mengambil daftar versi yang bisa dipasang dari indeks resmi vendor.
pub fn daftar_versi(id: &str, fetcher: &dyn Fetcher) -> Result<Vec<VersiRuntime>> {
    match id {
        "node" => {
            let teks = fetcher.fetch_text(NODE_INDEX_URL)?;
            Ok(parse_node_index(&teks))
        }
        "python" => {
            let teks = fetcher.fetch_text(PYTHON_INDEX_URL)?;
            Ok(parse_python_index(&teks))
        }
        other => Err(crate::error::Error::config(format!(
            "{other} is not a runtime with a version list"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_INDEX: &str = r#"[
      {"version":"v22.11.0","date":"2024-10-29","files":["aix-ppc64","linux-x64","win-x64-zip","win-x64-msi"]},
      {"version":"v20.18.1","date":"2024-11-20","files":["linux-x64","win-x64-zip"]},
      {"version":"v0.8.0","date":"2012-06-22","files":["linux-x64","win-x64-exe"]}
    ]"#;

    #[test]
    fn indeks_node_hanya_menawarkan_rilis_dengan_arsip_windows() {
        let daftar = parse_node_index(NODE_INDEX);
        let versi: Vec<&str> = daftar.iter().map(|satu| satu.versi.as_str()).collect();
        assert_eq!(versi, vec!["22.11.0", "20.18.1"]);
        assert_eq!(
            daftar[0].url,
            "https://nodejs.org/dist/v22.11.0/node-v22.11.0-win-x64.zip"
        );
        assert_eq!(
            daftar[0].checksum_url.as_deref(),
            Some("https://nodejs.org/dist/v22.11.0/SHASUMS256.txt")
        );
        assert!(parse_node_index("bukan json").is_empty());
    }

    #[test]
    fn indeks_python_mengambil_folder_versi_saja() {
        let html = r#"<a href="../">../</a>
            <a href="3.13.1/">3.13.1/</a>
            <a href="3.12.8/">3.12.8/</a>
            <a href="2.7.18/">2.7.18/</a>
            <a href="3.13.1-notes/">notes</a>
            <a href="src/">src/</a>"#;
        let daftar = parse_python_index(html);
        let versi: Vec<&str> = daftar.iter().map(|satu| satu.versi.as_str()).collect();
        assert_eq!(versi, vec!["3.13.1", "3.12.8"]);
        assert_eq!(
            daftar[0].url,
            "https://www.python.org/ftp/python/3.13.1/python-3.13.1-embed-amd64.zip"
        );
        assert!(
            daftar[0].checksum_url.is_none(),
            "python.org tidak punya berkas checksum untuk paket embed"
        );
        assert!(daftar[0]
            .catatan
            .as_deref()
            .unwrap_or_default()
            .contains("SHA256"));
    }

    #[test]
    fn versi_larasan_hanya_yang_punya_program() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let kosong = layout.component_dir("node").join("18.0.0");
        std::fs::create_dir_all(&kosong).expect("folder");
        assert!(
            terpasang_larasan(&layout, "node").is_empty(),
            "folder tanpa program bukan versi terpasang"
        );
        let node = layout.component_dir("node").join("22.11.0");
        std::fs::create_dir_all(node.join("node-v22.11.0-win-x64")).expect("folder");
        std::fs::write(node.join("node-v22.11.0-win-x64").join("node.exe"), "stub")
            .expect("program");
        let terpasang = terpasang_larasan(&layout, "node");
        assert_eq!(terpasang.len(), 1);
        assert_eq!(terpasang[0].versi, "22.11.0");
        assert_eq!(terpasang[0].sumber, Sumber::Larasan);
        assert!(terpasang[0].bin.ends_with("node-v22.11.0-win-x64"));
    }

    #[test]
    fn versi_sistem_ditemukan_dari_path_yang_diberikan() {
        let dir = crate::testutil::tempdir_aman();
        let bin = dir.path().join("Python312");
        std::fs::create_dir_all(&bin).expect("folder");
        std::fs::write(bin.join("python.exe"), "stub").expect("program");
        let path_var = bin.to_string_lossy().to_string();
        let sistem = terpasang_sistem("python", &path_var).expect("python di PATH");
        assert_eq!(sistem.sumber, Sumber::Sistem);
        assert_eq!(sistem.versi, "system");
        assert_eq!(sistem.bin, bin);
        assert!(
            terpasang_sistem("node", &path_var).is_none(),
            "node tidak ada di PATH itu"
        );
    }

    #[test]
    fn daftar_versi_menolak_komponen_yang_bukan_runtime() {
        struct TanpaJaringan;
        impl Fetcher for TanpaJaringan {
            fn fetch(&self, url: &str, _dest: &Path) -> Result<()> {
                Err(crate::error::Error::Download(format!(
                    "{url} tidak boleh diunduh"
                )))
            }
            fn fetch_text(&self, _url: &str) -> Result<String> {
                Ok(String::new())
            }
        }
        let pesan = daftar_versi("apache", &TanpaJaringan)
            .expect_err("apache bukan runtime")
            .to_string();
        assert!(pesan.contains("not a runtime"), "{pesan}");
    }
}
