//! Pesan galat jalur pembaruan yang bisa ditindaklanjuti pengguna.
//!
//! Plugin pembaruan meneruskan galat sistem apa adanya: "There is not enough
//! space on the disk. (os error 112)". Kalimat itu benar, tetapi tidak
//! menyebut apa yang harus dilakukan, jadi pengguna hanya melihat unduhan
//! gagal tanpa tahu sebabnya. Modul ini memetakan ruang penyimpanan habis
//! menjadi satu kalimat beserta tindakannya, dan membiarkan galat lain apa
//! adanya supaya penyebab aslinya tidak hilang.
//!
//! Larasan hanya terbit untuk Windows, jadi kode galat yang dikenali adalah
//! kode Windows: 112 (ERROR_DISK_FULL) dan 39 (ERROR_HANDLE_DISK_FULL).
//! `io::ErrorKind::StorageFull` dipakai lebih dulu karena Rust sudah
//! menerjemahkan kedua kode itu ke sana.

use std::io;

const ERROR_DISK_FULL: i32 = 112;
const ERROR_HANDLE_DISK_FULL: i32 = 39;

/// Potongan teks galat yang menandakan cakram penuh. Teks plugin tidak selalu
/// membawa kode galat, dan pesan sistem Windows muncul dalam beberapa bentuk
/// ("There is not enough space on the disk."), jadi bentuk teksnya ikut
/// dikenali.
const PENANDA_PENUH: [&str; 8] = [
    "no space left on device",
    "not enough space",
    "insufficient disk space",
    "the disk is full",
    "disk penuh",
    "storagefull",
    "os error 112",
    "os error 39",
];

/// Apakah galat ini berarti ruang penyimpanan habis.
pub fn ruang_penuh_io(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::StorageFull {
        return true;
    }
    if matches!(
        err.raw_os_error(),
        Some(ERROR_DISK_FULL) | Some(ERROR_HANDLE_DISK_FULL)
    ) {
        return true;
    }
    ruang_penuh_teks(&err.to_string())
}

/// Apakah teks galat (mis. `to_string()` galat plugin) berarti ruang
/// penyimpanan habis.
pub fn ruang_penuh_teks(teks: &str) -> bool {
    let kecil = teks.to_ascii_lowercase();
    PENANDA_PENUH.iter().any(|penanda| kecil.contains(penanda))
}

/// Kalimat untuk ruang penyimpanan habis. `butuh` adalah ukuran berkas yang
/// sedang ditulis, kalau diketahui: angkanya memberi tahu pengguna seberapa
/// banyak ruang yang harus dikosongkan.
pub fn pesan_ruang_penuh(butuh: Option<u64>) -> String {
    match butuh {
        Some(ukuran) if ukuran > 0 => format!(
            "Ruang penyimpanan habis. Unduhan ini berukuran sekitar {}; kosongkan ruang di drive tempat Larasan menyimpan datanya, lalu coba lagi.",
            format_ukuran(ukuran)
        ),
        _ => "Ruang penyimpanan habis. Kosongkan ruang di drive tempat Larasan menyimpan datanya, lalu coba lagi."
            .to_string(),
    }
}

/// Galat unduhan atau pemasangan yang siap ditampilkan: ruang penyimpanan
/// habis dipetakan, galat lain dikembalikan apa adanya.
pub fn pesan_galat_io(err: &io::Error, butuh: Option<u64>) -> String {
    if ruang_penuh_io(err) {
        pesan_ruang_penuh(butuh)
    } else {
        err.to_string()
    }
}

/// Sama seperti `pesan_galat_io`, untuk galat yang sampai sebagai teks
/// (galat plugin pembaruan tidak bisa dibuat ulang di sini).
pub fn pesan_galat_teks(teks: &str, butuh: Option<u64>) -> String {
    if ruang_penuh_teks(teks) {
        pesan_ruang_penuh(butuh)
    } else {
        teks.to_string()
    }
}

/// Menyimpan unduhan dengan galat yang sudah dipetakan.
///
/// Penulisnya diserahkan pemanggil supaya jalur penyimpanan yang gagal karena
/// cakram penuh bisa diuji tanpa mengisi cakram sungguhan.
pub fn simpan_dengan_pesan<F>(tulis: F, butuh: u64) -> Result<(), String>
where
    F: FnOnce() -> io::Result<()>,
{
    tulis().map_err(|err| pesan_galat_io(&err, Some(butuh)))
}

