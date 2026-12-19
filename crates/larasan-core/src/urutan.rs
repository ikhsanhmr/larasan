//! Nomor urut perintah layanan.
//!
//! B-30 memindahkan pekerjaan layanan ke tugas latar. Satu efek sampingnya:
//! urutan tugas yang mengambil kunci engine bukan lagi urutan klik pengguna,
//! jadi Start yang ditekan sesudah Stop bisa berjalan lebih dulu. Aturan di
//! sini yang menutupnya: setiap permintaan membawa nomor urut naik, nomor
//! tertinggi yang pernah diterima dicatat, dan permintaan dengan nomor lebih
//! lama dibuang tanpa dijalankan.
//!
//! Aturannya sengaja tidak mengunci UI: permintaan tetap berjalan bersamaan,
//! hanya yang sudah kedaluwarsa yang tidak dikerjakan.

/// Nomor urut permintaan layanan yang diterima.
#[derive(Debug, Clone, Default)]
pub struct Urutan {
    terakhir: u64,
}

impl Urutan {
    pub fn baru() -> Self {
        Self { terakhir: 0 }
    }

    /// Menerima permintaan dengan nomor ini kalau belum ada yang lebih baru.
    ///
    /// Hasil `false` berarti permintaan ini sudah kedaluwarsa: pengguna sudah
    /// menekan perintah lain sesudahnya, jadi permintaan ini tidak boleh
    /// mengubah keadaan lagi.
    pub fn terima(&mut self, urutan: u64) -> bool {
        if urutan < self.terakhir {
            return false;
        }
        self.terakhir = urutan;
        true
    }

    /// Nomor tertinggi yang sudah diterima. 0 berarti belum ada permintaan.
    pub fn terakhir(&self) -> u64 {
        self.terakhir
    }
}

#[cfg(test)]
mod tests {
    use super::Urutan;

    /// Perintah terakhir yang ditekan pengguna yang menang, juga ketika tugas
    /// latar menjalankannya dalam urutan terbalik.
    #[test]
    fn perintah_dengan_nomor_lebih_lama_dibuang() {
        let mut urutan = Urutan::baru();
        // Stop (nomor 2) mengambil kunci engine lebih dulu daripada Start (1).
        assert!(urutan.terima(2), "perintah pertama yang datang diterima");
        assert!(
            !urutan.terima(1),
            "perintah dengan nomor lebih lama harus dibuang, bukan dijalankan"
        );
        assert_eq!(urutan.terakhir(), 2);

        // Urutan yang wajar: nomor naik, semuanya diterima.
        let mut naik = Urutan::baru();
        for nomor in 1..=5 {
            assert!(naik.terima(nomor), "nomor {nomor} harus diterima");
        }
        assert_eq!(naik.terakhir(), 5);
    }

    /// Keadaan akhir mengikuti perintah terakhir, bukan perintah yang lebih
    /// dulu mengambil kunci. Disimulasikan dengan dua permintaan yang datang
    /// terbalik.
    #[test]
    fn keadaan_akhir_mengikuti_perintah_terakhir() {
        let mut urutan = Urutan::baru();
        let mut menyala = false;
        // Pengguna menekan Start lalu Stop. Stop kebetulan berjalan lebih dulu.
        let permintaan = [(1u64, true), (2u64, false)];
        for (nomor, jadi_menyala) in [permintaan[1], permintaan[0]] {
            if urutan.terima(nomor) {
                menyala = jadi_menyala;
            }
        }
        assert!(
            !menyala,
            "klik terakhir adalah Stop, jadi keadaan akhirnya harus berhenti"
        );
    }
}
