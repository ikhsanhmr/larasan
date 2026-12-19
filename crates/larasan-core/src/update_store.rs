//! Berkas unduhan pembaruan yang disimpan di folder data.
//!
//! B-21: unduhan pembaruan dulu hanya ada di memori, jadi kalau pemasangan
//! gagal pengguna harus mengunduh ulang dari nol. Berkasnya sekarang ditulis
//! ke `<data>/updates/` begitu unduhan selesai, dan percobaan berikutnya
//! memakai berkas itu. Modul ini hanya mengurus berkasnya; pengunduhan dan
//! pemasangan ada di lapisan Tauri.

use std::path::{Path, PathBuf};

/// Folder tempat unduhan pembaruan disimpan.
pub fn folder_unduhan(data: &Path) -> PathBuf {
    data.join("updates")
}

/// Nama berkas unduhan untuk satu versi. Versi dibersihkan dari karakter yang
/// tidak sah sebagai nama berkas, jadi versi dari server tidak bisa dipakai
/// untuk menulis di luar folder unduhan.
pub fn nama_unduhan(versi: &str) -> String {
    let bersih: String = versi
        .chars()
        .map(|huruf| {
            if huruf.is_ascii_alphanumeric() || huruf == '.' || huruf == '-' {
                huruf
            } else {
                '_'
            }
        })
        .collect();
    format!("larasan-{bersih}.update")
}

/// Menyimpan unduhan ke folder data dan mengembalikan jalurnya.
pub fn simpan_unduhan(data: &Path, versi: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = folder_unduhan(data);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(nama_unduhan(versi));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Membaca unduhan yang tersimpan untuk satu versi, kalau ada dan ukurannya
/// cocok. Berkas yang ukurannya tidak cocok diabaikan: unduhan separuh jadi
/// tidak boleh dipasang.
pub fn baca_unduhan(data: &Path, versi: &str, ukuran: Option<u64>) -> Option<Vec<u8>> {
    let path = folder_unduhan(data).join(nama_unduhan(versi));
    let isi = std::fs::read(&path).ok()?;
    if let Some(harap) = ukuran {
        if isi.len() as u64 != harap {
            return None;
        }
    }
    Some(isi)
}

/// Menghapus unduhan tersimpan selain versi yang diberikan.
pub fn bersihkan_unduhan_lain(data: &Path, versi: &str) {
    let dir = folder_unduhan(data);
    let simpan = nama_unduhan(versi);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let nama = entry.file_name().to_string_lossy().to_string();
        if nama == simpan {
            continue;
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B-21: unduhan yang tersimpan dipakai lagi, dan berkas versi lain
    /// dibersihkan. Uji ini merah kalau penyimpanan kembali ke memori saja.
    #[test]
    fn unduhan_tersimpan_dan_dibaca_lagi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let isi = b"installer bytes";
        let path = simpan_unduhan(&data, "0.2.0", isi).expect("simpan");
        assert!(
            path.starts_with(folder_unduhan(&data)),
            "harus di folder data"
        );
        assert_eq!(
            baca_unduhan(&data, "0.2.0", Some(isi.len() as u64)),
            Some(isi.to_vec())
        );
        // Ukuran yang tidak cocok diabaikan: unduhan separuh jadi.
        assert_eq!(
            baca_unduhan(&data, "0.2.0", Some(isi.len() as u64 + 1)),
            None
        );
        // Versi lain tidak ditemukan.
        assert_eq!(baca_unduhan(&data, "0.1.9", None), None);
    }

    #[test]
    fn unduhan_versi_lama_dibersihkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        simpan_unduhan(&data, "0.1.9", b"lama").expect("simpan lama");
        simpan_unduhan(&data, "0.2.0", b"baru").expect("simpan baru");
        bersihkan_unduhan_lain(&data, "0.2.0");
        assert!(baca_unduhan(&data, "0.2.0", None).is_some());
        assert!(
            baca_unduhan(&data, "0.1.9", None).is_none(),
            "unduhan versi lama harus dihapus"
        );
    }

    /// Versi dari server tidak boleh dipakai untuk menulis di luar folder
    /// unduhan.
    #[test]
    fn nama_unduhan_tidak_bisa_keluar_dari_folder() {
        for versi in ["../evil", "..\\evil", "0.2.0/../x", "0.2.0:stream"] {
            let nama = nama_unduhan(versi);
            // Pemisah jalur tidak boleh ada sama sekali: satu-satunya cara
            // sebuah nama berkas keluar dari foldernya. Titik boleh, karena
            // versi memang memuatnya (0.2.0).
            assert!(
                !nama.contains('/') && !nama.contains('\\') && !nama.starts_with('.'),
                "nama berkas untuk versi {versi:?} tidak sah: {nama}"
            );
            // Jalur uji memakai bentuk POSIX supaya tes ini juga berjalan di
            // Linux; yang diperiksa adalah bahwa nama berkas tidak membawa
            // pemisah jalur, bukan bentuk jalur Windows.
            let dasar = std::path::Path::new("/tmp/data");
            assert!(
                folder_unduhan(dasar).join(&nama).parent() == Some(&folder_unduhan(dasar)),
                "berkas harus tetap di folder unduhan: {nama}"
            );
        }
    }
}
