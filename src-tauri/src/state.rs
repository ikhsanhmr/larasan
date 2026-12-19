//! State yang dibagi ke seluruh command Tauri.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use larasan_core::engine::Larasan;
use larasan_core::Layout;
use serde::Serialize;

/// Kegagalan "mulai dengan pengaturan bawaan".
///
/// L4: jalur ini memindahkan berkas state pengguna lebih dulu (quarantine),
/// baru membuka engine. Kalau langkah kedua gagal, "tidak ada yang berubah"
/// adalah kalimat yang salah, dan pengguna berhak tahu ke mana berkasnya
/// pergi. Karena itu nama berkas karantina ikut dikirim, bukan hanya pesan.
#[derive(Debug, Clone, Serialize)]
pub struct DefaultsError {
    pub message: String,
    /// Nama berkas tempat state lama dipindahkan, kalau pemindahan sudah
    /// terjadi sebelum kegagalan.
    pub quarantine: Option<String>,
}

impl DefaultsError {
    fn pesan(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            quarantine: None,
        }
    }
}

/// Salinan Larasan lain yang sedang berjalan, untuk keadaan 2 katalog.
#[derive(Debug, Clone, Serialize)]
pub struct Konflik {
    pub pid: u32,
    /// Jalur exe PEMEGANG kunci (K-07), bukan exe instance yang diblokir.
    pub exe: Option<String>,
    pub data: Option<String>,
    /// "larasan" kalau pemegangnya Larasan lain yang hidup, "program_lain"
    /// kalau berkas kunci dipegang program lain (K-02).
    pub alasan: String,
    /// Jalur berkas kunci, supaya jendela terblokir bisa menawarkan
    /// penghapusan sebagai jalan keluar.
    pub kunci: Option<String>,
}

/// State aplikasi. Bisa di-clone: isinya `Arc`, jadi perintah yang menjalankan
/// pekerjaan panjang di thread lain (mis. Composer) bisa memindahkan satu
/// salinan ke closure tanpa meminjam aplikasi.
#[derive(Clone)]
pub struct AppState {
    core: Arc<Mutex<Option<Larasan>>>,
    startup_error: Arc<Mutex<Option<String>>>,
    startup_notes: Arc<Mutex<Vec<String>>>,
    /// Apa yang boleh ditawarkan layar gagal buka untuk galat pembukaan ini.
    ///
    /// Tombol "mulai dengan pengaturan bawaan" hanya masuk akal kalau
    /// berkasnya sendiri yang tidak terbaca. Untuk galat lain - izin folder
    /// data, penunjuk folder yang rusak, berkas dari versi lebih baru - tombol
    /// itu hanya menghilangkan pengaturan pengguna tanpa menyelesaikan masalah.
    pemulihan: larasan_core::error::Pemulihan,
    /// Salinan lain memegang kunci instance. Selama ini terisi, semua aksi
    /// ditolak: jendela ini hanya boleh menampilkan penjelasan dan tombol
    /// menutup diri.
    konflik: Arc<Mutex<Option<Konflik>>>,
    /// Nomor urut perintah layanan terakhir yang diterima. Pekerjaan layanan
    /// berjalan di tugas latar, jadi urutan tugas bukan urutan klik; nomor ini
    /// yang membuat klik terakhir pengguna menang.
    urutan_layanan: Arc<Mutex<larasan_core::urutan::Urutan>>,
    /// Pekerjaan panjang yang sedang berjalan, di luar service: backup,
    /// restore, Composer, pemasangan komponen, dan pemindaian. Dipakai penjaga
    /// pemasangan pembaruan.
    ///
    /// Dihitung dengan `AtomicUsize`, bukan lewat kunci `core`: perintah
    /// panjang memegang kunci `core` selama bekerja, jadi penjaga yang membaca
    /// lewat `with` akan menunggu pekerjaan itu selesai, bukan melihatnya
    /// sedang berjalan.
    sibuk: Arc<Activity>,
    /// UI melaporkan apakah ada isian formulir yang belum dikirim. Pemasangan
    /// menutup proses, jadi isian seperti itu harus disimpan dulu.
    isian_belum_simpan: Arc<std::sync::atomic::AtomicBool>,
}

/// Pekerjaan panjang yang menahan pemasangan pembaruan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kegiatan {
    Backup,
    Restore,
    Composer,
    Komponen,
    Pembersihan,
}

