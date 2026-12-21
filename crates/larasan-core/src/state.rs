//! State aplikasi yang disimpan di `data/state.json`.
//!
//! Penulisan bersifat atomik (tulis ke file sementara lalu rename) supaya
//! listrik mati saat menyimpan tidak meninggalkan file setengah jadi. Kalau
//! file rusak, Larasan stopped dengan pesan jelas dan tidak menimpa state
//! lama dengan state kosong.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::profiles::{default_profiles, Profile};

pub const SCHEMA_VERSION: u32 = 3;

/// `#[serde(default)]` di tingkat struct: payload parsial dari webview (mis.
/// hanya `theme`) tetap sah, dan field yang tidak dikirim memakai nilai bawaan
/// bukan menggagalkan seluruh penyimpanan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub tld: String,
    pub http_port: u16,
    pub https_port: u16,
    pub mysql_port: u16,
    pub php_fastcgi_port: u16,
    pub web_server: String,
    pub hosts_path: Option<PathBuf>,
    pub backup_keep: usize,
    /// Interval backup otomatis dalam jam; 0 berarti mati.
    #[serde(default)]
    pub backup_interval_hours: u32,
    pub autostart_on_launch: bool,
    /// Folder PHP yang sudah terpasang di Windows, kalau pengguna memilihnya.
    #[serde(default)]
    pub system_php_dir: Option<PathBuf>,
    /// Tema antarmuka: light, dark, atau blue.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Unduh pembaruan di latar belakang begitu aplikasi dibuka. Pemasangan
    /// tetap menunggu pengguna menekan tombol.
    #[serde(default = "default_auto_download_updates")]
    pub auto_download_updates: bool,
    /// Skala tampilan antarmuka (1.0 = 100 persen). Disimpan supaya pilihan
    /// pengguna tidak berubah sendiri, dan selalu bisa dikembalikan ke 1.0 dari
    /// menu. Batasnya ZOOM_MIN..=ZOOM_MAX; nilai di luar batas dijepit saat
    /// dibaca, termasuk berkas state yang disunting tangan.
    #[serde(default = "default_ui_zoom")]
    pub ui_zoom: f64,
    /// Niat pengguna soal autostart aplikasi.
    ///
    /// `None` berarti berkas state ini dibuat versi yang belum menyimpan niat
    /// itu. Saat pertama dimuat, keadaan sebenarnya dibaca dari registry Run
    /// lalu disimpan, jadi pengguna lama yang autostart-nya menyala tidak
    /// kehilangan niatnya tanpa sadar. `Some(false)` tidak sama dengan `None`:
    /// yang pertama berarti pengguna memang mematikannya.
    #[serde(default)]
    pub autostart_app: Option<bool>,
}

/// Batas skala tampilan. 150 persen adalah batas atas: di atas itu kolom situs
/// dan sakelar service tidak lagi muat di jendela 1366 px, dan pengguna
/// kehilangan tombolnya. Batas bawah 100 persen: mengecilkan UI di bawah ukuran
/// aslinya hanya membuat teks sulit dibaca tanpa memberi manfaat.
pub const ZOOM_MIN: f64 = 1.0;
pub const ZOOM_MAX: f64 = 1.5;

pub fn default_ui_zoom() -> f64 {
    1.0
}

/// Skala tampilan yang diizinkan, dijepit ke batas dan dibulatkan ke persen.
pub fn jepit_zoom(nilai: f64) -> f64 {
    if !nilai.is_finite() {
        return default_ui_zoom();
    }
    let dijepit = nilai.clamp(ZOOM_MIN, ZOOM_MAX);
    (dijepit * 100.0).round() / 100.0
}

pub fn default_theme() -> String {
    "light".to_string()
}

