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
///
/// Sidik SHA-256 ditulis di berkas sebelahnya. Berkas tanpa sidik tidak akan
/// pernah dipakai lagi: lebih baik mengunduh ulang daripada memasang berkas
/// yang tidak bisa diperiksa.
pub fn simpan_unduhan(data: &Path, versi: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = folder_unduhan(data);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(nama_unduhan(versi));
    std::fs::write(&path, bytes)?;
    // Sidik ditulis sesudah berkasnya. Kalau gagal, berkasnya dibuang: berkas
    // tanpa sidik tidak akan pernah dipakai lagi, dan menyisakannya hanya
    // membuat folder data berisi sampah.
    if let Err(err) = std::fs::write(sidik_path(&path), sidik(bytes)) {
        let _ = std::fs::remove_file(&path);
        return Err(err);
    }
    // Unduhan baru berarti percobaan baru: catatan "versi ini sudah gagal
    // dipasang" untuk versi yang sama tidak berlaku lagi, karena berkasnya
    // sekarang berbeda. Tanpa ini versi itu tetap diblokir walaupun berkas
    // penggantinya sudah benar.
    if baca_percobaan(data).as_deref() == Some(versi) {
        let _ = lupakan_percobaan(data);
    }
    Ok(path)
}

/// Berkas sidik untuk satu berkas unduhan.
fn sidik_path(path: &Path) -> PathBuf {
    path.with_extension("update.sha256")
}