impl Kegiatan {
    /// Kalimat yang dibaca pengguna saat pemasangan ditahan.
    pub fn alasan(self) -> &'static str {
        match self {
            Kegiatan::Backup => "a backup is still running",
            Kegiatan::Restore => "a database restore is still running",
            Kegiatan::Composer => "Composer is still running",
            Kegiatan::Komponen => "a component is still being installed",
            Kegiatan::Pembersihan => "a cleanup is still running",
        }
    }
}

/// Penghitung pekerjaan berjalan. Satu penghitung per jenis, supaya pesan yang
/// dilihat pengguna menyebut pekerjaan yang benar-benar menahan pemasangan.
#[derive(Default)]
pub struct Activity {
    backup: AtomicUsize,
    restore: AtomicUsize,
    composer: AtomicUsize,
    komponen: AtomicUsize,
    pembersihan: AtomicUsize,
}

impl Activity {
    fn counter(&self, kegiatan: Kegiatan) -> &AtomicUsize {
        match kegiatan {
            Kegiatan::Backup => &self.backup,
            Kegiatan::Restore => &self.restore,
            Kegiatan::Composer => &self.composer,
            Kegiatan::Komponen => &self.komponen,
            Kegiatan::Pembersihan => &self.pembersihan,
        }
    }

    fn mulai(&self, kegiatan: Kegiatan) {
        self.counter(kegiatan).fetch_add(1, Ordering::SeqCst);
    }

    fn selesai(&self, kegiatan: Kegiatan) {
        // `saturating_sub` lewat `try_update`: penjaga yang dilepas dua kali
        // tidak boleh membuat penghitung di bawah nol.
        let counter = self.counter(kegiatan);
        let _ = counter.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            Some(n.saturating_sub(1))
        });
    }

    fn yang_berjalan(&self) -> Option<Kegiatan> {
        [
            Kegiatan::Restore,
            Kegiatan::Backup,
            Kegiatan::Komponen,
            Kegiatan::Composer,
            Kegiatan::Pembersihan,
        ]
        .into_iter()
        .find(|kegiatan| self.counter(*kegiatan).load(Ordering::SeqCst) > 0)
    }
}

/// Pegangan satu pekerjaan berjalan. Melepas penghitung saat di-`drop`, jadi
/// jalur galat dan `?` tidak perlu mengingatnya satu per satu.
pub struct PenjagaKegiatan {
    activity: Arc<Activity>,
    kegiatan: Kegiatan,
}

impl Drop for PenjagaKegiatan {
    fn drop(&mut self) {
        self.activity.selesai(self.kegiatan);
    }
}

