//! SHA-256 arsip vendor untuk versi komponen yang didukung Larasan.
//!
//! Pemasangan ulang otomatis mengunduh arsip vendor lagi. Checksum yang
//! dicatat saat komponen dipasang dipakai lebih dulu; tabel ini adalah
//! cadangan untuk pemasangan yang dibuat Larasan versi lama, yang belum
//! mencatat checksum. Nilainya dihitung dari arsip vendor yang asli, dan
//! dibuktikan ulang di CI (tests/checksum_vendor.rs) supaya arsip vendor yang
//! berubah ketahuan dari tes, bukan dari pengguna.
//!
//! Menambah versi: unduh arsipnya dari URL katalog, hitung SHA-256, dan
//! tambahkan barisnya di sini. Tes CI akan memeriksa ulang.

/// Satu baris tabel: komponen, versi persis seperti di katalog, dan SHA-256
/// arsip unduhannya.
pub struct Bawaan {
    pub id: &'static str,
    pub version: &'static str,
    pub sha256: &'static str,
}

/// Versi yang checksum-nya ditanam di aplikasi.
///
/// Apache 2.4.72-261209: httpd-2.4.72-261209-Win64-VS18.zip dari
/// https://www.apachelounge.com/download/VS18/binaries/
/// PHP 8.4.29: php-8.4.29-nts-Win32-vs17-x64.zip dari
/// https://windows.php.net/downloads/releases/
pub const DAFTAR: &[Bawaan] = &[
    Bawaan {
        id: "apache",
        version: "2.4.72-261209",
        sha256: "12940ba85884332b3cbf6c0e3b03dd74819087df6bc42032b4105b7d847c61a2",
    },
    Bawaan {
        id: "php",
        version: "8.4.29",
        sha256: "ed349675f2a8d34dd19867285465ee594e24157c4969c1fe7538366892f0eaa6",
    },
    // PHP 8.3.14: arsipnya sudah dipindahkan windows.php.net ke
    // /downloads/releases/archives/, jadi URL katalog 404 dan download.rs
    // mencoba URL cadangan itu.
    Bawaan {
        id: "php",
        version: "8.3.14",
        sha256: "4377fb0c376e910af543efdd4c03cb2aefb14e7d1ae151d519ea6b377a946c6a",
    },
];

/// Checksum tertanam untuk komponen dan versi itu, kalau ada.
pub fn cari(id: &str, version: &str) -> Option<&'static str> {
    DAFTAR
        .iter()
        .find(|baris| baris.id == id && baris.version == version)
        .map(|baris| baris.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabel_menemukan_versi_yang_didukung() {
        assert!(cari("apache", "2.4.72-261209").is_some());
        assert!(cari("php", "8.4.29").is_some());
    }

    #[test]
    fn versi_lain_tidak_punya_checksum_tertanam() {
        assert_eq!(cari("apache", "2.4.62-260000"), None);
        assert_eq!(cari("php", "8.2.27"), None);
        assert_eq!(cari("ngrok", "3.30.0"), None);
    }

    #[test]
    fn setiap_baris_punya_hash_heksadesimal_64() {
        for baris in DAFTAR {
            assert_eq!(baris.sha256.len(), 64, "{} {}", baris.id, baris.version);
            assert!(
                baris.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                "{} {} bukan heksadesimal",
                baris.id,
                baris.version
            );
        }
    }
}