/// Unduhan pembaruan otomatis menyala sejak awal; pengguna bisa mematikannya
/// di Preferences.
pub fn default_auto_download_updates() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tld: "test".to_string(),
            http_port: 80,
            https_port: 443,
            mysql_port: 3306,
            php_fastcgi_port: 9000,
            web_server: "apache".to_string(),
            hosts_path: None,
            backup_keep: 7,
            backup_interval_hours: 0,
            autostart_on_launch: false,
            system_php_dir: None,
            theme: default_theme(),
            auto_download_updates: default_auto_download_updates(),
            ui_zoom: default_ui_zoom(),
            autostart_app: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentState {
    pub versions: Vec<String>,
    pub active: Option<String>,
    /// SHA-256 arsip yang dipakai saat versi itu dipasang. Dipakai untuk
    /// memasang ulang versi yang sama tanpa meminta pengguna menempelkan
    /// checksum lagi. Berkas state dari versi lama tidak memuat ini, jadi
    /// dibaca sebagai peta kosong: pemasangan ulang otomatis untuk versi
    /// seperti itu tidak bisa memverifikasi unduhan dan dilaporkan sebagai itu.
    #[serde(default)]
    pub checksums: BTreeMap<String, String>,
    /// URL arsip yang berhasil dipakai saat versi itu dipasang. Vendor
    /// memindahkan rilis lama ke folder archives/, jadi URL katalog belum
    /// tentu yang berhasil; pemasangan ulang memakai yang ini.
    #[serde(default)]
    pub urls: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SiteState {
    pub paused: bool,
    pub tls: bool,
    pub note: String,
    /// Versi PHP yang dipakai situs ini. `None` berarti mengikuti versi PHP
    /// aktif. Berkas state dari versi lama tidak memuat field ini, jadi
    /// dibaca sebagai `None`.
    #[serde(default)]
    pub php_version: Option<String>,
    /// Akar dokumen relatif terhadap folder situs (`public` untuk Laravel).
    /// `None` berarti folder situs itu sendiri. Berkas state versi lama tidak
    /// memuat field ini, jadi dibaca sebagai `None`.
    #[serde(default)]
    pub document_root: Option<String>,
}

/// Penanda bahwa CA lokal mkcert dipasang oleh Larasan sendiri.
///
/// Hanya CA yang punya penanda ini yang boleh dicabut saat pencopotan. Tanpa
/// penanda, CA di mesin itu dipasang orang lain (mis. mkcert milik pengguna),
/// dan mencabutnya akan mematikan HTTPS proyek lain yang tidak ada urusannya
/// dengan Larasan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PenandaCa {
    /// Folder CAROOT yang dipakai mkcert saat CA dipasang.
    pub caroot: PathBuf,
    /// Waktu pemasangan (UTC, ISO), untuk log dan laporan.
    pub dipasang_pada: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct State {
    /// Nomor schema berkas. Berkas dari versi Larasan yang belum menulis
    /// field ini terbaca sebagai schema 0, lalu dimigrasikan.
    #[serde(default = "legacy_schema_version")]
    pub schema_version: u32,
    /// Port FastCGI per versi PHP. Disimpan supaya port satu versi tidak
    /// berubah setiap aplikasi dibuka, dan supaya beberapa versi bisa hidup
    /// berdampingan tanpa saling merebut port.
    #[serde(default)]
    pub php_fpm_ports: std::collections::BTreeMap<String, u16>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub components: BTreeMap<String, ComponentState>,
    #[serde(default)]
    pub sites: BTreeMap<String, SiteState>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// Situs yang sedang diekspos ngrok, kalau tunnel menyala.
    ///
    /// Satu tunnel hanya menunjuk satu situs, jadi ini yang membuat UI bisa
    /// menjawab situs mana yang bisa diakses dari internet. Disimpan di state,
    /// bukan di Settings: pengaturan dikirim ulang utuh dari layar Preferences,
    /// dan nilai ini bukan pilihan pengguna.
    #[serde(default)]
    pub ngrok_situs: Option<String>,
    /// Waktu percobaan backup otomatis terakhir, berhasil atau gagal (detik
    /// epoch). Dipakai untuk menjadwalkan, supaya percobaan yang gagal tidak
    /// diulang setiap putaran.
    #[serde(default)]
    pub backup_terakhir_coba_detik: Option<u64>,
    /// Waktu backup otomatis terakhir yang berhasil (detik epoch).
    ///
    /// Di state, bukan di Settings: layar Preferences mengirim pengaturan utuh,
    /// dan nilai ini bukan pilihan pengguna.
    #[serde(default)]
    pub backup_terakhir_detik: Option<u64>,
    /// Kegagalan backup otomatis terakhir, kalau ada. Ditampilkan di panel
    /// Database supaya percobaan yang gagal tidak tersembunyi di balik
    /// keberhasilan lama.
    #[serde(default)]
    pub backup_gagal_terakhir: Option<String>,
    /// Waktu backup otomatis terakhir yang berhasil, per mesin (detik epoch).
    ///
    /// Dulu hanya ada satu nilai untuk semua mesin, sehingga jadwal PostgreSQL
    /// tidak punya tempat dan backup otomatis berhenti di MariaDB.
    #[serde(default)]
    pub backup_terakhir_per_mesin: BTreeMap<String, u64>,
    /// Waktu percobaan terakhir per mesin, berhasil maupun gagal.
    #[serde(default)]
    pub backup_coba_per_mesin: BTreeMap<String, u64>,
    /// Kegagalan terakhir per mesin.
    #[serde(default)]
    pub backup_gagal_per_mesin: BTreeMap<String, String>,
    /// Service yang diminta menyala; dipakai untuk memulihkan kondisi setelah
    /// aplikasi dibuka lagi. Berkas lama belum punya field ini, dan tanpa
    /// `serde(default)` seluruh state ditolak hanya karena field yang belum
    /// ada.
    #[serde(default)]
    pub desired_running: BTreeMap<String, bool>,
    /// Identitas folder data yang dipakai saat blok hosts terakhir ditulis.
    /// Kalau folder data berpindah, identitasnya berubah dan blok lama harus
    /// dibersihkan, bukan ditinggal berdampingan dengan blok baru.
    #[serde(default)]
    pub hosts_identitas: Option<String>,
    /// CA lokal mkcert yang dipasang Larasan sendiri, kalau ada. Berkas lama
    /// tidak punya field ini, jadi dibaca sebagai `None`: CA yang dipasang
    /// versi sebelumnya tidak dicabut, karena versi itu tidak mencatatnya dan
    /// menebaknya berarti mencabut CA yang mungkin milik orang lain.
    #[serde(default)]
    pub mkcert_ca: Option<PenandaCa>,
    /// Catatan yang muncul saat berkas dimuat: cadangan yang dipakai karena
    /// berkas utama rusak, atau TLD yang dijatuhkan ke nilai aman. Tidak ikut
    /// ditulis ke state.json; UI menampilkannya di banner.
    #[serde(skip)]
    pub load_notes: Vec<String>,
}

/// Berkas dari versi yang belum menulis `schema_version`.
fn legacy_schema_version() -> u32 {
    0
}

impl Default for State {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        for profile in default_profiles() {
            profiles.insert(profile.name.clone(), profile);
        }
        Self {
            schema_version: SCHEMA_VERSION,
            php_fpm_ports: BTreeMap::new(),
            settings: Settings::default(),
            components: BTreeMap::new(),
            sites: BTreeMap::new(),
            profiles,
            ngrok_situs: None,
            backup_terakhir_coba_detik: None,
            backup_terakhir_detik: None,
            backup_gagal_terakhir: None,
            backup_terakhir_per_mesin: BTreeMap::new(),
            backup_coba_per_mesin: BTreeMap::new(),
            backup_gagal_per_mesin: BTreeMap::new(),
            desired_running: BTreeMap::new(),
            hosts_identitas: None,
            mkcert_ca: None,
            load_notes: Vec::new(),
        }
    }
}