impl AppState {
    pub fn open() -> Self {
        match Layout::discover().and_then(Larasan::open) {
            Ok(mut core) => {
                // Sisa proses dari sesi yang crash sudah dibersihkan di dalam
                // Larasan::open, sebelum folder lama dipindah: folder yang
                // dipegang proses sisa tidak bisa di-rename di Windows. Jadi
                // tidak ada panggilan kedua di sini; catatannya ikut di notes
                // engine dan sampai ke UI lewat snapshot.
                let mut notes: Vec<String> = Vec::new();
                // B-19: service yang menyala saat aplikasi terakhir ditutup
                // dinyalakan lagi, dan hasilnya dilaporkan sebagai catatan.
                notes.extend(core.resume_desired());
                // Centang "Start services when Larasan starts": kalau menyala,
                // semua service dinyalakan saat aplikasi dibuka, bukan hanya
                // yang tadi menyala. Sebelum ini nilainya tidak dibaca siapa
                // pun, jadi centangnya tidak berpengaruh.
                if core.settings().autostart_on_launch {
                    let laporan = core.start_all(&larasan_core::download::CurlFetcher::system());
                    notes.extend(laporan.notes);
                    notes.extend(
                        laporan
                            .started
                            .iter()
                            .map(|id| format!("started {id} because autostart on launch is on")),
                    );
                    notes.extend(
                        laporan
                            .failed
                            .iter()
                            .map(|id| format!("could not start {id}")),
                    );
                }
                Self {
                    core: Arc::new(Mutex::new(Some(core))),
                    startup_error: Arc::new(Mutex::new(None)),
                    startup_notes: Arc::new(Mutex::new(notes)),
                    pemulihan: larasan_core::error::Pemulihan::TidakAda,
                    konflik: Arc::new(Mutex::new(None)),
                    urutan_layanan: Arc::new(Mutex::new(larasan_core::urutan::Urutan::baru())),
                    sibuk: Arc::new(Activity::default()),
                    isian_belum_simpan: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                }
            }
            Err(err) => Self {
                core: Arc::new(Mutex::new(None)),
                startup_error: Arc::new(Mutex::new(Some(err.to_string()))),
                startup_notes: Arc::new(Mutex::new(Vec::new())),
                pemulihan: err.pemulihan(),
                konflik: Arc::new(Mutex::new(None)),
                urutan_layanan: Arc::new(Mutex::new(larasan_core::urutan::Urutan::baru())),
                sibuk: Arc::new(Activity::default()),
                isian_belum_simpan: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
        }
    }

    /// Jendela yang dibuka hanya untuk memberi tahu bahwa salinan Larasan lain
    /// sedang berjalan. Tidak ada engine yang dibuka, jadi tidak ada state atau
    /// berkas hosts yang disentuh.
    pub fn blocked(konflik: Konflik) -> Self {
        Self {
            core: Arc::new(Mutex::new(None)),
            startup_error: Arc::new(Mutex::new(Some(if konflik.alasan == "program_lain" {
                "Larasan could not start: the instance lock file is held open by another program."
                    .to_string()
            } else {
                format!("Larasan is already running (process {}).", konflik.pid)
            }))),
            startup_notes: Arc::new(Mutex::new(Vec::new())),
            pemulihan: larasan_core::error::Pemulihan::TidakAda,
            konflik: Arc::new(Mutex::new(Some(konflik))),
            urutan_layanan: Arc::new(Mutex::new(larasan_core::urutan::Urutan::baru())),
            sibuk: Arc::new(Activity::default()),
            isian_belum_simpan: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Menerima perintah layanan dengan nomor urut ini.
    ///
    /// `false` berarti pengguna sudah menekan perintah lain sesudahnya, jadi
    /// perintah ini tidak boleh mengubah keadaan lagi. Kunci yang rusak tidak
    /// boleh memblokir pengguna: kalau kuncinya tidak terbaca, perintah
    /// dijalankan seperti biasa.
    pub fn terima_perintah_layanan(&self, urutan: u64) -> bool {
        match self.urutan_layanan.lock() {
            Ok(mut isi) => isi.terima(urutan),
            Err(_) => true,
        }
    }

    pub fn konflik(&self) -> Option<Konflik> {
        self.konflik.lock().ok().and_then(|isi| isi.clone())
    }

    /// Apakah pemulihan dengan pengaturan bawaan masuk akal ditawarkan.
    ///
    /// Hanya untuk galat yang memang soal berkas pengaturan: berkasnya tidak
    /// terbaca. Galat izin folder data tidak berubah dengan mengganti nama
    /// state.json, dan berkas dari versi lebih baru justru tidak boleh diganti.
    pub fn can_start_with_defaults(&self) -> bool {
        self.pemulihan == larasan_core::error::Pemulihan::PengaturanBawaan
    }

    /// Mengganti nama state.json yang rusak lalu membuka Larasan dengan
    /// pengaturan bawaan. Berkas lama tidak dihapus, hanya diganti nama, jadi
    /// pengguna tetap bisa memeriksanya nanti.
    pub fn start_with_defaults(&self) -> Result<larasan_core::engine::Snapshot, DefaultsError> {
        // Dua penjaga, bukan satu. Pertama: tombol ini hanya untuk galat yang
        // memang soal berkas pengaturan. Berkas state yang ditulis versi lebih
        // baru bukan berkas rusak, dan galat izin folder data tidak berubah
        // dengan mengganti nama state.json.
        match self.pemulihan {
            larasan_core::error::Pemulihan::VersiLebihBaru => {
                return Err(DefaultsError::pesan(
                    "this state file was written by a newer Larasan, so it cannot be opened by this version. Install the newer Larasan instead of starting with default settings.",
                ))
            }
            larasan_core::error::Pemulihan::TidakAda => {
                return Err(DefaultsError::pesan(
                    "this failure is not about the settings file, so starting with default settings would not fix it. The settings file was not touched.",
                ))
            }
            larasan_core::error::Pemulihan::PengaturanBawaan => {}
        }
        let layout = Layout::discover().map_err(|err| DefaultsError::pesan(err.to_string()))?;
        // Kedua: berkas pengaturan baru dipindahkan setelah engine terbukti
        // tidak bisa dibuka. Kalau ternyata bisa, tidak ada yang dipindah dan
        // pengguna kembali ke pengaturannya.
        let hasil =
            larasan_core::engine::buka_dengan_pengaturan_bawaan(layout).map_err(|gagal| {
                DefaultsError {
                    message: gagal.galat.to_string(),
                    quarantine: gagal
                        .dikarantina
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .map(|nama| nama.to_string_lossy().to_string()),
                }
            })?;
        let pindah = hasil.dikarantina;
        let mut core = hasil.engine;
        let mut notes: Vec<String> = core
            .cleanup_orphans()
            .into_iter()
            .map(|item| format!("stopped a leftover process from a previous session: {item}"))
            .collect();
        notes.extend(hasil.catatan);
        if let Some(path) = pindah {
            notes.push(format!(
                "the unreadable state file was renamed to {}",
                path.display()
            ));
        }
        let mut snapshot = core.snapshot();
        snapshot.notes.extend(notes);
        {
            let mut guard = self.core.lock().map_err(|_| {
                DefaultsError::pesan("state aplikasi rusak (mutex poisoned), mulai ulang Larasan")
            })?;
            *guard = Some(core);
        }
        if let Ok(mut error) = self.startup_error.lock() {
            *error = None;
        }
        if let Ok(mut startup) = self.startup_notes.lock() {
            *startup = Vec::new();
        }
        Ok(snapshot)
    }

    /// Salinan `Layout`, diambil dengan kunci yang dilepas segera.
    ///
    /// Dipakai perintah yang harus bekerja di luar kunci state (mis. unduhan
    /// komponen) tetapi perlu tahu folder aplikasi.
    pub fn layout(&self) -> Result<Layout, String> {
        self.with(|core| Ok(core.layout().clone()))
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Larasan) -> Result<T, String>) -> Result<T, String> {
        let mut guard = self.core.lock().map_err(|_| {
            "state aplikasi rusak (mutex poisoned), mulai ulang Larasan".to_string()
        })?;
        match guard.as_mut() {
            Some(core) => f(core),
            None => {
                let message = self
                    .startup_error
                    .lock()
                    .ok()
                    .and_then(|value| value.clone())
                    .unwrap_or_else(|| "Larasan could not be opened".to_string());
                Err(message)
            }
        }
    }

    /// Catatan dari pekerjaan yang dilakukan saat aplikasi dibuka.
    pub fn startup_notes(&self) -> Vec<String> {
        self.startup_notes
            .lock()
            .map(|notes| notes.clone())
            .unwrap_or_default()
    }

    /// Apakah ada service yang menyala. Dipakai penjaga pemasangan pembaruan:
    /// berkas komponen dipegang proses yang sedang berjalan.
    pub fn any_service_running(&self) -> bool {
        self.with(|core| Ok(core.service_statuses().iter().any(|status| status.running)))
            .unwrap_or(false)
    }

    /// Tandai satu pekerjaan panjang sedang berjalan. Penjaganya melepas
    /// penghitung saat dilepas, termasuk saat perintahnya gagal di tengah.
    pub fn mulai_kegiatan(&self, kegiatan: Kegiatan) -> PenjagaKegiatan {
        self.sibuk.mulai(kegiatan);
        PenjagaKegiatan {
            activity: self.sibuk.clone(),
            kegiatan,
        }
    }

    /// Apakah ada isian formulir yang belum dikirim. Dilaporkan UI, karena
    /// hanya UI yang tahu isi kolom.
    pub fn set_isian_belum_simpan(&self, ada: bool) {
        self.isian_belum_simpan.store(ada, Ordering::SeqCst);
    }

    pub fn ada_isian_belum_simpan(&self) -> bool {
        self.isian_belum_simpan.load(Ordering::SeqCst)
    }

    /// Alasan pemasangan pembaruan harus ditahan sekarang, atau `None` kalau
    /// aman. Satu tempat untuk semua syarat, dipakai pemasangan otomatis dan
    /// pemasangan saat aplikasi ditutup.
    ///
    /// Pekerjaan panjang diperiksa lebih dulu, tanpa menyentuh kunci `core`:
    /// perintah panjang memegang kunci itu selama bekerja.
    ///
    /// `termasuk_service` dimatikan pada pemasangan saat aplikasi ditutup:
    /// service sudah dihentikan sebelum titik itu, dan memeriksanya lagi hanya
    /// menahan pemasangan tanpa alasan.
    pub fn alasan_menahan_pemasangan(&self, termasuk_service: bool) -> Option<String> {
        if let Some(kegiatan) = self.sibuk.yang_berjalan() {
            return Some(kegiatan.alasan().to_string());
        }
        if self.ada_isian_belum_simpan() {
            return Some("there is unsaved input in the window".to_string());
        }
        // Penanda restore yang tertinggal dari sesi sebelumnya juga berarti
        // database mungkin belum utuh; jangan timpa dengan versi baru.
        let restore_tertunda = self
            .layout()
            .is_ok_and(|layout| larasan_core::backup::pending_restore(&layout).is_some());
        if restore_tertunda {
            return Some("a database restore was left unfinished".to_string());
        }
        if termasuk_service && self.any_service_running() {
            return Some("services are still running".to_string());
        }
        None
    }

    pub fn stop_all_quietly(&self) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                let _ = core.stop_all();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Meniru `AppState::mulai_kegiatan`: penghitung naik, penjaga dikembalikan.
    fn mulai(activity: &Arc<Activity>, kegiatan: Kegiatan) -> PenjagaKegiatan {
        activity.mulai(kegiatan);
        PenjagaKegiatan {
            activity: activity.clone(),
            kegiatan,
        }
    }

    /// Penanda pekerjaan harus lepas walau pekerjaannya gagal di tengah. Ini
    /// yang membuat pemasangan pembaruan tidak tertahan selamanya gara-gara
    /// satu restore yang galat.
    /// Pekerjaan yang gagal di tengah: penjaganya lepas lewat `Drop`, bukan
    /// lewat jalur sukses.
    fn pekerjaan_gagal(activity: &Arc<Activity>) -> Result<(), String> {
        let _penjaga = mulai(activity, Kegiatan::Restore);
        assert_eq!(activity.yang_berjalan(), Some(Kegiatan::Restore));
        Err("restore failed halfway".to_string())
    }

    #[test]
    fn penanda_lepas_walau_pekerjaan_gagal() {
        let activity = Arc::new(Activity::default());
        let hasil = pekerjaan_gagal(&activity);
        assert!(hasil.is_err());
        assert!(
            activity.yang_berjalan().is_none(),
            "penanda harus lepas setelah pekerjaan gagal"
        );
    }

    /// Dua pekerjaan berbeda bisa berjalan bersamaan; penanda hanya lepas saat
    /// yang terakhir selesai.
    #[test]
    fn penanda_lepas_saat_yang_terakhir_selesai() {
        let activity = Arc::new(Activity::default());
        let satu = mulai(&activity, Kegiatan::Backup);
        let dua = mulai(&activity, Kegiatan::Composer);
        drop(satu);
        assert_eq!(activity.yang_berjalan(), Some(Kegiatan::Composer));
        drop(dua);
        assert!(activity.yang_berjalan().is_none());
    }

    /// Setiap jenis pekerjaan punya kalimat sendiri; pesan yang salah menyebut
    /// pekerjaan yang menahan pemasangan lebih membingungkan daripada tidak ada
    /// pesan.
    #[test]
    fn setiap_kegiatan_punya_alasan() {
        for kegiatan in [
            Kegiatan::Backup,
            Kegiatan::Restore,
            Kegiatan::Composer,
            Kegiatan::Komponen,
            Kegiatan::Pembersihan,
        ] {
            assert!(!kegiatan.alasan().is_empty());
        }
    }

    /// Pelepasan berlebih tidak boleh membuat penghitung di bawah nol: kalau
    /// itu terjadi, pemasangan pembaruan tidak akan pernah dianggap aman lagi.
    #[test]
    fn pelepasan_berlebih_tidak_membuat_penghitung_negatif() {
        let activity = Arc::new(Activity::default());
        activity.selesai(Kegiatan::Backup);
        assert!(activity.yang_berjalan().is_none());
        let penjaga = mulai(&activity, Kegiatan::Backup);
        assert_eq!(activity.yang_berjalan(), Some(Kegiatan::Backup));
        drop(penjaga);
        assert!(activity.yang_berjalan().is_none());
    }
}