/// Ukuran berkas dalam satuan yang mudah dibaca, dibulatkan ke atas: ukuran
/// yang disebut tidak boleh lebih kecil daripada yang sebenarnya.
pub fn format_ukuran(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    let (satuan, nama) = if bytes >= GIB {
        (GIB, "GB")
    } else if bytes >= MIB {
        (MIB, "MB")
    } else if bytes >= KIB {
        (KIB, "KB")
    } else {
        (1, "byte")
    };
    let nilai = bytes.div_ceil(satuan);
    format!("{nilai} {nama}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Galat ENOSPC dari penyimpan menghasilkan pesan hasil pemetaan, bukan
    /// teks mentah galatnya. Uji ini merah kalau pemetaan dilepas dan pesan
    /// plugin dikembalikan apa adanya.
    #[test]
    fn penyimpan_palsu_yang_penuh_memberi_pesan_petakan() {
        let hasil = simpan_dengan_pesan(
            || Err(io::Error::from(io::ErrorKind::StorageFull)),
            8 * 1024 * 1024,
        );
        let pesan = hasil.expect_err("harus gagal");
        assert_eq!(pesan, pesan_ruang_penuh(Some(8 * 1024 * 1024)));
        assert!(
            pesan.contains("Ruang penyimpanan habis"),
            "pesan harus menyebut sebabnya: {pesan}"
        );
        assert!(
            pesan.contains("kosongkan ruang"),
            "pesan harus menyebut tindakannya: {pesan}"
        );
        assert!(
            pesan.contains("8 MB"),
            "pesan harus menyebut berapa yang perlu dikosongkan: {pesan}"
        );
        // Teks mentah galat tidak boleh lolos.
        assert!(!pesan.contains("StorageFull"), "teks mentah lolos: {pesan}");
        assert!(!pesan.contains("os error"), "teks mentah lolos: {pesan}");
    }

    /// Kode galat Windows dikenali walau `kind()` bukan StorageFull: galat
    /// yang datang sebagai `raw_os_error` saja tetap dipetakan.
    #[test]
    fn kode_galat_windows_dikenali() {
        for kode in [ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL] {
            let err = io::Error::from_raw_os_error(kode);
            assert!(
                ruang_penuh_io(&err),
                "kode {kode} harus terbaca sebagai cakram penuh"
            );
            assert_eq!(
                pesan_galat_io(&err, None),
                pesan_ruang_penuh(None),
                "kode {kode} harus dipetakan"
            );
        }
    }

    /// Teks plugin pembaruan ("There is not enough space on the disk. (os
    /// error 112)") ikut dipetakan, karena galat plugin sampai sebagai teks.
    #[test]
    fn teks_plugin_tentang_cakram_penuh_dipetakan() {
        for teks in [
            "There is not enough space on the disk. (os error 112)",
            "No space left on device (os error 28)",
            "failed to download: insufficient disk space",
            "The disk is full.",
        ] {
            let pesan = pesan_galat_teks(teks, Some(1536));
            assert_eq!(pesan, pesan_ruang_penuh(Some(1536)), "teks: {teks}");
            assert!(
                !pesan.contains("os error") && !pesan.to_ascii_lowercase().contains("disk is full"),
                "teks mentah lolos untuk {teks}: {pesan}"
            );
        }
    }

    /// Galat yang bukan ruang penuh tidak boleh ditelan: penyebab aslinya
    /// harus tetap terbaca.
    #[test]
    fn galat_lain_dibiarkan_apa_adanya() {
        let err = io::Error::new(io::ErrorKind::PermissionDenied, "akses ditolak");
        let pesan = pesan_galat_io(&err, Some(1024));
        assert!(
            pesan.contains("akses ditolak"),
            "penyebab asli harus tetap ada: {pesan}"
        );
        assert!(!pesan.contains("Ruang penyimpanan habis"));
        assert_eq!(
            pesan_galat_teks("signature verification failed", None),
            "signature verification failed"
        );
        // Penyimpan yang berhasil tetap berhasil.
        assert!(simpan_dengan_pesan(|| Ok(()), 0).is_ok());
    }

    #[test]
    fn ukuran_dibulatkan_ke_atas() {
        assert_eq!(format_ukuran(0), "0 byte");
        assert_eq!(format_ukuran(900), "900 byte");
        assert_eq!(format_ukuran(1024), "1 KB");
        assert_eq!(format_ukuran(1025), "2 KB");
        assert_eq!(format_ukuran(8 * 1024 * 1024), "8 MB");
        assert_eq!(format_ukuran(8 * 1024 * 1024 + 1), "9 MB");
        assert_eq!(format_ukuran(3 * 1024 * 1024 * 1024), "3 GB");
    }
}