/// Tanggal dan waktu **UTC** dalam bentuk yang aman untuk nama berkas
/// (`20261218-193000`). UTC dipakai supaya nama berkas cadangan tidak
/// bertabrakan saat jam mesin diubah atau zona waktunya berbeda.
pub(crate) fn timestamp_nama_berkas() -> String {
    let detik = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0);
    let hari = (detik / 86_400) as i64;
    let sisa = detik % 86_400;
    let (tahun, bulan, tanggal) = tanggal_dari_hari(hari);
    format!(
        "{tahun:04}{bulan:02}{tanggal:02}-{:02}{:02}{:02}",
        sisa / 3600,
        (sisa % 3600) / 60,
        sisa % 60
    )
}

/// Tanggal dan waktu UTC dengan penanda zona (`2026-12-18T12:52:36Z`).
///
/// Dipakai baris `logs/security.log`: berkas itu dibaca orang lain beberapa
/// hari kemudian, dan cap waktu tanpa penanda zona mudah salah dibaca sebagai
/// waktu lokal.
pub fn timestamp_utc_iso() -> String {
    let detik = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0);
    let hari = (detik / 86_400) as i64;
    let sisa = detik % 86_400;
    let (tahun, bulan, tanggal) = tanggal_dari_hari(hari);
    format!(
        "{tahun:04}-{bulan:02}-{tanggal:02}T{:02}:{:02}:{:02}Z",
        sisa / 3600,
        (sisa % 3600) / 60,
        sisa % 60
    )
}

/// Tanggal sipil (UTC) dari jumlah hari sejak 1970-01-01.
fn tanggal_dari_hari(hari: i64) -> (i64, u32, u32) {
    let z = hari + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let tahun = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let tanggal = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let bulan = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if bulan <= 2 { tahun + 1 } else { tahun }, bulan, tanggal)
}

/// Isi berkas state utama, apa adanya.
enum IsiState {
    // Kotaknya besar dan varian lain kecil, jadi State disimpan di heap:
    // clippy menandai selisih ukuran varian yang besar.
    Ada(Box<State>),
    /// Berkasnya ada tetapi kosong (0 byte atau hanya spasi). Ini BUKAN berkas
    /// rusak: tidak ada data yang bisa hilang, jadi aplikasi memakai pengaturan
    /// bawaan dan memberi tahu pengguna. Dulu keadaan ini diperlakukan sebagai
    /// berkas rusak dan bisa menahan aplikasi di layar kegagalan.
    Kosong,
    /// JSON yang sah tetapi tidak memuat `settings`: isinya kosong atau
    /// terpotong. Dulu keadaan ini diterima diam-diam sebagai pengaturan
    /// bawaan, sehingga pengguna kehilangan setelannya tanpa satu kata pun.
    TanpaPengaturan(String),
    TidakAda,
    Rusak(String),
}

/// Membaca berkas state utama.
fn read_state(path: &Path) -> IsiState {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            if text.trim().is_empty() {
                return IsiState::Kosong;
            }
            // "settings" diperiksa dari JSON mentah: Settings memakai
            // serde(default) tingkat struct, jadi objek kosong selalu sah dan
            // tanpa pemeriksaan ini "{}" terbaca sebagai pengaturan bawaan.
            // Tiga bentuk yang harus diperlakukan sama: tanpa kunci settings,
            // settings berisi objek kosong, dan objek kosong sama sekali.
            let tanpa_pengaturan = match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::Object(peta)) => {
                    // State dari Larasan yang lebih baru tetap ditolak oleh
                    // pemeriksaan schema, bukan dibuka dengan pengaturan
                    // bawaan: isinya bisa memuat hal yang tidak kita kenal.
                    let versi_baru = peta
                        .get("schema_version")
                        .and_then(|nilai| nilai.as_u64())
                        .map(|versi| versi > u64::from(SCHEMA_VERSION))
                        .unwrap_or(false);
                    !versi_baru
                        && match peta.get("settings") {
                            None => true,
                            Some(serde_json::Value::Object(isi)) => isi.is_empty(),
                            _ => false,
                        }
                }
                _ => false,
            };
            if tanpa_pengaturan {
                return IsiState::TanpaPengaturan(format!(
                    "the state file {} has no settings in it, so it cannot be used as it is",
                    path.display()
                ));
            }
            match serde_json::from_str::<State>(&text) {
                Ok(state) => IsiState::Ada(Box::new(state)),
                Err(err) => {
                    IsiState::Rusak(format!("state at {} is corrupt ({err})", path.display()))
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => IsiState::TidakAda,
        Err(err) => IsiState::Rusak(format!(
            "state at {} could not be read ({err})",
            path.display()
        )),
    }
}

impl State {
    pub fn load(path: &Path) -> Result<Self> {
        let mut notes: Vec<String> = Vec::new();
        let mut tanpa_pengaturan = false;
        let mut state = match read_state(path) {
            IsiState::Ada(state) => Some(*state),
            IsiState::TidakAda => return Ok(State::default()),
            IsiState::Kosong => {
                notes.push(format!(
                    "the state file {} is empty, so Larasan started with default settings; the file was left where it is and will be filled the next time settings are saved",
                    path.display()
                ));
                Some(State::default())
            }
            IsiState::TanpaPengaturan(message) => {
                // Cadangan masih dicoba: isinya mungkin lengkap, dan itu lebih
                // baik daripada pengaturan bawaan.
                notes.push(message);
                tanpa_pengaturan = true;
                None
            }
            IsiState::Rusak(message) => {
                notes.push(message);
                None
            }
        };

        // Berkas utama tidak bisa dipakai: coba cadangan terbaru dulu, lalu
        // yang lebih lama, sebelum menyerah. Pengguna versi lama yang
        // state.json-nya rusak tidak boleh terkunci dari aplikasinya.
        if state.is_none() {
            for cadangan in [
                path.with_extension("json.bak"),
                path.with_extension("json.bak2"),
            ] {
                match std::fs::read_to_string(&cadangan) {
                    Ok(text) => match serde_json::from_str::<State>(&text) {
                        Ok(parsed) => {
                            notes.push(format!(
                                "state at {} could not be used, so Larasan loaded the last readable copy from {}",
                                path.display(),
                                cadangan.display()
                            ));
                            state = Some(parsed);
                            break;
                        }
                        Err(err) => notes.push(format!(
                            "the backup {} is not usable either ({err})",
                            cadangan.display()
                        )),
                    },
                    Err(_) => continue,
                }
            }
        }

        // Berkas yang sah sebagai JSON tetapi tanpa settings: tidak ada data
        // yang bisa diselamatkan dari berkas itu, jadi aplikasi memakai
        // pengaturan bawaan dan memberi tahu pengguna. Berkasnya tidak disentuh.
        if state.is_none() && tanpa_pengaturan {
            notes.push(
                "Larasan started with default settings because the state file had no settings in it; the file was left where it is"
                    .to_string(),
            );
            state = Some(State::default());
        }
        let Some(mut state) = state else {
            return Err(Error::StateRusak {
                path: path.to_path_buf(),
                sebab: notes.join("; "),
            });
        };

        state.load_notes = notes;
        state.upgrade()?;
        Ok(state)
    }

