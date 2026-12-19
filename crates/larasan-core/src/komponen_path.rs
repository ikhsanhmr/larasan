//! PATH untuk proses yang dijalankan Larasan.
//!
//! Larasan memasang Node.js, Python, dan PHP ke folder `bin/<komponen>/<versi>`
//! miliknya sendiri. Proses yang dijalankannya (terminal, service dari
//! Procfile, Composer) harus menemukan biner itu tanpa menyentuh PATH sistem
//! pengguna.
//!
//! PATH dihitung setiap kali dipakai, bukan disimpan saat aplikasi dibuka:
//! komponen yang dipasang belakangan langsung ikut, dan komponen yang dicopot
//! tidak meninggalkan folder yang sudah tidak ada.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::paths::Layout;

/// Nama biner yang menandai sebuah folder sebagai folder bin komponen.
///
/// Node dan Python mengekstrak isi arsipnya ke satu subfolder, PHP tidak, jadi
/// foldernya dicari satu tingkat. Nama tanpa `.exe` ikut diperiksa supaya uji
/// di Linux memakai biner tiruan yang sama.
const BINER: [&str; 6] = ["node.exe", "node", "python.exe", "python", "php.exe", "php"];

fn berisi_biner(dir: &std::path::Path) -> bool {
    BINER.iter().any(|nama| dir.join(nama).is_file())
}

/// Folder bin satu komponen yang benar-benar ada di disk.
///
/// `None` kalau versinya belum terpasang atau foldernya sudah tidak ada, jadi
/// PATH tidak pernah memuat folder yang hilang.
pub fn folder_bin_komponen(layout: &Layout, id: &str, versi: &str) -> Option<PathBuf> {
    let dasar = layout.component_version_dir(id, versi);
    if !dasar.is_dir() {
        return None;
    }
    if berisi_biner(&dasar) {
        return Some(dasar);
    }
    // Satu tingkat lagi: arsip Node dan Python berisi satu folder pembungkus.
    let mut isi: Vec<PathBuf> = std::fs::read_dir(&dasar)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && berisi_biner(path))
        .collect();
    isi.sort();
    if isi.len() == 1 {
        return isi.pop();
    }
    None
}

/// PATH baru untuk proses Larasan: folder komponen di depan, PATH yang sedang
/// berlaku di belakang.
///
/// `None` kalau tidak ada satu komponen pun yang terpasang, supaya pemanggil
/// tidak menimpa PATH dengan nilai yang sama.
pub fn path_dengan_komponen(layout: &Layout, komponen: &[(String, String)]) -> Option<OsString> {
    let folder: Vec<PathBuf> = komponen
        .iter()
        .filter_map(|(id, versi)| folder_bin_komponen(layout, id, versi))
        .collect();
    if folder.is_empty() {
        return None;
    }
    let asal = std::env::var_os("PATH");
    Some(gabung(asal.as_deref(), &folder))
}

/// Menggabungkan PATH lama dengan folder tambahan di depannya.
pub fn gabung(asal: Option<&OsStr>, tambahan: &[PathBuf]) -> OsString {
    let mut semua: Vec<PathBuf> = tambahan.to_vec();
    if let Some(asal) = asal {
        semua.extend(std::env::split_paths(asal));
    }
    std::env::join_paths(semua).unwrap_or_else(|_| {
        // Nama folder yang memuat pemisah PATH tidak mungkin digabung; yang
        // penting prosesnya tetap mendapat PATH yang sah.
        asal.map(|nilai| nilai.to_os_string()).unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_uji(dir: &std::path::Path) -> Layout {
        let layout = Layout::new(dir);
        layout.ensure().expect("ensure");
        layout
    }

    fn tulis_biner(path: &std::path::Path) {
        std::fs::create_dir_all(path.parent().expect("induk")).expect("folder");
        std::fs::write(path, "#!/bin/sh\n").expect("tulis biner");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[test]
    fn folder_bin_ditemukan_untuk_biner_di_akar_dan_di_subfolder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());

        // PHP: biner langsung di folder versi.
        let php = layout.component_version_dir("php", "8.3.14");
        tulis_biner(&php.join("php.exe"));
        assert_eq!(folder_bin_komponen(&layout, "php", "8.3.14"), Some(php));

        // Node: biner di dalam satu subfolder pembungkus, seperti isi arsipnya.
        let node = layout.component_version_dir("node", "22.11.0");
        tulis_biner(&node.join("node-v22.11.0-win-x64").join("node.exe"));
        assert_eq!(
            folder_bin_komponen(&layout, "node", "22.11.0"),
            Some(node.join("node-v22.11.0-win-x64"))
        );

        // Versi yang tidak terpasang tidak menghasilkan folder.
        assert_eq!(folder_bin_komponen(&layout, "python", "3.12.0"), None);
    }

    #[test]
    fn path_komponen_di_depan_dan_tanpa_folder_yang_hilang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let node = layout.component_version_dir("node", "22.11.0");
        tulis_biner(&node.join("node.exe"));

        let path = path_dengan_komponen(
            &layout,
            &[
                ("node".to_string(), "22.11.0".to_string()),
                ("python".to_string(), "3.12.0".to_string()),
            ],
        )
        .expect("node terpasang");
        let bagian: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(
            bagian.first(),
            Some(&node),
            "folder komponen harus di depan"
        );
        assert!(
            !bagian.iter().any(|satu| satu.ends_with("python/3.12.0")),
            "folder komponen yang tidak terpasang tidak boleh masuk PATH"
        );

        // Tanpa komponen terpasang, PATH tidak ditimpa.
        assert!(path_dengan_komponen(&layout, &[]).is_none());

        // Sesudah komponennya dicopot, folder itu hilang dari PATH.
        std::fs::remove_dir_all(&node).expect("copot node");
        assert!(
            path_dengan_komponen(&layout, &[("node".to_string(), "22.11.0".to_string())]).is_none()
        );
    }
}