/// SHA-256 heksadesimal dari isi berkas unduhan.
fn sidik(isi: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(isi);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Membaca unduhan yang tersimpan untuk satu versi, kalau ada, ukurannya
/// cocok, DAN sidiknya masih sama dengan yang tercatat.
///
/// Tanpa pemeriksaan sidik, berkas setengah jadi (mis. disk penuh saat
/// menyimpan) dipakai lagi, pemasangan gagal, lalu versi itu diblokir sebagai
/// "sudah pernah gagal". Sidik membuat berkas seperti itu diunduh ulang.
pub fn baca_unduhan(data: &Path, versi: &str, ukuran: Option<u64>) -> Option<Vec<u8>> {
    let path = folder_unduhan(data).join(nama_unduhan(versi));
    let isi = std::fs::read(&path).ok()?;
    if let Some(harap) = ukuran {
        if isi.len() as u64 != harap {
            return None;
        }
    }
    let tercatat = std::fs::read_to_string(sidik_path(&path)).ok()?;
    if tercatat.trim() != sidik(&isi) {
        return None;
    }
    Some(isi)
}

/// Nama berkas catatan percobaan pemasangan yang gagal.
pub const ATTEMPT_FILE: &str = "update-attempt.json";

fn percobaan_path(data: &Path) -> PathBuf {
    data.join(ATTEMPT_FILE)
}

/// Versi yang pemasangan otomatisnya sudah gagal, kalau ada.
///
/// Berkas catatan ini hanya **petunjuk**, bukan syarat: berkas yang rusak,
/// tidak terbaca, atau tidak bisa ditulis berarti "tidak ada catatan".
pub fn baca_percobaan(data: &Path) -> Option<String> {
    let text = std::fs::read_to_string(percobaan_path(data)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["version"].as_str().map(|versi| versi.to_string())
}

/// Mencatat bahwa satu versi gagal dipasang, supaya tidak dicoba berulang.
pub fn tulis_percobaan(data: &Path, versi: &str, alasan: &str) -> std::io::Result<()> {
    let value = serde_json::json!({
        "version": versi,
        "at": crate::state::timestamp_utc_iso(),
        "reason": alasan,
    });
    let text = serde_json::to_string_pretty(&value)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    std::fs::create_dir_all(data)?;
    std::fs::write(percobaan_path(data), text)
}

/// Melepas blokir satu versi, sehingga pemasangan dicoba lagi.
///
/// Ini jalan keluar untuk keadaan "versi ini tidak dicoba lagi karena
/// percobaan sebelumnya gagal": tanpa berkas catatan, percobaan berikutnya
/// berjalan seperti biasa. Menghapus berkas yang tidak ada bukan galat.
pub fn lupakan_percobaan(data: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(percobaan_path(data)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Menghapus unduhan tersimpan selain versi yang diberikan.
pub fn bersihkan_unduhan_lain(data: &Path, versi: &str) {
    let dir = folder_unduhan(data);
    let simpan = nama_unduhan(versi);
    let simpan_sidik = format!("{simpan}.sha256");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let nama = entry.file_name().to_string_lossy().to_string();
        // Sidik milik versi yang disimpan ikut dipertahankan: tanpa itu berkas
        // unduhan yang masih dipakai kehilangan sidiknya dan dianggap tidak
        // bisa dipercaya.
        if nama == simpan || nama == simpan_sidik {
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

    /// Berkas unduhan yang isinya berubah tidak boleh dipakai lagi: pemasangan
    /// dengan berkas rusak gagal, dan versi itu lalu diblokir selamanya.
    #[test]
    fn unduhan_tersimpan_yang_isinya_berubah_tidak_dipakai() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let path = simpan_unduhan(&data, "0.2.0", b"asli").expect("simpan");
        assert!(baca_unduhan(&data, "0.2.0", None).is_some());
        std::fs::write(&path, b"rusak").expect("ubah isi");
        assert_eq!(
            baca_unduhan(&data, "0.2.0", None),
            None,
            "isi yang berubah harus ditolak, bukan dipakai untuk memasang"
        );
    }

    /// Berkas tanpa sidik (dari versi Larasan yang belum menulisnya) juga tidak
    /// dipercaya: lebih baik mengunduh ulang daripada memasang berkas yang
    /// tidak bisa diperiksa.
    #[test]
    fn unduhan_tanpa_sidik_tidak_dipercaya() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let path = simpan_unduhan(&data, "0.2.0", b"asli").expect("simpan");
        std::fs::remove_file(sidik_path(&path)).expect("hapus sidik");
        assert_eq!(baca_unduhan(&data, "0.2.0", None), None);
    }

    /// Versi yang diblokir karena percobaan pemasangan gagal harus bisa
    /// dilepaskan lagi. Tanpa ini pengguna terjebak di versi lama walaupun
    /// berkasnya sudah benar.
    #[test]
    fn percobaan_gagal_bisa_dilupakan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).expect("folder data");
        tulis_percobaan(&data, "0.2.0", "gagal memasang").expect("tulis percobaan");
        assert_eq!(baca_percobaan(&data).as_deref(), Some("0.2.0"));
        lupakan_percobaan(&data).expect("hapus catatan");
        assert_eq!(
            baca_percobaan(&data),
            None,
            "catatan percobaan harus hilang"
        );
    }

    /// Unduhan baru untuk versi yang sebelumnya gagal dipasang harus membuat
    /// versi itu bisa dicoba lagi: catatan percobaan dilepas, dan berkas yang
    /// tersedia adalah berkas yang baru.
    #[test]
    fn unduhan_baru_membuat_versi_bisa_dicoba_lagi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).expect("folder data");
        tulis_percobaan(&data, "0.2.0", "pemasangan gagal").expect("tulis percobaan");
        assert_eq!(baca_percobaan(&data).as_deref(), Some("0.2.0"));

        simpan_unduhan(&data, "0.2.0", b"berkas baru").expect("simpan");

        assert_eq!(
            baca_percobaan(&data),
            None,
            "unduhan baru berarti percobaan baru, bukan versi yang tetap diblokir"
        );
        assert_eq!(
            baca_unduhan(&data, "0.2.0", None).as_deref(),
            Some(&b"berkas baru"[..]),
            "berkas yang akan dipasang adalah unduhan yang baru"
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