    /// Mengganti nama berkas state yang tidak bisa dibaca, supaya aplikasi
    /// bisa dibuka dengan pengaturan bawaan tanpa pengguna harus menyentuh
    /// folder data sendiri. Berkas lamanya tidak dihapus, hanya diberi akhiran
    /// tanggal dan waktu.
    pub fn quarantine(path: &Path) -> Result<Option<PathBuf>> {
        if !path.exists() {
            return Ok(None);
        }
        let target = path.with_extension(format!("json.corrupt-{}", timestamp_nama_berkas()));
        std::fs::rename(path, &target).map_err(|err| Error::io(path, err))?;
        Ok(Some(target))
    }

    /// Menyesuaikan state yang baru dimuat ke schema sekarang, lalu
    /// menjatuhkan nilai yang tidak bisa dipakai ke nilai aman. Dipakai
    /// `load` dan juga pemulihan cadangan, yang bisa membawa state lama.
    pub fn upgrade(&mut self) -> Result<()> {
        self.migrate()?;
        self.sanitize();
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        if self.schema_version > SCHEMA_VERSION {
            return Err(Error::Schema(format!(
                "the state was written by a newer Larasan (schema {} while this build knows {SCHEMA_VERSION}). Install that newer version instead of downgrading it",
                self.schema_version
            )));
        }
        while self.schema_version < SCHEMA_VERSION {
            match self.schema_version {
                0 => self.migrate_v0_to_v1(),
                1 => self.migrate_v1_to_v2(),
                2 => self.migrate_v2_to_v3(),
                lain => {
                    return Err(Error::Schema(format!(
                        "there is no migration from state schema {lain}"
                    )))
                }
            }
        }
        Ok(())
    }

    /// Schema 0 adalah berkas dari versi yang belum menulis nomor schema:
    /// field baru diisi nilai bawaan, dan profil bawaan dipulihkan kalau
    /// daftarnya kosong.
    fn migrate_v0_to_v1(&mut self) {
        if self.profiles.is_empty() {
            for profile in default_profiles() {
                self.profiles.insert(profile.name.clone(), profile);
            }
        }
        if self.settings.theme.trim().is_empty() {
            self.settings.theme = default_theme();
        }
        if self.settings.backup_keep == 0 {
            self.settings.backup_keep = 7;
        }
        if self.settings.tld.trim().is_empty() {
            self.settings.tld = "test".to_string();
        }
        self.schema_version = 1;
    }

    /// Schema 2: profil bawaan diperbarui. Profil Node dan Python dihapus
    /// karena menyebut layanan yang tidak pernah bisa dinyalakan, dan deskripsi
    /// profil bawaan diseragamkan ke bahasa Inggris seperti sisa UI.
    fn migrate_v1_to_v2(&mut self) {
        self.load_notes
            .extend(crate::profiles::segarkan_profil_bawaan(&mut self.profiles));
        self.schema_version = 2;
    }

    /// Schema 3: nama profil bawaan diseragamkan ke bahasa Inggris. Profil
    /// adalah peta berkunci nama, jadi kunci lama dihapus dan kunci baru diisi.
    /// Tidak ada situs yang menyimpan nama profil, sehingga tidak ada rujukan
    /// yang perlu diperbarui.
    fn migrate_v2_to_v3(&mut self) {
        self.load_notes
            .extend(crate::profiles::segarkan_nama_profil_bawaan(
                &mut self.profiles,
            ));
        self.schema_version = 3;
    }

    /// TLD yang tidak sah tidak boleh membuat aplikasi tidak bisa dibuka.
    /// Nilainya dijatuhkan ke "test" dan alasannya dicatat untuk banner.
    pub(crate) fn sanitize(&mut self) {
        // Migrasi jadwal lama: nilai tunggal itu milik MariaDB. Tanpa ini,
        // pemakai yang backup-nya berjalan tiap 6 jam akan melihat jadwalnya
        // mundur satu putaran penuh setelah pembaruan.
        if let Some(detik) = self.backup_terakhir_detik {
            self.backup_terakhir_per_mesin
                .entry("mysql".to_string())
                .or_insert(detik);
        }
        if let Some(detik) = self.backup_terakhir_coba_detik {
            self.backup_coba_per_mesin
                .entry("mysql".to_string())
                .or_insert(detik);
        }
        if let Some(pesan) = self.backup_gagal_terakhir.clone() {
            self.backup_gagal_per_mesin
                .entry("mysql".to_string())
                .or_insert(pesan);
        }

        if let Err(err) = crate::engine::validate_tld(&self.settings.tld) {
            self.load_notes.push(format!(
                "the TLD {:?} in the saved state cannot be used ({err}), so Larasan runs with \"test\" until you set another one in Preferences",
                self.settings.tld
            ));
            self.settings.tld = "test".to_string();
        }
        // Skala tampilan dari berkas yang disunting tangan bisa di luar batas
        // atau bukan angka; dijepit di sini supaya antarmuka tidak pernah
        // terbuka dalam keadaan tidak bisa dipakai.
        self.settings.ui_zoom = jepit_zoom(self.settings.ui_zoom);
        // Port 0 berarti "pilih sendiri" bagi sistem operasi: Apache lalu
        // mendengarkan port acak, dan alamat yang diumumkan ke pengguna tidak
        // pernah cocok. Nilai di luar jangkauan juga tidak mungkin dipakai,
        // jadi keduanya dijatuhkan ke port bawaan dengan catatan.
        let bawaan = Settings::default();
        for (nama, nilai, aman) in [
            ("HTTP", &mut self.settings.http_port, bawaan.http_port),
            ("HTTPS", &mut self.settings.https_port, bawaan.https_port),
            ("MySQL", &mut self.settings.mysql_port, bawaan.mysql_port),
            (
                "PHP FastCGI",
                &mut self.settings.php_fastcgi_port,
                bawaan.php_fastcgi_port,
            ),
        ] {
            if *nilai == 0 {
                self.load_notes.push(format!(
                    "the {nama} port in the saved state is 0, which the system would fill with a random port, so Larasan uses {aman} until you set another one in Preferences"
                ));
                *nilai = aman;
            }
        }
        // Jumlah cadangan 0 berarti cadangan tidak pernah disimpan, padahal
        // fiturnya menyala di antarmuka. Satu adalah nilai terkecil yang masih
        // berarti.
        if self.settings.backup_keep == 0 {
            self.load_notes.push(
                "the number of database backups to keep was 0, so no backup would ever be kept; Larasan now keeps 1 until you change it in Preferences"
                    .to_string(),
            );
            self.settings.backup_keep = 1;
        }
        // Nama web server selain apache dan nginx tidak bisa dinyalakan
        // aplikasi ini. Dulu nilainya dipakai apa adanya, sehingga Start All
        // gagal dengan pesan yang tidak menjelaskan apa pun.
        let web = self.settings.web_server.trim().to_ascii_lowercase();
        if web != "apache" && web != "nginx" {
            self.load_notes.push(format!(
                "the web server {:?} in the saved state is not one Larasan can start, so it uses \"apache\" until you choose another one in Preferences",
                self.settings.web_server
            ));
            self.settings.web_server = "apache".to_string();
        } else if web != self.settings.web_server {
            self.settings.web_server = web;
        }
        // Profil yang kosong setelah migrasi berarti pengguna tidak punya
        // pilihan profil sama sekali di antarmuka; profil bawaan dipulihkan
        // tanpa catatan: ini pemulihan nilai bawaan, bukan nilai yang
        // dijatuhkan karena tidak bisa dipakai.
        if self.profiles.is_empty() {
            for profile in crate::profiles::default_profiles() {
                self.profiles.insert(profile.name.clone(), profile);
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| Error::config(format!("state could not be serialized: {e}")))?;
        let temp = path.with_extension("json.tmp");
        // Berkas sementara dihapus kalau penulisan gagal. Dulu kegagalan
        // (mis. disk penuh) meninggalkan state.json.tmp berukuran 0 byte di
        // folder data, dan orang yang melihatnya wajar bertanya-tanya.
        if let Err(err) = Self::tulis_sementara(&temp, text.as_bytes()) {
            let _ = std::fs::remove_file(&temp);
            return Err(err);
        }
        if path.exists() {
            let backup = path.with_extension("json.bak");
            let older = path.with_extension("json.bak2");
            // Cadangan lama digeser dulu, dan hanya ditulis kalau isinya
            // memang JSON yang sah.
            if backup.exists() {
                let _ = std::fs::copy(&backup, &older);
            }
            let readable = std::fs::read_to_string(path)
                .ok()
                .and_then(|text| serde_json::from_str::<State>(&text).ok())
                .is_some();
            if readable {
                let _ = std::fs::copy(path, &backup);
            }
        }
        if let Err(err) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(Error::io(path, err));
        }
        Ok(())
    }

    /// Menulis isi state ke berkas sementara dan memaksa isinya sampai ke
    /// disk. Tanpa sync_all, isi berkas bisa kosong walau namanya sudah
    /// berganti ketika listrik mati di tengah rename.
    fn tulis_sementara(temp: &Path, isi: &[u8]) -> Result<()> {
        use std::io::Write;
        let mut file = std::fs::File::create(temp).map_err(|e| Error::io(temp, e))?;
        file.write_all(isi).map_err(|e| Error::io(temp, e))?;
        file.sync_all().map_err(|e| Error::io(temp, e))?;
        Ok(())
    }

    pub fn component(&self, id: &str) -> ComponentState {
        self.components.get(id).cloned().unwrap_or_default()
    }

    pub fn set_active(&mut self, id: &str, version: &str) {
        let entry = self.components.entry(id.to_string()).or_default();
        if !entry.versions.iter().any(|v| v == version) {
            entry.versions.push(version.to_string());
        }
        entry.active = Some(version.to_string());
    }

    /// Port FastCGI untuk satu versi PHP, kalau sudah pernah dialokasikan.
    pub fn php_fpm_port(&self, version: &str) -> Option<u16> {
        self.php_fpm_ports.get(version).copied()
    }

    /// Mencatat port FastCGI satu versi PHP.
    pub fn set_php_fpm_port(&mut self, version: &str, port: u16) {
        self.php_fpm_ports.insert(version.to_string(), port);
    }

    pub fn site_state(&self, name: &str) -> SiteState {
        self.sites.get(name).cloned().unwrap_or_default()
    }

    pub fn set_site_paused(&mut self, name: &str, paused: bool) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.paused = paused;
    }

    /// Menyetel versi PHP satu situs. `None` berarti mengikuti versi aktif.
    pub fn set_site_document_root(&mut self, name: &str, rel: Option<String>) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.document_root = rel;
    }
    pub fn set_site_php(&mut self, name: &str, version: Option<String>) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.php_version = version;
    }

    pub fn set_site_tls(&mut self, name: &str, tls: bool) {
        let entry = self.sites.entry(name.to_string()).or_default();
        entry.tls = tls;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// State seperti yang ditulis 0.1.3 dan 0.1.4: tanpa schema_version, dan
    /// profil bawaannya masih menyebut postgres.
    fn state_013_014(profil_pengguna: bool) -> String {
        let mut state = State::default();
        state.profiles.clear();
        for profil in crate::profiles::profil_bawaan_013_014_uji() {
            state.profiles.insert(profil.name.clone(), profil);
        }
        if profil_pengguna {
            state.profiles.insert(
                "punya saya".to_string(),
                crate::profiles::Profile::new(
                    "punya saya",
                    "Apache dan PHP saja",
                    vec!["apache".into(), "php".into()],
                ),
            );
        }
        state.sites.insert(
            "blog".to_string(),
            SiteState {
                paused: true,
                tls: false,
                note: "catatan saya".to_string(),
                php_version: None,
                document_root: None,
            },
        );
        let mut json: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&state).expect("serde")).expect("json");
        // Berkas 0.1.3/0.1.4 belum menulis nomor schema.
        json.as_object_mut()
            .expect("objek")
            .remove("schema_version");
        serde_json::to_string_pretty(&json).expect("json")
    }

    #[test]
    fn galat_schema_dibedakan_dari_galat_berkas_rusak() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("state.json");

        // Ditulis versi lebih baru: soal_schema true, dan berkasnya tidak
        // disentuh oleh percobaan memuat.
        std::fs::write(
            &path,
            format!(
                r#"{{"schema_version": {}, "settings": {{}}}}"#,
                SCHEMA_VERSION + 5
            ),
        )
        .expect("tulis");
        let sebelum = std::fs::read_to_string(&path).expect("isi");
        let err = State::load(&path).expect_err("harus ditolak");
        assert!(err.soal_schema(), "galat versi harus ditandai: {err}");
        assert!(err.to_string().contains("newer Larasan"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("isi"),
            sebelum,
            "berkas tidak boleh diubah saat ditolak"
        );

        // Berkas rusak: bukan soal schema, jadi pemulihan masih masuk akal.
        std::fs::write(&path, "{bukan json").expect("tulis rusak");
        let err = State::load(&path).expect_err("harus ditolak");
        assert!(!err.soal_schema(), "berkas rusak bukan galat schema: {err}");
    }

    #[test]
    fn migrasi_mengenali_state_010_sampai_012() {
        // Di 0.1.0 sampai 0.1.2 struct Profile belum punya web_server dan
        // php_version, jadi berkasnya memuat profil tanpa kedua medan itu.
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("state.json");
        let mut json: serde_json::Value = serde_json::from_str(&state_013_014(true)).expect("json");
        if let Some(profiles) = json
            .get_mut("profiles")
            .and_then(|nilai| nilai.as_object_mut())
        {
            for profil in profiles.values_mut() {
                if let Some(objek) = profil.as_object_mut() {
                    objek.remove("web_server");
                    objek.remove("php_version");
                }
            }
        }
        std::fs::write(&path, serde_json::to_string_pretty(&json).expect("json")).expect("tulis");

        let state = State::load(&path).expect("state 0.1.0-0.1.2 harus terbaca");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
        assert!(
            !state.profiles.contains_key("Node") && !state.profiles.contains_key("Python"),
            "profil era 0.1.2 harus ikut dibersihkan: {:?}",
            state.profiles.keys().collect::<Vec<_>>()
        );
        assert!(
            !state.profiles.contains_key("Web klasik"),
            "nama lama harus berganti walau web_server belum ada di berkas"
        );
        assert!(state.profiles.contains_key("Web classic"));
        assert!(
            !state.load_notes.is_empty(),
            "perubahan harus dicatat untuk pengguna"
        );
        assert!(state.profiles.contains_key("punya saya"));
    }

    #[test]
    fn migrasi_mengenali_state_013_dan_014() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("state.json");
        std::fs::write(&path, state_013_014(true)).expect("tulis state lama");

        let state = State::load(&path).expect("state 0.1.3/0.1.4 harus terbaca");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
        assert!(
            !state.profiles.contains_key("Node") && !state.profiles.contains_key("Python"),
            "profil bawaan era postgres harus ikut dibersihkan: {:?}",
            state.profiles.keys().collect::<Vec<_>>()
        );
        assert!(
            !state.profiles.contains_key("Web klasik"),
            "nama lama harus berganti, bukan tertinggal"
        );
        assert!(state.profiles.contains_key("Web classic"));
        assert_eq!(
            state
                .profiles
                .get("Web modern")
                .map(|profil| profil.services.clone()),
            Some(vec!["nginx".to_string(), "php".to_string()]),
            "profil Web modern harus diperbarui, bukan dibiarkan menyebut postgres"
        );
        assert!(
            state.profiles.contains_key("punya saya"),
            "profil buatan pengguna tidak boleh hilang"
        );
        assert_eq!(
            state.sites.get("blog").map(|situs| situs.paused),
            Some(true),
            "situs pengguna harus utuh"
        );
        assert_eq!(
            state.sites.get("blog").map(|situs| situs.note.as_str()),
            Some("catatan saya")
        );
        assert_eq!(
            state
                .load_notes
                .iter()
                .filter(|baris| baris.contains("your own profiles were not changed"))
                .count(),
            3,
            "catatan harus menyebut satu penggantian nama dan dua penghapusan: {:?}",
            state.load_notes
        );

        // State yang sudah dimigrasikan tidak menghasilkan catatan lagi.
        let path2 = dir.path().join("state2.json");
        state.save(&path2).expect("simpan");
        let kedua = State::load(&path2).expect("muat ulang");
        assert!(
            kedua.load_notes.is_empty(),
            "catatan tidak boleh muncul setiap kali dibuka: {:?}",
            kedua.load_notes
        );
    }

    #[test]
    fn state_default_punya_profil_bawaan() {
        let state = State::default();
        assert!(state.profiles.contains_key("Web classic"));
        assert_eq!(state.settings.tld, "test");
    }

    #[test]
    fn pembaruan_otomatis_hidup_untuk_berkas_lama() {
        // Berkas dari versi sebelumnya belum punya field ini. Bawaannya harus
        // hidup: `bool` tanpa serde default akan terbaca `false` dan
        // mematikan fitur diam-diam.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"schema_version":1,"settings":{"tld":"test","theme":"dark"}}"#,
        )
        .expect("tulis");
        let loaded = State::load(&path).expect("muat");
        assert!(loaded.settings.auto_download_updates);
        assert_eq!(loaded.settings.theme, "dark");
    }

    #[test]
    fn simpan_dan_muat_bolak_balik() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("data").join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.set_site_paused("blog", true);
        state.save(&path).expect("simpan");

        let loaded = State::load(&path).expect("muat");
        assert_eq!(loaded.component("php").active, Some("8.3.14".to_string()));
        assert!(loaded.site_state("blog").paused);
    }

    #[test]
    fn file_rusak_tidak_ditimpa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{ rusak").expect("tulis");
        let result = State::load(&path);
        assert!(result.is_err());
        let text = std::fs::read_to_string(&path).expect("masih ada");
        assert_eq!(text, "{ rusak");
    }

    #[test]
    fn file_hilang_menghasilkan_state_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = State::load(&dir.path().join("missing.json")).expect("default");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn simpan_membuat_cadangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let state = State::default();
        state.save(&path).expect("simpan 1");
        state.save(&path).expect("simpan 2");
        assert!(path.with_extension("json.bak").exists());
    }

    #[test]
    fn tld_tidak_sah_dijatuhkan_ke_test_dengan_catatan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.settings.tld = "test\nInclude C:/jahat.conf".to_string();
        state.save(&path).expect("simpan");
        // B-06: TLD yang menyuntikkan direktif tidak boleh mengunci aplikasi.
        let loaded = State::load(&path).expect("aplikasi harus tetap bisa dibuka");
        assert_eq!(loaded.settings.tld, "test");
        assert!(
            loaded.load_notes.iter().any(|note| note.contains("TLD")),
            "banner harus mendapat catatan, dapat: {:?}",
            loaded.load_notes
        );
    }

    #[test]
    fn state_rusak_dipulihkan_dari_cadangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.save(&path).expect("simpan 1");
        state.set_active("php", "8.4.1");
        state.save(&path).expect("simpan 2");
        assert!(path.with_extension("json.bak").exists());
        std::fs::write(&path, "{ rusak").expect("rusakkan");

        let loaded = State::load(&path).expect("cadangan harus dipakai");
        assert_eq!(
            loaded.component("php").active,
            Some("8.3.14".to_string()),
            "isi cadangan yang dipakai"
        );
        assert!(
            loaded
                .load_notes
                .iter()
                .any(|note| note.contains("json.bak")),
            "banner harus menyebut cadangan yang dipakai, dapat: {:?}",
            loaded.load_notes
        );
        // Berkas rusak tidak ditimpa diam-diam.
        assert_eq!(
            std::fs::read_to_string(&path).expect("masih ada"),
            "{ rusak"
        );
    }

    #[test]
    fn cadangan_kedua_dipakai_kalau_cadangan_pertama_rusak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.set_active("php", "8.3.14");
        state.save(&path).expect("simpan 1");
        state.set_active("php", "8.4.1");
        state.save(&path).expect("simpan 2");
        state.set_active("php", "8.4.2");
        state.save(&path).expect("simpan 3");
        assert!(path.with_extension("json.bak2").exists());
        std::fs::write(&path, "{ rusak").expect("rusakkan utama");
        std::fs::write(path.with_extension("json.bak"), "{ rusak juga").expect("rusakkan bak");

        let loaded = State::load(&path).expect("cadangan kedua harus dipakai");
        assert_eq!(
            loaded.component("php").active,
            Some("8.3.14".to_string()),
            "isi cadangan kedua"
        );
    }

    #[test]
    fn state_tanpa_schema_dan_tanpa_desired_running_tetap_dimuat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        // Bentuk berkas dari versi sebelum ada schema_version, desired_running,
        // dan theme.
        let lama = serde_json::json!({
            "settings": { "tld": "lokal", "http_port": 8080 },
            "components": { "php": { "versions": ["8.3.14"], "active": "8.3.14" } },
            "sites": {},
            "profiles": {}
        });
        std::fs::write(&path, serde_json::to_string_pretty(&lama).unwrap()).expect("tulis");

        let loaded = State::load(&path).expect("state lama harus tetap terbuka");
        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert_eq!(loaded.settings.tld, "lokal");
        assert_eq!(loaded.settings.http_port, 8080);
        assert_eq!(
            loaded.settings.backup_keep, 7,
            "nilai bawaan untuk field baru"
        );
        assert!(
            !loaded.profiles.is_empty(),
            "profil bawaan harus dipulihkan saat migrasi"
        );
        assert!(loaded.desired_running.is_empty());
        assert!(loaded.load_notes.is_empty(), "migrasi biasa tidak berisik");
    }

    #[test]
    fn tanggal_dari_hari_mengikuti_kalender() {
        assert_eq!(tanggal_dari_hari(0), (1970, 1, 1));
        assert_eq!(tanggal_dari_hari(365), (1971, 1, 1));
        // 2026-12-18 adalah 20805 hari setelah 1970-01-01.
        assert_eq!(tanggal_dari_hari(20_805), (2026, 12, 18));
    }

    #[test]
    fn berkas_state_rusak_diganti_nama_bukan_dihapus() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{ rusak").expect("tulis");

        let pindah = State::quarantine(&path).expect("pindah").expect("ada");
        assert!(!path.exists(), "berkas lama harus pindah, bukan tinggal");
        assert_eq!(
            std::fs::read_to_string(&pindah).expect("isi"),
            "{ rusak",
            "isi berkas lama harus utuh"
        );
        assert!(
            pindah
                .file_name()
                .map(|nama| nama.to_string_lossy().starts_with("state.json.corrupt-"))
                .unwrap_or(false),
            "nama berkas harus memuat state.json.corrupt-: {:?}",
            pindah
        );
        // Setelah dipindah, Larasan membuka dengan pengaturan bawaan.
        let state = State::load(&path).expect("bawaan");
        assert_eq!(state.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn state_dari_versi_lebih_baru_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let state = State {
            schema_version: SCHEMA_VERSION + 5,
            ..State::default()
        };
        state.save(&path).expect("simpan");
        assert!(
            State::load(&path).is_err(),
            "state dari versi lebih baru tidak boleh dimuat sebagai state sekarang"
        );
    }

    #[test]
    fn state_lama_dengan_postgres_port_tetap_terbuka() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        // Bentuk berkas dari versi yang masih mengelola PostgreSQL: field
        // postgres_port ada di dalam settings. Field yang tidak dikenal harus
        // diabaikan, bukan membuat seluruh state ditolak.
        let lama = serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "settings": {
                "tld": "test",
                "http_port": 8080,
                "https_port": 8443,
                "mysql_port": 3307,
                "postgres_port": 5433,
                "php_fastcgi_port": 9001,
                "web_server": "nginx",
                "hosts_path": null,
                "backup_keep": 5,
                "autostart_on_launch": false,
                "system_php_dir": null,
                "theme": "dark"
            },
            "components": {},
            "sites": {},
            "profiles": {},
            "desired_running": { "mysql": true, "postgres": true }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&lama).unwrap()).expect("tulis");

        let loaded = State::load(&path).expect("berkas pengaturan lama harus tetap terbuka");
        assert_eq!(loaded.settings.http_port, 8080);
        assert_eq!(loaded.settings.mysql_port, 3307);
        assert_eq!(loaded.settings.php_fastcgi_port, 9001);
        assert_eq!(loaded.settings.web_server, "nginx");
        assert_eq!(loaded.settings.backup_keep, 5);
        assert_eq!(loaded.settings.theme, "dark");
        assert!(
            loaded.load_notes.is_empty(),
            "field yang tidak dikenal tidak boleh menjadi catatan galat: {:?}",
            loaded.load_notes
        );

        // Saat disimpan ulang, field yang sudah tidak ada tidak ditulis lagi.
        loaded.save(&path).expect("simpan ulang");
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert!(
            !isi.contains("postgres_port"),
            "state baru tidak boleh lagi memuat postgres_port: {isi}"
        );
    }

    #[test]
    fn state_dengan_tld_sah_dimuat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = State::default();
        state.settings.tld = "lokal".to_string();
        state.save(&path).expect("simpan");
        let loaded = State::load(&path).expect("muat");
        assert_eq!(loaded.settings.tld, "lokal");
    }
    /// B-16 sebenarnya: JSON yang sah tetapi TANPA settings ("{}" atau hanya
    /// schema_version) tidak boleh diterima diam-diam sebagai pengaturan
    /// bawaan. Uji ini merah kalau pemeriksaan "settings" dicabut.
    #[test]
    fn state_tanpa_settings_tidak_diterima_diam_diam() {
        let dir = crate::testutil::tempdir_aman();
        for isi in [
            "{}",
            "{\"schema_version\": 3}",
            "{\"schema_version\": 3, \"settings\": {}}",
        ] {
            let path = dir.path().join("state.json");
            std::fs::write(&path, isi).expect("tulis");
            let state = State::load(&path).expect("aplikasi tetap bisa dibuka");
            assert!(
                state
                    .load_notes
                    .iter()
                    .any(|note| note.contains("no settings")),
                "state tanpa settings harus dilaporkan, isinya {isi}: {:?}",
                state.load_notes
            );
            assert!(
                state
                    .load_notes
                    .iter()
                    .any(|note| note.contains("default settings")),
                "pengguna harus tahu aplikasi memakai pengaturan bawaan: {:?}",
                state.load_notes
            );
        }
    }

    /// B-16: berkas state 0 byte dibedakan dari berkas yang tidak ada. Yang
    /// kosong dibuka dengan pengaturan bawaan DAN dicatat; yang tidak ada
    /// dibuka diam-diam. Uji ini merah kalau keduanya kembali disamakan.
    #[test]
    fn state_kosong_dibuka_dengan_catatan_bukan_sebagai_rusak() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("state.json");
        std::fs::write(&path, "").expect("kosong");
        let state = State::load(&path).expect("state 0 byte tidak boleh menolak dibuka");
        assert!(
            state
                .load_notes
                .iter()
                .any(|note| note.contains("is empty")),
            "berkas kosong harus dicatat: {:?}",
            state.load_notes
        );
        // Berkas yang tidak ada: bawaan, tanpa catatan.
        let tidak_ada = dir.path().join("tidak-ada.json");
        let state = State::load(&tidak_ada).expect("tanpa berkas");
        assert!(
            state.load_notes.is_empty(),
            "berkas yang belum ada bukan kerusakan: {:?}",
            state.load_notes
        );
    }

    /// Simpan yang gagal tidak meninggalkan berkas sementara 0 byte di folder
    /// data.
    #[test]
    fn simpan_gagal_tidak_meninggalkan_berkas_sementara() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("state.json");
        // Direktori di tempat berkas: rename ke sana pasti gagal.
        std::fs::create_dir_all(&path).expect("direktori");
        let state = State::default();
        assert!(state.save(&path).is_err(), "simpan harus gagal");
        assert!(
            !dir.path().join("state.json.tmp").exists(),
            "berkas sementara harus dibersihkan"
        );
    }
}
