//! Lapisan yang menyatukan semuanya: state, service, situs, komponen.
//!
//! Lapisan UI (Tauri) hanya memanggil fungsi di sini, supaya semua keputusan
//! penting tetap berada di kode yang bisa dites.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::backup;
use crate::catalog::Component;
use crate::dbinit;
use crate::download::{self, Fetcher, InstallReport};
use crate::error::{Error, Result};
use crate::hosts;
use crate::logs;
use crate::ngrok;
use crate::paths::Layout;
use crate::phpini::{self, Extension};
use crate::platform;
use crate::process::{ServiceManager, ServiceSpec, ServiceStatus};
use crate::procfile;
use crate::quicksite::{self, QuickAppKind, QuickAppPlan};
use crate::ssl;
use crate::state::{Settings, State};
use crate::version;
use crate::vhost::{self, Site};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SiteView {
    pub name: String,
    pub url: String,
    pub root: PathBuf,
    pub paused: bool,
    pub tls: bool,
    pub php: bool,
    /// Versi PHP yang dipakai situs ini. `None` untuk situs tanpa PHP atau
    /// situs yang mengikuti versi aktif.
    pub php_version: Option<String>,
    /// Satu kalimat untuk pengguna kalau versi PHP situs ini gagal dinyalakan.
    /// `None` berarti tidak ada masalah; masalah lama tidak boleh menempel
    /// setelah versinya berhasil dinyalakan.
    pub php_masalah: Option<String>,
    /// Satu kalimat untuk pengguna kalau sertifikat situs ini sudah
    /// kedaluwarsa: tanggalnya, dan dua jalan keluar yang tersedia.
    #[serde(default)]
    pub tls_masalah: Option<String>,
    /// Akar dokumen relatif terhadap folder situs (`public` untuk Laravel).
    /// `None` berarti folder situs itu sendiri.
    pub document_root: Option<String>,
    /// Akar dokumen efektif, siap ditampilkan ke pengguna.
    pub document_root_path: PathBuf,
    /// Situs WordPress yang belum punya `.htaccess`: WordPress baru menulis
    /// berkas itu setelah Settings > Permalinks disimpan sekali, dan tanpa itu
    /// tautan situs tetap berbentuk `?p=123`.
    pub butuh_htaccess: bool,
    /// Port yang benar-benar didengarkan virtual host situs ini, dibaca dari
    /// berkas vhost-nya. `ports` kosong berarti berkasnya tidak terbaca dan
    /// UI menulis "unknown" beserta berkas yang dicoba.
    #[serde(default)]
    pub port: Option<crate::port_aktif::PortTerbaca>,
    /// Port FastCGI PHP situs ini, dibaca dari berkas vhost yang sama. `None`
    /// untuk situs tanpa PHP.
    #[serde(default)]
    pub port_php: Option<crate::port_aktif::PortTerbaca>,
}

impl SiteView {
    pub fn from_site(site: &Site, settings: &Settings) -> Self {
        Self {
            name: site.name.clone(),
            url: vhost::site_url_with_port(
                &site.name,
                &settings.tld,
                site.tls,
                if site.tls {
                    settings.https_port
                } else {
                    settings.http_port
                },
            ),
            root: site.root.clone(),
            paused: site.paused,
            tls: site.tls,
            php: site.php,
            php_version: site.php_version.clone(),
            php_masalah: None,
            tls_masalah: None,
            document_root: site.docroot.as_deref().map(|akar| {
                akar.strip_prefix(&site.root)
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| akar.to_string_lossy().replace('\\', "/"))
            }),
            document_root_path: site.akar_dokumen().to_path_buf(),
            butuh_htaccess: butuh_htaccess(site.akar_dokumen()),
            // Port diisi engine dari berkas vhost; di sini belum ada layout.
            port: None,
            port_php: None,
        }
    }
}

/// Port yang dipakai satu situs, dari berkas vhost-nya.
///
/// Larasan menulis blok HTTP lebih dulu lalu blok HTTPS, jadi situs TLS
/// memakai angka kedua kalau ada. Kalau blok HTTPS tidak ada (mis. sertifikatnya
/// hilang sehingga situs turun ke HTTP), situsnya dilayani blok pertama.
fn port_situs_terpakai(port: &crate::port_aktif::PortTerbaca, tls: bool) -> Option<u16> {
    if tls {
        return port.ports.get(1).copied().or_else(|| port.utama());
    }
    port.utama()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentView {
    pub id: String,
    pub display: String,
    pub installed: Vec<String>,
    /// Versi yang foldernya ada di disk tetapi berkas programnya tidak. UI
    /// menyebutnya apa adanya, bukan "Installed".
    #[serde(default)]
    pub tanpa_program: Vec<String>,
    pub active: Option<String>,
    /// SHA-256 yang akan dipakai Repair untuk versi aktif: yang tercatat saat
    /// versi itu dipasang, atau yang ditanam di aplikasi. UI memakainya untuk
    /// mengisi kolom checksum, jadi pengguna yang menekan Repair tidak perlu
    /// menyalin nilai yang sudah ada di dalam aplikasi.
    #[serde(default)]
    pub repair_checksum: Option<String>,
    /// Port FastCGI tiap versi PHP yang terpasang. Peta ini yang membuat
    /// pengguna mengerti kenapa vhost situsnya menunjuk 9001: setiap versi
    /// punya port sendiri yang tetap, bukan port milik versi yang aktif.
    #[serde(default)]
    pub ports: std::collections::BTreeMap<String, u16>,
}

/// Jumlah catatan panel yang ditampilkan sekaligus. Catatan adalah keadaan
/// yang masih berlaku, jadi ia bertahan - tetapi sesi panjang tidak boleh
/// menumpuknya tanpa batas.
const BATAS_CATATAN: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub root: PathBuf,
    pub services: Vec<ServiceStatus>,
    pub sites: Vec<SiteView>,
    pub components: Vec<ComponentView>,
    pub settings: Settings,
    pub elevated: bool,
    pub hosts_path: PathBuf,
    pub notes: Vec<String>,
    /// Keterangan sambungan database awal (user, database, port, berkas sandi).
    pub databases: Vec<dbinit::Access>,
    /// Waktu backup otomatis terakhir yang berhasil (detik epoch).
    #[serde(default)]
    pub backup_terakhir_detik: Option<u64>,
    /// Kegagalan backup otomatis terakhir, kalau ada.
    #[serde(default)]
    pub backup_gagal_terakhir: Option<String>,
    /// Waktu backup otomatis terakhir per mesin, untuk panel.
    #[serde(default)]
    pub backup_terakhir_per_mesin: std::collections::BTreeMap<String, u64>,
    /// Kegagalan backup otomatis terakhir per mesin.
    #[serde(default)]
    pub backup_gagal_per_mesin: std::collections::BTreeMap<String, String>,
    /// Folder proyek pengguna (`Documents\Larasan\www` pada pemasangan biasa).
    pub www_path: PathBuf,
    /// Peringatan tetap: folder proyek masih di dalam folder pemasangan, jadi
    /// hilang kalau aplikasi dicopot. `None` berarti lokasinya aman.
    pub peringatan_lokasi: Option<String>,
    /// Kegagalan migrasi data lama: lokasi, sebab, dan tombol coba lagi.
    #[serde(default)]
    pub migrasi_gagal: Option<String>,
    /// Peringatan folder proyek di OneDrive. `None` berarti tidak ada atau
    /// sudah disetujui pengguna.
    #[serde(default)]
    pub peringatan_onedrive: Option<String>,
    /// Berkas hosts membawa atribut hanya-baca. Situs tetap jalan; hanya nama
    /// domain lokal yang belum tertulis.
    #[serde(default)]
    pub hosts_hanya_baca: bool,
    /// Folder data lama dan baru untuk layar kegagalan migrasi.
    #[serde(default)]
    pub folder_data_lama: Option<PathBuf>,
    #[serde(default)]
    pub folder_data_baru: Option<PathBuf>,
}

/// Profil seperti yang dilihat UI: isinya, plus apakah profil itu bawaan.
///
/// Penandanya dihitung di sini, bukan disimpan di state dan bukan disalin ke
/// UI: daftar nama bawaan hanya ada di satu tempat (`profiles::bawaan`), jadi
/// tombol Delete di UI tidak perlu tahu namanya sendiri.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileView {
    #[serde(flatten)]
    pub profil: crate::profiles::Profile,
    pub bawaan: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActionReport {
    pub started: Vec<String>,
    pub failed: Vec<String>,
    pub skipped: Vec<String>,
    /// Service yang dihentikan karena tidak ada di profil yang dinyalakan.
    /// Kosong pada laporan yang bukan perpindahan profil.
    #[serde(default)]
    pub stopped: Vec<String>,
    pub notes: Vec<String>,
}

/// Tunnel ngrok untuk satu situs, seperti yang dilaporkan ke UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NgrokTunnel {
    /// Situs yang diekspos.
    pub site: String,
    /// Host header yang dikirim ngrok, mis. "blog.test".
    pub host: String,
    /// Situs yang tadinya diekspos, kalau tunnel ini menggantikannya.
    pub replaced: Option<String>,
    pub log_path: String,
}

/// Satu proses dari `Procfile` sebuah situs, seperti yang dilihat UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SiteService {
    /// Nama entri di Procfile (`web`, `worker`, ...).
    pub name: String,
    /// Id layanan yang dipakai untuk menyalakan dan menghentikan.
    pub id: String,
    /// Perintah apa adanya dari Procfile.
    pub command: String,
    pub running: bool,
    /// Berkas log yang menerima keluaran proses ini.
    pub log_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncReport {
    pub sites: Vec<SiteView>,
    pub hosts_changed: bool,
    pub files_written: usize,
    pub skipped_folders: Vec<String>,
    /// Web server yang dimuat ulang setelah vhost ditulis, kalau ada.
    pub reloaded: Option<String>,
    /// Alasan reload tidak dilakukan: "not-running" atau "not-installed".
    pub reload_skipped: Option<String>,
    /// B-10: baris hosts milik pengguna (di luar blok Larasan) yang memetakan
    /// hostname situs ke alamat lain. Tidak diubah, hanya dilaporkan.
    #[serde(default)]
    pub hosts_conflicts: Vec<String>,
    /// t8: httpd.conf dipaksa mendengarkan 127.0.0.1 saja. UI memakainya untuk
    /// memberi tahu bahwa situs tidak bisa dibuka dari perangkat lain di
    /// jaringan, dan sebabnya.
    #[serde(default)]
    pub listen_loopback_forced: bool,
    /// Situs yang vhost-nya sengaja TIDAK ditulis ulang karena akar dokumen
    /// tersimpannya tidak lagi ada. Berkas lama dipertahankan; daftar ini
    /// menjelaskan mengapa.
    #[serde(default)]
    pub vhost_dilewati: Vec<String>,
}

/// Catatan berkas pendukung nginx yang pernah disalin Larasan: hash sumber
/// saat disalin, dan hash isi tujuan sesudah disalin. Dipakai untuk memutuskan
/// boleh-tidaknya berkas tujuan ditimpa versi nginx yang baru (N-25).
#[derive(Debug, Default, Serialize, Deserialize)]
struct SupportLedger {
    #[serde(default)]
    files: BTreeMap<String, SupportEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SupportEntry {
    source_sha256: String,
    copied_sha256: String,
}

/// Satu baris hasil pemeriksaan ekstensi PHP sesudah PHP dinyalakan: nama
/// ekstensi, apakah ia diminta aktif di php.ini, dan apakah PHP benar-benar
/// memuatnya (`php -m`). `loaded: None` berarti belum diperiksa.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EkstensiPhp {
    pub name: String,
    pub enabled: bool,
    pub loaded: Option<bool>,
}

/// Ekstensi yang dinyalakan saat php.ini dibuat. Dipilih untuk pengembangan
/// web: WordPress butuh mysqli, Laravel butuh pdo_mysql/mbstring/openssl, dan
/// hampir semua proyek butuh curl, gd, zip, intl, fileinfo, exif, sockets.
/// Setiap nama hanya ditulis kalau DLL-nya benar-benar ada di folder `ext`
/// versi itu: baris `extension=` yang DLL-nya hilang membuat PHP menolak
/// start, dan itu jauh lebih buruk daripada satu ekstensi mati.
pub const EKSTENSI_BAWAAN: [&str; 11] = [
    "mysqli",
    "pdo_mysql",
    "curl",
    "mbstring",
    "openssl",
    "gd",
    "zip",
    "intl",
    "fileinfo",
    "exif",
    "sockets",
];

/// Penanda bahwa Larasan sudah menyalakan ekstensi bawaan pada php.ini ini.
/// Tanpa penanda, pengguna yang sengaja mematikan semua ekstensi akan
/// mendapatkannya kembali setiap aplikasi dibuka.
const PENANDA_EKSTENSI: &str = "; larasan: default extensions enabled";

/// Batas ukuran satu berkas log situs sebelum diputar, dan jumlah berkas lama
/// yang disimpan.
pub const BATAS_LOG_SITUS: u64 = 10 * 1024 * 1024;
pub const SIMPAN_LOG_SITUS: usize = 3;

pub struct Larasan {
    layout: Layout,
    state: State,
    manager: ServiceManager,
    hosts_path: PathBuf,
    /// Hak Administrator tidak berubah selama proses hidup, dan memeriksanya
    /// berarti membuat proses `net session` baru. Jadi dihitung sekali.
    elevated: bool,
    /// Pekerjaan database yang sedang berjalan ("backup" atau "restore").
    ///
    /// Hanya di memori. Dua dump yang berjalan bersamaan bisa saling menimpa
    /// berkas sementaranya, dan backup otomatis yang mulai di tengah restore
    /// memotret database yang setengah dipulihkan.
    sibuk: Option<&'static str>,
    /// Versi PHP yang gagal dinyalakan, beserta kalimat untuk situs yang
    /// memakainya. Hanya ada di memori: sesudah aplikasi dibuka lagi,
    /// kenyataannya dibaca ulang dari status proses.
    php_gagal: std::collections::BTreeMap<String, String>,
    /// Hasil `php -m` terakhir, diisi sesudah PHP dinyalakan. Hanya di memori:
    /// kenyataannya dibaca ulang setiap kali PHP start.
    ekstensi_php: Vec<EkstensiPhp>,
    /// Kegagalan migrasi folder lama ke lokasi pengguna. Selama ini terisi,
    /// aplikasi sedang memakai pengaturan bawaan padahal data lama ada, jadi
    /// UI harus menampilkan layar dengan lokasi lama, sebabnya, dan tombol
    /// coba lagi. Tidak boleh hanya jadi catatan.
    migrasi_gagal: Option<String>,
}

/// Perintah inisialisasi datadir MariaDB untuk satu paket yang terpasang.
///
/// Nama alatnya berbeda antar paket: paket MariaDB 11.x memakai
/// `mariadb-install-db.exe`, paket lama `mysql_install_db.exe`, dan paket tanpa
/// alat instalasi hanya membawa servernya (`mariadbd.exe` di paket Linux,
/// `mysqld.exe` di paket Windows) yang bisa dipakai dengan `--bootstrap`.
/// Dipisah dari `init_mariadb` supaya pilihannya bisa diuji tanpa menjalankan
/// program Windows.
fn perintah_init_mariadb(
    base: &std::path::Path,
    data: &std::path::Path,
    tmp: &std::path::Path,
) -> Result<std::process::Command> {
    let installer = ["mariadb-install-db.exe", "mysql_install_db.exe"]
        .iter()
        .map(|nama| base.join("bin").join(nama))
        .find(|jalur| jalur.exists());
    if let Some(installer) = installer {
        let mut cmd = std::process::Command::new(&installer);
        // Alat ini TIDAK menerima --basedir (itu opsi mariadbd/mysqld); ia
        // menurunkan basedir dari lokasi binernya sendiri. Memberinya
        // --basedir membuat MariaDB berhenti dengan "unknown variable
        // 'basedir=...'". Basedir tetap ditulis di my.ini oleh
        // ensure_mysql_conf, jadi servernya tetap tahu letaknya.
        cmd.arg(format!("--datadir={}", data.display()));
        return Ok(cmd);
    }
    let server = ["mariadbd.exe", "mysqld.exe"]
        .iter()
        .map(|nama| base.join("bin").join(nama))
        .find(|jalur| jalur.exists());
    let Some(server) = server else {
        // Dulu ketiadaan keduanya berakhir dengan Ok(()) tanpa inisialisasi.
        // Akibatnya datadir tetap kosong, server menyala lalu langsung mati,
        // dan Start all melaporkan sukses padahal MariaDB berhenti. Sekarang
        // sebabnya disebut, jadi laporan Start all memuatnya sebagai kegagalan.
        return Err(Error::process(format!(
            "MariaDB data directory could not be initialised: no mariadb-install-db.exe, mysql_install_db.exe, mariadbd.exe, or mysqld.exe was found in {}. Install MariaDB again from Components; Larasan tries again on the next Start all, so the application itself does not need to be reinstalled.",
            base.join("bin").display()
        )));
    };
    std::fs::create_dir_all(tmp).map_err(|e| Error::io(tmp, e))?;
    let bootstrap = tmp.join("mariadb-bootstrap.sql");
    std::fs::write(&bootstrap, "SELECT 1;\n").map_err(|e| Error::io(&bootstrap, e))?;
    let mut cmd = std::process::Command::new(&server);
    cmd.arg(format!("--basedir={}", base.display()))
        .arg(format!("--datadir={}", data.display()))
        .arg("--bootstrap")
        .stdin(std::fs::File::open(&bootstrap).map_err(|e| Error::io(&bootstrap, e))?);
    Ok(cmd)
}

/// Penjalan perintah dump cadangan pengaman.
///
/// Dipisah dari `backup::run` supaya uji bisa menyuntikkan penjalan tiruan.
/// Uji yang menulis program tiruan ke disk lalu menjalankannya balapan
/// dengan fork uji lain (Text file busy), dan retry hanya menyembunyikan
/// balapan itu, bukan menghilangkannya.
pub trait PenjalanDump {
    fn jalankan(&self, command: &backup::BackupCommand) -> Result<std::path::PathBuf>;
}

/// Penjalan sungguhan: menjalankan mysqldump di mesin ini.
pub struct DumpSungguhan;

impl PenjalanDump for DumpSungguhan {
    fn jalankan(&self, command: &backup::BackupCommand) -> Result<std::path::PathBuf> {
        backup::run(command)
    }
}

/// Apakah server menerima sandi tersimpan untuk superuser.
///
/// `PGPASSWORD` dipakai supaya sandi tidak pernah masuk argumen perintah.
fn sandi_diterima(
    psql: &std::path::Path,
    port: u16,
    sandi: &str,
) -> std::result::Result<bool, String> {
    let mut command = std::process::Command::new(psql);
    command.args(crate::postgres::argumen_psql(port, "SELECT 1;"));
    command.env("PGPASSWORD", sandi);
    command.stdin(std::process::Stdio::null());
    crate::platform::hide_console(&mut command);
    let output = crate::platform::jalankan_dengan_ulang_etxtbsy(&mut command)
        .map_err(|err| format!("psql could not be started: {err}"))?;
    Ok(output.status.success())
}

/// Membersihkan keluaran galat psql sebelum ditampilkan atau dicatat.
///
/// psql mencetak potongan pernyataan yang gagal ("LINE 1: ALTER ROLE ...
/// PASSWORD '...'"), dan potongan itu memuat sandi. Yang berguna bagi pembaca
/// hanya kode galat dan kalimat sebabnya, jadi baris pernyataan dibuang dan
/// sisa sandi diganti penanda.
fn bersihkan_galat_psql(mentah: &str, sandi: &str) -> String {
    let mut baris_bersih: Vec<String> = Vec::new();
    for baris in mentah.lines() {
        let diganti = baris.replace(sandi, "[hidden]");
        let atas = diganti.trim_start().to_uppercase();
        // Baris potongan pernyataan: tidak berguna dan asalnya memuat sandi.
        if atas.starts_with("LINE ") || atas.starts_with("DETAIL:") {
            continue;
        }
        baris_bersih.push(diganti.trim_end().to_string());
    }
    let hasil = baris_bersih.join("\n").trim().to_string();
    if hasil.is_empty() {
        "psql failed without a message Larasan can show".to_string()
    } else {
        hasil
    }
}

/// Menjalankan psql dengan SQL lewat stdin, bukan lewat argumen.
///
/// Dipakai untuk SQL yang memuat kata sandi: `ALTER ROLE ... PASSWORD` dan
/// pernyataan pembuatan pengguna contoh. Sandi di argumen terlihat di daftar
/// proses; di stdin tidak.
fn jalankan_psql_sql(
    psql: &std::path::Path,
    port: u16,
    sql: &str,
    envs: &[(String, String)],
) -> std::io::Result<std::process::Output> {
    use std::io::Write as _;
    let mut sisa_ulang = 1;
    loop {
        let mut command = std::process::Command::new(psql);
        command.args(crate::postgres::argumen_psql_stdin(port));
        for (kunci, nilai) in envs {
            command.env(kunci, nilai);
        }
        command.stdin(std::process::Stdio::piped());
        // Tanpa ini, `wait_with_output` tidak menangkap apa pun: `spawn`
        // mewarisi stdout/stderr induk, berbeda dari `output`.
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        crate::platform::hide_console(&mut command);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) if err.raw_os_error() == Some(26) && sisa_ulang > 0 => {
                // ETXTBSY: berkas yang baru ditulis masih dipakai proses lain.
                sisa_ulang -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            Err(err) => return Err(err),
        };
        if let Some(mut stdin) = child.stdin.take() {
            // psql bisa berhenti lebih dulu; statusnya yang menentukan hasil,
            // jadi galat tulis di sini bukan kegagalan tersendiri.
            let _ = stdin.write_all(sql.as_bytes());
        }
        return child.wait_with_output();
    }
}

/// Jalur program dan baris perintah sebuah proses, kalau bisa dibaca.
///
/// Yang tidak terbaca dikembalikan `None`: bukti yang tidak ada tidak boleh
/// diganti tebakan.
fn info_proses(pid: u32) -> (Option<std::path::PathBuf>, Option<String>) {
    #[cfg(unix)]
    {
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline"))
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).replace('\0', " "));
        (exe, cmdline)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        (None, None)
    }
}

/// Waktu mulai sebuah proses (detik epoch), kalau bisa dibaca.
///
/// Dipakai sebagai bukti tambahan saat hanya nama program yang dikenal: PID
/// yang dipakai ulang oleh proses lain punya waktu mulai yang berbeda dari
/// waktu di `postmaster.pid`. Di Windows tidak dibaca, jadi jalur nama-saja di
/// sana tidak pernah lolos - prosesnya dibiarkan, bukan dibunuh.
fn waktu_mulai_proses(pid: u32) -> Option<u64> {
    #[cfg(unix)]
    {
        // /proc/<pid>/stat memuat waktu mulai dalam clock tick sejak boot
        // (medan ke-22), dan /proc/uptime memberi umur boot dalam detik.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let sesudah_nama = stat.rsplit(')').next()?;
        let medan: Vec<&str> = sesudah_nama.split_whitespace().collect();
        // Medan pertama sesudah ")" adalah state (medan 3), jadi medan 22 ada
        // di indeks 19.
        let tick: u64 = medan.get(19)?.parse().ok()?;
        let uptime: f64 = std::fs::read_to_string("/proc/uptime")
            .ok()?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        let per_detik = 100.0f64; // USER_HZ pada Linux x86_64
        let umur_proses = tick as f64 / per_detik;
        let boot = now_epoch() as f64 - uptime;
        Some((boot + umur_proses).max(0.0) as u64)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        None
    }
}

/// Waktu sekarang dalam detik epoch. Hanya dipakai perhitungan waktu mulai
/// proses di jalur unix, jadi cfg-nya sama dengan pemakainya: fungsi yang mati
/// di build Windows membuat clippy -D warnings gagal di sana.
#[cfg(unix)]
fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|durasi| durasi.as_secs())
        .unwrap_or(0)
}

/// Nama program sebuah proses, kalau hanya nama yang bisa dibaca.
fn nama_proses(pid: u32) -> Option<String> {
    #[cfg(windows)]
    {
        let keluaran = std::process::Command::new("tasklist.exe")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let teks = String::from_utf8_lossy(&keluaran.stdout).to_string();
        let nama = teks
            .lines()
            .next()?
            .split(',')
            .next()?
            .trim()
            .trim_matches('"')
            .to_string();
        if nama.is_empty() {
            None
        } else {
            Some(nama)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// Penjaga jendela trust PostgreSQL.
///
/// Selama hidupnya `pg_hba.conf` berisi aturan sementara (trust) dan server
/// mungkin menyala dengan aturan itu sudah terbaca di memori. Saat ditutup -
/// jalur normal, galat, atau panic - penjaga mengembalikan aturan Larasan dan
/// menghentikan server yang dinyalakan jalur ini. Pembersihannya satu tempat,
/// bukan urutan panggilan yang harus diingat di setiap cabang.
struct JendelaTrust<'a> {
    hba: std::path::PathBuf,
    manager: &'a mut crate::process::ServiceManager,
    /// Jalur ini yang menyalakan server dan belum menyerahkan urusannya ke
    /// langkah terakhir.
    dinyalakan: bool,
    /// Langkah terakhir sudah mengurus server sendiri.
    selesai: bool,
    /// Berkas sandi yang baru dibuat dan belum dipakai server.
    sandi_baru: Option<std::path::PathBuf>,
    /// Server sudah memakai sandi itu, jadi berkasnya harus disimpan.
    sandi_terpakai: bool,
    sudah_ditutup: bool,
}

/// Apa yang dilakukan penjaga saat ditutup, untuk dilaporkan pemanggil.
#[derive(Default)]
struct BersihTrust {
    server_dihentikan: bool,
    galat_pulih: Option<String>,
}

impl<'a> JendelaTrust<'a> {
    fn buka(manager: &'a mut crate::process::ServiceManager, hba: &std::path::Path) -> Self {
        Self {
            hba: hba.to_path_buf(),
            manager,
            dinyalakan: false,
            selesai: false,
            sandi_baru: None,
            sandi_terpakai: false,
            sudah_ditutup: false,
        }
    }

    fn nyalakan(&mut self, id: &str) -> std::result::Result<(), String> {
        self.manager
            .start(id)
            .map(|_| {
                self.dinyalakan = true;
            })
            .map_err(|err| err.to_string())
    }

    fn hentikan(&mut self, id: &str) {
        let _ = self.manager.stop(id);
        self.dinyalakan = false;
    }

    fn catat_sandi_baru(&mut self, path: &std::path::Path) {
        self.sandi_baru = Some(path.to_path_buf());
    }

    fn sandi_dipakai(&mut self) {
        self.sandi_terpakai = true;
    }

    fn selesai(&mut self) {
        self.selesai = true;
        self.dinyalakan = false;
    }

    /// Membersihkan sekali, dan mengembalikan apa yang terjadi supaya galatnya
    /// bisa menyebut keadaan yang sebenarnya.
    fn tutup(&mut self) -> BersihTrust {
        if self.sudah_ditutup {
            return BersihTrust::default();
        }
        self.sudah_ditutup = true;
        let mut bersih = BersihTrust::default();
        // pg_hba dipulihkan apa pun yang terjadi. Kegagalannya TIDAK ditelan:
        // trust yang tertinggal di disk adalah kebocoran, jadi pemanggil harus
        // bisa menyebutnya.
        if let Err(err) =
            crate::paths::write_atomic(&self.hba, crate::postgres::isi_pg_hba().as_bytes())
        {
            bersih.galat_pulih = Some(format!(
                "pg_hba.conf could not be restored to Larasan's rules ({err}), so the temporary rules may still be in that file"
            ));
        }
        // Sandi baru yang tidak sempat dipakai server dibuang: menyimpannya
        // berarti aplikasi memegang sandi yang tidak dikenal server.
        if !self.sandi_terpakai {
            if let Some(path) = self.sandi_baru.take() {
                let _ = std::fs::remove_file(path);
            }
        }
        if !self.selesai && self.dinyalakan {
            let _ = self.manager.stop(crate::postgres::ID);
            bersih.server_dihentikan = true;
        }
        bersih
    }
}

impl Drop for JendelaTrust<'_> {
    fn drop(&mut self) {
        // Jaring terakhir: panic di tengah jendela trust tetap membersihkan.
        let _ = self.tutup();
    }
}

impl Larasan {
    pub fn open(layout: Layout) -> Result<Self> {
        // U-1: pemasangan lama menyimpan proyek dan data di dalam folder
        // pemasangan, dan uninstaller menghapus folder itu. Pindahkan sekali
        // sebelum apa pun dibaca, lalu catat hasilnya.
        // Penunjuk folder yang rusak atau menunjuk folder hilang: jangan
        // memindahkan apa pun ke tempat yang tidak jelas, dan jangan diam-diam
        // memakai lokasi bawaan. Layar kegagalan yang sama dipakai.
        // Sisa proses dari sesi yang mati mendadak (Apache, PHP, mysqld)
        // memegang folder di dalam folder aplikasi. Di Windows folder yang
        // dipegang proses lain tidak bisa dipindah, jadi pembersihan harus
        // berjalan sebelum migrasi, bukan sesudahnya seperti dulu.
        let mut manager = ServiceManager::new(layout.clone());
        let sisa_proses = if layout.penunjuk_gagal().is_some() {
            Vec::new()
        } else {
            manager.cleanup_orphans()
        };
        let migrasi = if layout.penunjuk_gagal().is_some() {
            Vec::new()
        } else {
            layout.migrasi_sekali()
        };
        layout.ensure()?;
        let mut state = State::load(&layout.state_file())?;
        let elevated = platform::is_elevated();
        // Penjaga ACL: aplikasi yang berjalan sebagai Administrator dari folder
        // yang bisa ditulisi pengguna lain menyerahkan hak Administrator kepada
        // siapa pun yang bisa menaruh berkas di folder itu.
        if elevated {
            periksa_folder_aman(&layout, &mut state.load_notes)?;
        }
        // Sisa PostgreSQL dari versi sebelumnya dibersihkan sekali, setelah
        // penjaga di atas meloloskan folder ini: aplikasi yang menolak dibuka
        // tidak boleh menghapus apa pun lebih dulu. Hasilnya ikut tampil di
        // banner supaya pengguna bisa memastikan folder lamanya hilang.
        if let Some(laporan) = crate::cleanup::bersihkan_sekali(&layout) {
            state.load_notes.push(laporan.message.clone());
        }
        // Proses yang dibersihkan sebelum migrasi ikut dilaporkan: pengguna
        // perlu tahu folder lamanya baru bisa dipindah setelah itu.
        for item in sisa_proses {
            state.load_notes.push(format!(
                "stopped a leftover process before moving your folders: {item}"
            ));
        }
        let hosts_path = state
            .settings
            .hosts_path
            .clone()
            .unwrap_or_else(platform::default_hosts_path);
        let mut engine = Self {
            layout,
            state,
            manager,
            hosts_path,
            elevated,
            sibuk: None,
            php_gagal: std::collections::BTreeMap::new(),
            ekstensi_php: Vec::new(),
            migrasi_gagal: None,
        };
        // Crash di antara dua rename penukaran meninggalkan folder versi di
        // `.lama-*` tanpa folder versi. Dipulihkan saat aplikasi dibuka, jadi
        // pengguna tidak melihat "the Apache folder ... has no bin/httpd.exe"
        // padahal salinan lengkapnya ada di sebelahnya.
        if let Some(pesan) = engine.pulihkan_cadangan_versi() {
            engine.state.load_notes.push(pesan);
        }
        for pesan in engine.rekonsiliasi_versi_komponen() {
            engine.state.load_notes.push(pesan);
        }
        for catatan in &migrasi {
            crate::cleanup::catat(&engine.layout, catatan);
            engine.state.load_notes.push(catatan.clone());
        }
        engine.migrasi_gagal = engine.hitung_migrasi_gagal(&migrasi);
        if engine.migrasi_gagal.is_none() {
            if let Some(pesan) = engine.layout.penunjuk_gagal() {
                engine.migrasi_gagal = Some(pesan.to_string());
            }
        }
        if let Some(pesan) = engine.catatan_situs_setengah_jadi() {
            engine.state.load_notes.push(pesan);
        }
        engine.rebuild_specs();
        // P4: uninstaller versi lama menghapus entri autostart dan pengecualian
        // /UPDATE-nya hanya berlaku saat pembaruan, jadi pemasangan manual di
        // atas versi lama menghilangkannya diam-diam. Niat pengguna sekarang
        // disimpan di state, dan entri yang hilang dipasang ulang saat aplikasi
        // dibuka. State lama yang belum menyimpan niat tidak dianggap mati:
        // keadaan sebenarnya dibaca dari registry lalu disimpan.
        engine.rekonsiliasi_autostart();
        // Cadangan vhost versi lama ada di folder vhost, yang ikut terhapus saat
        // pencopotan dan pemasangan ulang. Sekali jalan dipindahkan ke folder
        // data, dan berkas lama hanya dihapus kalau salinannya terbukti sama.
        for catatan in crate::vhost::migrasi_cadangan(&engine.layout) {
            crate::cleanup::catat(&engine.layout, &catatan);
            engine.state.load_notes.push(catatan);
        }
        Ok(engine)
    }

    /// Menyamakan catatan versi di state.json dengan isi disk saat aplikasi
    /// dibuka.
    ///
    /// Dulu catatan ini tidak pernah disamakan dengan disk: state bisa menyebut
    /// versi yang foldernya sudah tidak ada, dan bagian aplikasi yang membaca
    /// state menjawab berbeda dari bagian yang memindai disk. Sekarang catatan
    /// itu diperbaiki saat aplikasi dibuka, dan pengguna hanya diberi tahu
    /// kalau ada versi tercatat yang hilang dari disk.
    fn rekonsiliasi_versi_komponen(&mut self) -> Vec<String> {
        let mut pesan: Vec<String> = Vec::new();
        let ids: Vec<String> = self.state.components.keys().cloned().collect();
        let mut berubah = false;
        for id in ids {
            let di_disk = version::installed_versions(&self.layout, &id).unwrap_or_default();
            let Some(entry) = self.state.components.get_mut(&id) else {
                continue;
            };
            let hilang: Vec<String> = entry
                .versions
                .iter()
                .filter(|versi| !di_disk.iter().any(|ada| ada == *versi))
                .cloned()
                .collect();
            entry
                .versions
                .retain(|versi| di_disk.iter().any(|ada| ada == versi));
            for versi in &di_disk {
                if !entry.versions.iter().any(|ada| ada == versi) {
                    entry.versions.push(versi.clone());
                }
            }
            version::sort_versions(&mut entry.versions);
            let aktif_hilang = entry
                .active
                .as_deref()
                .map(|aktif| !entry.versions.iter().any(|versi| versi == aktif))
                .unwrap_or(false);
            if aktif_hilang {
                entry.active = entry.versions.last().cloned();
            }
            if !hilang.is_empty() {
                berubah = true;
                pesan.push(format!(
                    "the saved component list was out of date: {} {} is no longer on disk, so the list was corrected",
                    id,
                    hilang.join(", ")
                ));
            }
        }
        if berubah {
            if let Err(err) = self.state.save(&self.layout.state_file()) {
                pesan.push(format!(
                    "the corrected component list could not be saved: {err}"
                ));
            }
        }
        pesan
    }

    /// Menyesuaikan entri autostart dengan niat pengguna yang tersimpan.
    fn rekonsiliasi_autostart(&mut self) {
        let aktif = crate::autostart::enabled();
        match crate::autostart::putuskan_autostart(self.state.settings.autostart_app, aktif) {
            crate::autostart::TindakanAutostart::SimpanKeadaan(nilai) => {
                self.state.settings.autostart_app = Some(nilai);
                if let Err(err) = self.state.save(&self.layout.state_file()) {
                    self.state.load_notes.push(format!(
                        "the autostart setting could not be recorded: {err}"
                    ));
                }
            }
            crate::autostart::TindakanAutostart::PasangUlang => {
                match crate::autostart::set(true) {
                    Ok(true) => self.state.load_notes.push(
                        "the autostart entry was missing (a previous uninstaller removed it), so Larasan put it back"
                            .to_string(),
                    ),
                    _ => self.state.load_notes.push(
                        "the autostart entry is missing and could not be put back; turn it on again in Preferences"
                            .to_string(),
                    ),
                }
            }
            crate::autostart::TindakanAutostart::TidakAda => {}
        }
    }

    /// Catatan untuk folder `www/.creating-*` yang tertinggal karena pembuatan
    /// situs terputus. Folder itu tidak pernah terdaftar sebagai situs dan tidak
    /// pernah ditulis ke hosts atau vhost; pengguna hanya perlu tahu bahwa ia
    /// boleh membuat situs itu lagi (nama masih bebas) atau menghapus foldernya.
    pub fn catatan_situs_setengah_jadi(&self) -> Option<String> {
        let www = self.layout.www();
        let Ok(isi) = std::fs::read_dir(&www) else {
            return None;
        };
        let mut tertinggal: Vec<String> = isi
            .flatten()
            .filter(|item| item.path().is_dir())
            .filter_map(|item| {
                let nama = item.file_name().to_string_lossy().to_string();
                nama.strip_prefix(".creating-").map(str::to_string)
            })
            .collect();
        if tertinggal.is_empty() {
            return None;
        }
        tertinggal.sort();
        Some(format!(
            "A site creation was interrupted, so {} was not finished and is not served. Create the site again with the same name to finish it (the name is still free), or delete the folder www/.creating-{} if you do not want it.",
            tertinggal
                .iter()
                .map(|nama| format!("www/.creating-{nama}"))
                .collect::<Vec<_>>()
                .join(", "),
            tertinggal.first().cloned().unwrap_or_default()
        ))
    }

    /// Memulihkan folder versi satu komponen dari cadangan sisa penukaran yang
    /// terputus, tanpa jaringan dan tanpa mengunduh apa pun.
    ///
    /// Dipanggil SEBELUM unduhan: kalau folder versi hilang dan cadangannya
    /// lengkap, instalasi itu sudah pulih dan tidak ada yang perlu diunduh.
    /// Dulu pemulihan hanya ada di dalam jalur pasang, jadi pengguna yang
    /// sedang offline tidak pernah sampai ke sana.
    pub fn pulihkan_cadangan_komponen(&mut self, id: &str, versi: &str) -> Option<String> {
        let target = self.layout.component_version_dir(id, versi);
        if target.exists() {
            return None;
        }
        let induk = target.parent()?;
        let cadangan = induk.join(format!(".lama-{id}-{versi}"));
        if !cadangan.is_dir() || !cadangan_layak_id(id, &cadangan) {
            return None;
        }
        if std::fs::rename(&cadangan, &target).is_err() {
            return None;
        }
        self.state.load_notes.push(format!(
            "Restored {id} {versi} from a backup left by an interrupted repair, before downloading anything."
        ));
        Some(format!(
            "{id} {versi} was restored from the backup an interrupted repair left behind, so nothing had to be downloaded."
        ))
    }

    /// Mengembalikan folder versi yang tertinggal sebagai cadangan
    /// (`.lama-<id>-<versi>`) ke tempatnya. Dipanggil saat aplikasi dibuka.
    /// Mengembalikan catatan untuk pengguna kalau ada yang dipulihkan.
    pub fn pulihkan_cadangan_versi(&mut self) -> Option<String> {
        let mut dipulihkan: Vec<String> = Vec::new();
        let Ok(entri) = std::fs::read_dir(self.layout.bin()) else {
            return None;
        };
        let mut folder_komponen: Vec<std::path::PathBuf> = entri
            .flatten()
            .map(|item| item.path())
            .filter(|jalur| jalur.is_dir())
            .collect();
        folder_komponen.sort();
        for folder in folder_komponen {
            let Some(id) = folder.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let Ok(isi) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut cadangan: Vec<std::path::PathBuf> = isi
                .flatten()
                .map(|item| item.path())
                .filter(|jalur| {
                    jalur.is_dir()
                        && jalur
                            .file_name()
                            .map(|n| n.to_string_lossy().starts_with(".lama-"))
                            .unwrap_or(false)
                })
                .collect();
            cadangan.sort();
            for jalur in cadangan {
                let nama = jalur.file_name()?.to_string_lossy().to_string();
                let sisa = nama.trim_start_matches(".lama-");
                let Some((_, versi)) = sisa.split_once('-') else {
                    continue;
                };
                let target = folder.join(versi);
                if target.exists() {
                    // Folder versi ada: cadangan hanyalah salinan lama. Tidak
                    // dihapus di sini; pembersihannya milik jalur repair.
                    continue;
                }
                let layak = cadangan_layak_id(&id, &jalur);
                if layak && std::fs::rename(&jalur, &target).is_ok() {
                    dipulihkan.push(format!("{id} {versi}"));
                }
            }
        }
        if dipulihkan.is_empty() {
            return None;
        }
        Some(format!(
            "Restored the version folder of {} from a backup left by an interrupted repair.",
            dipulihkan.join(", ")
        ))
    }

    /// Akses state untuk pengujian dan untuk komponen yang perlu mengubah
    /// pilihan versi sebelum menyimpan.
    /// Menyimpan skala tampilan antarmuka yang sudah dijepit. Dipisah dari UI
    /// supaya nilainya ikut state dan tidak bergantung pada zoom bawaan
    /// peramban.
    pub fn set_ui_zoom(&mut self, skala: f64) -> Result<()> {
        let dijepit = crate::state::jepit_zoom(skala);
        if (self.state.settings.ui_zoom - dijepit).abs() < f64::EPSILON {
            return Ok(());
        }
        self.state.settings.ui_zoom = dijepit;
        self.save()
    }

    pub fn state_mut(&mut self) -> &mut crate::state::State {
        &mut self.state
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Mengganti state di memori, menyimpannya, lalu menyusun ulang spec.
    pub fn restore_state(&mut self, mut state: State) -> Result<()> {
        // Cadangan restore bisa berasal dari versi Larasan yang lebih lama,
        // jadi schema-nya dinaikkan dan TLD-nya diperiksa dulu.
        state.upgrade()?;
        self.state = state;
        self.save()?;
        self.rebuild_specs();
        Ok(())
    }

    pub fn hosts_path(&self) -> &Path {
        &self.hosts_path
    }

    pub fn save(&self) -> Result<()> {
        self.state.save(&self.layout.state_file())
    }

    /// Membersihkan sisa proses dari sesi sebelumnya. Hanya PID yang tercatat
    /// dan masih memegang port service yang dihentikan.
    pub fn cleanup_orphans(&mut self) -> Vec<String> {
        self.rebuild_specs();
        self.manager.cleanup_orphans()
    }

    /// Versi aktif satu komponen menurut DISK, bukan menurut state.json.
    ///
    /// Dulu versi aktif dibaca dari state saja. Kalau state tidak mencatatnya
    /// (berkas state baru dibuat sesudah folder data dipindahkan, atau sesudah
    /// "start with default settings"), folder komponen tetap ada di disk tetapi
    /// dianggap tidak terpasang: panel Components dan layar awal menulis
    /// "Installed", sementara bilah status menulis "not installed" dan daftar
    /// layanan kosong. Sekarang folder di disk yang menentukan, dengan versi
    /// pilihan pengguna sebagai awalan.
    fn versi_aktif_disk(&self, id: &str) -> Option<String> {
        let di_disk = version::installed_versions(&self.layout, id).unwrap_or_default();
        let tercatat = self.state.component(id);
        // Versi yang foldernya ada tetapi berkas programnya tidak (pemasangan
        // terputus, folder disalin sebagian) bukan versi yang bisa dipakai.
        // Versi lengkap dipilih lebih dulu; kalau tidak ada satu pun, versi
        // yang foldernya ada tetap dikembalikan supaya pesannya bisa menyebut
        // "foldernya ada, programnya tidak ditemukan" alih-alih "not
        // installed".
        let lengkap = self.versi_lengkap(&di_disk, id);
        if let Some(versi) = version::resolve_active(&lengkap, tercatat.active.as_deref()) {
            return Some(versi.to_string());
        }
        version::resolve_active(&di_disk, tercatat.active.as_deref()).map(|versi| versi.to_string())
    }

    /// Berkas program yang menandai satu komponen benar-benar terpasang.
    /// Komponen tanpa berkas penanda tunggal mengembalikan `None`.
    fn program_komponen(id: &str) -> Option<&'static str> {
        match id {
            "apache" => Some("bin/httpd.exe"),
            "nginx" => Some("nginx.exe"),
            "php" => Some("php-cgi.exe"),
            "mariadb" => Some("bin/mysqld.exe"),
            "ngrok" => Some("ngrok.exe"),
            "composer" => Some("composer.phar"),
            _ => None,
        }
    }

    /// Menyaring versi di disk menjadi yang berkas programnya benar-benar ada.
    fn versi_lengkap(&self, di_disk: &[String], id: &str) -> Vec<String> {
        let Some(program) = Self::program_komponen(id) else {
            return di_disk.to_vec();
        };
        di_disk
            .iter()
            .filter(|versi| {
                self.layout
                    .component_version_dir(id, versi)
                    .join(program)
                    .is_file()
            })
            .cloned()
            .collect()
    }

    /// Versi yang foldernya ada di disk tetapi berkas programnya tidak, untuk
    /// komponen yang punya berkas penanda.
    fn program_hilang(&self, id: &str, label: &str) -> Option<String> {
        let program = Self::program_komponen(id)?;
        let di_disk = version::installed_versions(&self.layout, id).unwrap_or_default();
        let versi = version::resolve_active(&di_disk, self.state.component(id).active.as_deref())?;
        if self
            .versi_lengkap(&di_disk, id)
            .iter()
            .any(|ada| ada == versi)
        {
            return None;
        }
        Some(format!(
            "{label} {versi} is on disk, but {program} was not found in that folder"
        ))
    }

    /// Satu kalimat untuk komponen yang tidak bisa dipakai. Dua keadaan yang
    /// berbeda bagi pengguna tidak boleh berbunyi sama: folder versi yang ada
    /// tanpa programnya bukan "not installed".
    fn catatan_komponen_mati(&self, id: &str, label: &str, ekor: &str) -> String {
        if let Some(pesan) = self.program_hilang(id, label) {
            return format!("{pesan}{ekor}");
        }
        format!("{label} is not installed{ekor}")
    }

    /// Galat untuk berkas bawaan komponen yang hilang.
    ///
    /// Sebabnya berbeda dan pengguna butuh kalimat yang berbeda: folder versi
    /// yang tidak ada berarti komponennya belum terpasang, sedangkan folder
    /// yang ada tanpa berkas bawaannya berarti pemasangannya tidak lengkap dan
    /// jalan keluarnya Repair, bukan memasang lagi (folder versi yang sudah
    /// ada ditolak pemasangan).
    fn berkas_bawaan_hilang(&self, id: &str, label: &str, relative: &str) -> Error {
        match self.active_dir(id) {
            Some(dir) => Error::process(format!(
                "{label} is installed at {}, but {relative} is missing from that folder. Press Repair on {label} in Components.",
                dir.display()
            )),
            None => Error::process(format!("{label} is not installed")),
        }
    }

    fn component_exe(&self, id: &str, relative: &str) -> Option<PathBuf> {
        let active = self.versi_aktif_disk(id)?;
        let path = self
            .layout
            .component_version_dir(id, &active)
            .join(relative);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// Daftar versi Node.js atau Python yang bisa dipasang, dari indeks resmi
    /// vendor. Daftarnya tidak disimpan: indeks vendor bergerak, dan daftar
    /// yang disimpan akan menua tanpa ada yang tahu.
    pub fn runtime_versions(&self, id: &str) -> Result<Vec<crate::runtime::VersiRuntime>> {
        crate::runtime::daftar_versi(id, &crate::download::CurlFetcher::system())
    }

    /// Daftar versi Composer yang bisa dipasang, dari getcomposer.org.
    pub fn composer_versions(&self) -> Result<Vec<crate::composer::VersiTersedia>> {
        crate::composer::daftar_versi(&crate::download::CurlFetcher::system())
    }

    /// Daftar versi phpMyAdmin yang bisa dipasang, dari halaman rilis resmi.
    pub fn phpmyadmin_versions(&self) -> Result<Vec<crate::runtime::VersiRuntime>> {
        crate::phpmyadmin::daftar_versi(&crate::download::CurlFetcher::system())
    }

    /// Versi Composer yang akan dipakai Larasan, kalau ada yang terpasang.
    ///
    /// Dibaca dari folder komponen, bukan dari pengaturan: satu-satunya
    /// composer.phar yang benar-benar bisa dijalankan adalah yang ada di
    /// folder versi, dan itulah yang dilaporkan.
    pub fn composer_terpasang(&self) -> Option<String> {
        crate::composer::berkas_terpasang(&self.layout).map(|(versi, _)| versi)
    }

    /// PATH untuk proses yang dijalankan Larasan: folder bin komponen aktif di
    /// depan, PATH mesin di belakang.
    ///
    /// Dihitung setiap kali dipakai, bukan disimpan saat aplikasi dibuka, jadi
    /// komponen yang dipasang belakangan langsung ikut, dan komponen yang
    /// dicopot tidak meninggalkan folder yang sudah tidak ada. PATH sistem
    /// pengguna tidak diubah sama sekali: hanya proses anak Larasan yang
    /// menerimanya.
    pub fn path_proses(&self) -> Option<std::ffi::OsString> {
        let mut daftar: Vec<(String, String)> = Vec::new();
        for id in ["php", "node", "python", "composer"] {
            let komponen = self.state.component(id);
            if let Some(versi) =
                version::resolve_active(&komponen.versions, komponen.active.as_deref())
            {
                daftar.push((id.to_string(), versi.to_string()));
            }
        }
        crate::komponen_path::path_dengan_komponen(&self.layout, &daftar)
    }

    fn active_dir(&self, id: &str) -> Option<PathBuf> {
        let active = self.versi_aktif_disk(id)?;
        Some(self.layout.component_version_dir(id, &active))
    }

    /// Menyusun ulang daftar service dari komponen yang benar-benar terpasang.
    /// Versi PHP dari id layanan: `php` adalah versi aktif, `php-<versi>`
    /// adalah versi lain.
    fn versi_dari_id_php(&self, id: &str) -> Option<String> {
        if id == "php" {
            return self.state.component("php").active.clone();
        }
        id.strip_prefix("php-").map(|versi| versi.to_string())
    }

    /// Mencatat hasil start untuk layanan PHP per versi.
    ///
    /// Satu versi yang gagal tidak boleh menggagalkan yang lain: yang dicatat
    /// hanya versinya, dan situs yang memakainya yang melaporkannya.
    fn catat_hasil_php(&mut self, report: &ActionReport) {
        for kegagalan in &report.failed {
            let id = kegagalan.split(':').next().unwrap_or("").trim().to_string();
            if let Some(versi) = self.versi_dari_id_php(&id) {
                self.php_gagal.insert(
                    versi.clone(),
                    format!("PHP {versi} could not start, so this site cannot be opened yet."),
                );
            }
        }
        for berhasil in &report.started {
            if let Some(versi) = self.versi_dari_id_php(berhasil) {
                self.php_gagal.remove(&versi);
            }
        }
    }

    /// Kalimat masalah untuk satu situs, kalau versi PHP-nya gagal menyala.
    /// Kalimat untuk sertifikat situs yang sudah kedaluwarsa, atau `None`.
    fn tls_masalah_situs(&self, site: &vhost::Site) -> Option<String> {
        if !self
            .state
            .sites
            .get(&site.name)
            .map(|s| s.tls)
            .unwrap_or(false)
        {
            return None;
        }
        if !crate::ssl::cert_kedaluwarsa(&self.layout, &site.name) {
            return None;
        }
        let tanggal = crate::ssl::cert_expiry_date(&self.layout, &site.name)
            .unwrap_or_else(|| "an unknown date".to_string());
        Some(format!(
            "The certificate for {} expired on {tanggal}, so this site is served over http. Create a new certificate, or turn HTTPS off for this site.",
            site.hostname(&self.state.settings.tld)
        ))
    }

    fn php_masalah_situs(&self, site: &vhost::Site) -> Option<String> {
        let versi = site
            .php_version
            .clone()
            .or_else(|| self.state.component("php").active.clone())?;
        self.php_gagal.get(&versi).cloned()
    }

    /// Versi PHP yang dipakai situs, urut dan tanpa duplikat.
    ///
    /// Situs tanpa versi sendiri memakai versi aktif. Kalau tidak ada situs
    /// sama sekali, versi aktif tetap dikembalikan supaya PHP tetap bisa
    /// dinyalakan seperti sebelumnya.
    fn versi_php_dipakai(&self) -> Vec<String> {
        let aktif = self.state.component("php").active;
        let mut dipakai: Vec<String> = Vec::new();
        if let Ok(discovery) = vhost::discover_sites(&self.layout.www()) {
            for site in discovery.sites.into_iter().filter(|site| site.php) {
                let versi = self
                    .state
                    .site_state(&site.name)
                    .php_version
                    .or_else(|| aktif.clone());
                if let Some(versi) = versi {
                    if !dipakai.contains(&versi) {
                        dipakai.push(versi);
                    }
                }
            }
        }
        if dipakai.is_empty() {
            if let Some(aktif) = aktif {
                dipakai.push(aktif);
            }
        }
        dipakai.sort();
        dipakai
    }

    /// Id layanan PHP untuk satu versi. Versi aktif tetap memakai id `php`
    /// supaya tampilan lama (dan status yang sudah dikenal) tidak berubah;
    /// versi lain memakai `php-<versi>`.
    fn id_layanan_php(&self, versi: &str) -> String {
        if self.state.component("php").active.as_deref() == Some(versi) {
            "php".to_string()
        } else {
            format!("php-{versi}")
        }
    }

    /// Port FastCGI satu versi PHP, dialokasikan sekali lalu disimpan.
    ///
    /// Versi aktif memakai `settings.php_fastcgi_port` seperti sebelumnya;
    /// versi lain mendapat port bebas berikutnya. Port disimpan di state supaya
    /// tidak berubah setiap aplikasi dibuka.
    fn port_php_untuk(&mut self, versi: &str) -> Result<u16> {
        let peta = self.peta_port_php()?;
        peta.get(versi).copied().ok_or_else(|| {
            Error::config(format!("PHP {versi} is not installed, so it has no port"))
        })
    }

    /// Peta port FastCGI untuk SETIAP versi PHP yang terpasang.
    ///
    /// Setiap versi mendapat port unik dan tetap: port yang sudah tersimpan
    /// dipakai lagi selama belum dipegang versi lain, dan versi baru mendapat
    /// port bebas berikutnya. Dulu versi aktif selalu mengambil port dasar tanpa
    /// memeriksa versi lain, sehingga setelah mengganti versi aktif dua versi
    /// bisa memegang port yang sama - situs yang dipin ke versi lama lalu
    /// dilayani versi baru, atau FPM gagal bind.
    fn peta_port_php(&mut self) -> Result<std::collections::BTreeMap<String, u16>> {
        let terpasang = version::installed_versions(&self.layout, "php")?;
        let dasar = self.state.settings.php_fastcgi_port;
        let hindari = [
            self.state.settings.http_port,
            self.state.settings.https_port,
            self.state.settings.mysql_port,
        ];
        let mut dipakai: Vec<u16> = Vec::new();
        let mut peta: std::collections::BTreeMap<String, u16> = std::collections::BTreeMap::new();
        let mut berubah = false;
        // Port yang sudah tercatat untuk versi yang MASIH terpasang tidak boleh
        // diberikan kepada versi lain, walau versi itu belum diproses di loop
        // ini. Tanpa daftar ini, dua versi bisa bertukar port saat salah satu
        // port-nya sedang dipakai program lain.
        let milik_terpasang: Vec<u16> = terpasang
            .iter()
            .filter_map(|versi| self.state.php_fpm_port(versi))
            .collect();

        for versi in &terpasang {
            let tersimpan = self.state.php_fpm_port(versi);
            // Port tersimpan dipakai lagi kalau belum dipegang versi lain dan
            // bukan port yang dihindari. Inilah yang membuat vhost tidak perlu
            // ditulis ulang setiap kali versi aktif berganti.
            if let Some(port) = tersimpan {
                // Port tersimpan dipakai lagi apa pun keadaan port itu saat ini.
                // Dulu di sini ada pemeriksaan "masih bebas?": hasilnya port
                // satu versi berpindah sendiri antar-jalankan, dan situs,
                // konfigurasi FastCGI, serta pengaturan pengguna menunjuk nomor
                // yang berubah. Port yang sedang dipakai program lain sekarang
                // gagal dengan pesan yang menyebut pemiliknya, bukan dipindah.
                if !dipakai.contains(&port) && !hindari.contains(&port) {
                    dipakai.push(port);
                    peta.insert(versi.clone(), port);
                    continue;
                }
            }
            let port =
                self.cari_port_php(&hindari, &dipakai, &milik_terpasang, dasar, terpasang.len())?;
            dipakai.push(port);
            peta.insert(versi.clone(), port);
            if tersimpan != Some(port) {
                self.state.set_php_fpm_port(versi, port);
                berubah = true;
            }
        }
        // Peta versi -> port TIDAK dipangkas saat versi dihapus. Port yang
        // pernah dipakai sebuah versi diingat, supaya memasang ulang versi itu
        // mengembalikan port yang sama dan vhost situs yang dipin tetap benar.
        // Port versi yang sudah tidak terpasang boleh dipakai versi baru hanya
        // kalau port itu bebas; port versi yang MASIH terpasang tidak pernah
        // dipinjamkan (lihat `milik_terpasang` di atas).
        if berubah {
            let _ = self.save();
        }
        Ok(peta)
    }

    /// Mencari port bebas untuk satu versi PHP, melewati port yang dihindari
    /// dan port versi lain. Kalau tidak ada yang bebas, hasilnya galat yang
    /// bisa dibaca pengguna, bukan port dasar yang mungkin sudah dipakai.
    fn cari_port_php(
        &self,
        hindari: &[u16],
        terpakai: &[u16],
        milik_terpasang: &[u16],
        dasar: u16,
        jumlah_versi: usize,
    ) -> Result<u16> {
        let mut calon = dasar;
        for _ in 0..200 {
            // Tanpa memeriksa apakah port itu sedang bebas: nomor yang sama
            // harus diberikan pada keadaan yang sama, dan port yang dipakai
            // program lain dilaporkan saat start, bukan dihindari diam-diam.
            if !hindari.contains(&calon)
                && !terpakai.contains(&calon)
                && !milik_terpasang.contains(&calon)
            {
                return Ok(calon);
            }
            calon = calon.saturating_add(1);
        }
        // Rentang habis: berhenti dengan pesan yang menyebut rentang yang
        // dicoba dan berapa versi yang terpasang, bukan menumpuk dua versi di
        // satu port (yang membuat situs satu versi dilayani versi lain).
        Err(Error::config(format!(
            "no free port was found for PHP FastCGI in ports {}-{} while {jumlah_versi} PHP versions are installed; close the program using one of those ports or raise the PHP FastCGI base port in Settings",
            dasar,
            calon.saturating_sub(1)
        )))
    }

    /// php.ini untuk satu versi: `etc/php/<versi>/php.ini` kalau ada, kalau
    /// tidak php.ini bersama seperti sebelumnya.
    fn php_ini_untuk(&self, versi: &str) -> std::path::PathBuf {
        let khusus = self.layout.etc().join("php").join(versi).join("php.ini");
        if khusus.is_file() {
            return khusus;
        }
        let bersama = self.layout.etc().join("php.ini");
        if !bersama.is_file() {
            // php.ini bersama belum ada: buat dari template milik versi ini
            // sendiri. Template versi lain bisa memuat extension_dir dan daftar
            // extension yang tidak ada di versi ini, dan itu berakhir sebagai
            // "Unable to load dynamic library".
            let template = self
                .layout
                .component_version_dir("php", versi)
                .join("php.ini-development");
            if template.is_file() {
                if let Some(parent) = bersama.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::copy(&template, &bersama) {
                    Ok(_) => {
                        crate::cleanup::catat(
                            &self.layout,
                            &format!(
                                "php.ini was created from the PHP {versi} template {}",
                                template.display()
                            ),
                        );
                        let dir = self.layout.component_version_dir("php", versi);
                        for catatan in self.aktifkan_ekstensi_bawaan(&bersama, &dir) {
                            crate::cleanup::catat(&self.layout, &catatan);
                        }
                    }
                    Err(err) => crate::cleanup::catat(
                        &self.layout,
                        &format!(
                            "php.ini could not be created from {} ({err})",
                            template.display()
                        ),
                    ),
                }
            }
        }
        let bersama = if bersama.is_file() {
            bersama
        } else {
            self.ensure_php_ini()
                .unwrap_or_else(|_| self.layout.etc().join("php.ini"))
        };
        // php.ini bersama yang sudah ada dari versi Larasan sebelumnya: kalau
        // belum pernah menyentuh ekstensi sama sekali, nyalakan bawaan sekali.
        if bersama.is_file() {
            let dir = self.layout.component_version_dir("php", versi);
            for catatan in self.ekstensi_bawaan_sekali(&bersama, &dir) {
                crate::cleanup::catat(&self.layout, &catatan);
            }
        }
        // Versi ini dipakai situs untuk pertama kali: php.ini bersama disalin
        // sekali supaya setelan pengguna tidak hilang saat memakai versi kedua.
        // Sesudah ada, berkas versi tidak pernah ditimpa lagi.
        if bersama.is_file() && !khusus.exists() {
            if let Some(parent) = khusus.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::copy(&bersama, &khusus) {
                Ok(_) => crate::cleanup::catat(
                    &self.layout,
                    &format!(
                        "php.ini for PHP {versi} was copied once from {} to {}",
                        bersama.display(),
                        khusus.display()
                    ),
                ),
                Err(err) => crate::cleanup::catat(
                    &self.layout,
                    &format!(
                        "php.ini for PHP {versi} could not be copied from {} ({err}), so the shared php.ini is used",
                        bersama.display()
                    ),
                ),
            }
        }
        if khusus.is_file() {
            return khusus;
        }
        bersama
    }

    pub fn rebuild_specs(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        // P3: port versi yang sudah tidak terpasang tidak ada gunanya lagi dan
        // hanya menghabiskan jatah port.
        if let Ok(terpasang) = version::installed_versions(&self.layout, "php") {
            self.state
                .php_fpm_ports
                .retain(|versi, _| terpasang.iter().any(|ada| ada == versi));
        }
        // Port yang dialokasikan di sini harus tersimpan, bukan hanya di memori:
        // kalau tidak, port satu versi berubah setiap aplikasi dibuka.
        let port_sebelum = self.state.php_fpm_ports.clone();
        let settings = self.state.settings.clone();
        let mut specs: Vec<ServiceSpec> = Vec::new();

        let web_id = if settings.web_server == "nginx" {
            "nginx"
        } else {
            "apache"
        };
        // N-27: galat penyusunan konfigurasi tidak boleh ditelan dan diganti
        // "not installed". Pesan N-26 ("paket nginx tidak punya mime.types")
        // harus sampai apa adanya, karena itu penyebab sebenarnya.
        let web_exe = if web_id == "nginx" {
            self.component_exe("nginx", "nginx.exe")
        } else {
            self.component_exe("apache", "bin/httpd.exe")
        };
        let web_spec = match web_exe {
            None => {
                notes.push(self.catatan_komponen_mati(
                    web_id,
                    web_id,
                    ", so the web server cannot start yet",
                ));
                None
            }
            Some(exe) => {
                let conf = if web_id == "nginx" {
                    self.ensure_nginx_conf()
                } else {
                    self.ensure_apache_conf()
                };
                match conf {
                    Err(err) => {
                        notes.push(format!(
                            "{web_id} is installed, but its configuration could not be prepared: {err}"
                        ));
                        None
                    }
                    Ok(conf) => Some(if web_id == "nginx" {
                        ServiceSpec::new("nginx", "Nginx", exe, self.layout.root())
                            .arg("-c")
                            .arg(conf.to_string_lossy().to_string())
                            .arg("-p")
                            .arg(self.layout.root().to_string_lossy().to_string())
                            .port(settings.http_port)
                            .ready_port(settings.http_port, 15)
                    } else {
                        ServiceSpec::new("apache", "Apache", exe, self.layout.root())
                            .arg("-f")
                            .arg(conf.to_string_lossy().to_string())
                            .port(settings.http_port)
                            // B-11: httpd.conf selalu menulis Listen di port
                            // HTTPS, jadi port itu juga diikat dan harus
                            // diperiksa bebas.
                            .port(settings.https_port)
                            .ready_port(settings.http_port, 15)
                    }),
                }
            }
        };
        if let Some(spec) = web_spec {
            specs.push(spec);
        }

        // Folder PHP sistem dari state.json lama ikut divalidasi: nilai yang
        // tersimpan dari versi sebelumnya bisa saja menunjuk folder yang tidak
        // berisi php-cgi.exe.
        let system_php = settings.system_php_dir.as_ref().and_then(|dir| {
            match crate::bootstrap::validate_system_php_dir(dir, self.layout.root()) {
                Ok(path) => Some(path.join("php-cgi.exe")),
                Err(err) => {
                    notes.push(format!(
                        "system PHP folder {} is not usable: {err}",
                        dir.display()
                    ));
                    None
                }
            }
        });
        let php_exe = self.component_exe("php", "php-cgi.exe").or(system_php);
        match php_exe {
            Some(exe) => {
                // Satu PHP-FPM per versi yang benar-benar dipakai situs, bukan
                // satu per versi yang pernah dipasang: menyalakan semua versi
                // berarti memegang port dan memori untuk situs yang tidak ada.
                let dipakai = self.versi_php_dipakai();
                if dipakai.is_empty() {
                    notes.push("PHP is installed, but no site uses it".to_string());
                }
                for versi in dipakai {
                    // Versi yang foldernya sudah tidak ada tidak boleh diam-diam
                    // menjalankan exe versi aktif: situsnya akan mengaku memakai
                    // versi yang tidak dipasang lagi.
                    let exe_versi_ada = self
                        .layout
                        .component_dir("php")
                        .join(&versi)
                        .join("php-cgi.exe")
                        .is_file();
                    if !exe_versi_ada {
                        let pesan = format!("PHP {versi} is no longer installed");
                        notes.push(format!(
                            "{pesan}, so sites using it cannot run. Install PHP {versi} again or point those sites at another version."
                        ));
                        self.php_gagal.insert(
                            versi.clone(),
                            format!(
                                "PHP {versi} is no longer installed, so this site cannot be opened yet."
                            ),
                        );
                        continue;
                    }
                    let port = match self.port_php_untuk(&versi) {
                        Ok(port) => port,
                        Err(err) => {
                            notes.push(err.to_string());
                            continue;
                        }
                    };
                    let ini = self.php_ini_untuk(&versi);
                    let id = self.id_layanan_php(&versi);
                    // Tiap versi punya php-cgi.exe sendiri; kalau folder versi
                    // tidak memuatnya, exe yang sudah ditemukan dipakai.
                    let exe_versi = self
                        .layout
                        .component_dir("php")
                        .join(&versi)
                        .join("php-cgi.exe");
                    let exe = if exe_versi.is_file() {
                        exe_versi
                    } else {
                        exe.clone()
                    };
                    specs.push(
                        ServiceSpec::new(
                            id.clone(),
                            format!("PHP FastCGI {versi}"),
                            exe.clone(),
                            self.layout.root(),
                        )
                        .arg("-b")
                        .arg(format!("127.0.0.1:{port}"))
                        .arg("-c")
                        .arg(ini.to_string_lossy().to_string())
                        .port(port)
                        .ready_port(port, 15),
                    );
                }
            }
            None => notes.push(self.catatan_komponen_mati("php", "PHP", "")),
        }

        match self.component_exe("mariadb", "bin/mysqld.exe") {
            Some(exe) => {
                let conf = self
                    .ensure_mysql_conf()
                    .unwrap_or_else(|_| self.layout.etc().join("my.ini"));
                specs.push(
                    ServiceSpec::new("mysql", "MySQL/MariaDB", exe, self.layout.root())
                        .arg(format!("--defaults-file={}", conf.to_string_lossy()))
                        .arg("--console")
                        .port(settings.mysql_port)
                        .ready_port(settings.mysql_port, 120)
                        .patient(),
                );
            }
            None => notes.push(self.catatan_komponen_mati("mariadb", "MariaDB", "")),
        }

        // PostgreSQL: hanya kalau benar-benar terpasang. Portnya dari
        // postgresql.conf, jadi service ini memakai angka yang sama dengan
        // yang dilaporkan UI - dan kalau berkasnya tidak terbaca, portnya
        // kosong, bukan angka karangan.
        if let Some(base) = self.active_dir(crate::postgres::ID) {
            // Nama programnya dihitung postgres::exe_server, bukan ditulis di
            // sini: di Windows postgres.exe, di Linux postgres.
            let exe = crate::postgres::exe_server(&base);
            if exe.is_file() {
                let port = crate::port_aktif::baca_postgres(&self.layout).utama();
                specs.push(crate::postgres::spec(&exe, &self.layout, port));
            }
        }

        for entry in self.custom_services() {
            specs.push(entry);
        }

        if ngrok::has_token(&self.layout) {
            if let Some(exe) = self.component_exe("ngrok", "ngrok.exe") {
                if let Ok(command) = ngrok::command(&self.layout, &exe, settings.http_port, None) {
                    let mut spec = ServiceSpec::new(
                        "ngrok",
                        "ngrok tunnel",
                        &command.program,
                        self.layout.root(),
                    );
                    for arg in &command.args {
                        spec = spec.arg(arg.clone());
                    }
                    for (key, value) in &command.env {
                        spec = spec.env(key.clone(), value.clone());
                    }
                    specs.push(spec);
                }
            }
        }

        notes.extend(self.manager.replace_specs(specs));
        if self.state.php_fpm_ports != port_sebelum {
            if let Err(err) = self.save() {
                notes.push(format!("the PHP FastCGI ports could not be saved: {err}"));
            }
        }
        notes
    }

    /// Proses dari `Procfile` satu situs, beserta keadaannya.
    ///
    /// Situs yang tidak punya Procfile menghasilkan daftar kosong, bukan galat:
    /// Procfile memang pilihan, bukan syarat.
    pub fn site_services(&mut self, name: &str) -> Result<Vec<SiteService>> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        let text = match std::fs::read_to_string(root.join("Procfile")) {
            Ok(text) => text,
            Err(_) => return Ok(Vec::new()),
        };
        let entries = procfile::parse(&text)?;
        let status = self.manager.statuses();
        let log_path = self.manager.log_path_of(name).to_string_lossy().to_string();
        Ok(entries
            .into_iter()
            .map(|entry| {
                let id = format!("{name}:{}", entry.name);
                let running = status
                    .iter()
                    .any(|status| status.id == id && status.running);
                SiteService {
                    name: entry.name,
                    id,
                    command: entry.command,
                    running,
                    log_path: log_path.clone(),
                }
            })
            .collect())
    }

    /// Menyalakan satu proses dari Procfile sebuah situs.
    pub fn start_site_service(&mut self, name: &str, layanan: &str) -> Result<ActionReport> {
        let id = self.id_layanan_situs(name, layanan)?;
        self.rebuild_specs();
        let mut report = ActionReport::default();
        match self.start_service(&id) {
            Ok(_) => report.started.push(id),
            Err(err) => report.failed.push(format!("{id}: {err}")),
        }
        Ok(report)
    }

    /// Menghentikan satu proses dari Procfile sebuah situs.
    pub fn stop_site_service(&mut self, name: &str, layanan: &str) -> Result<ActionReport> {
        let id = self.id_layanan_situs(name, layanan)?;
        let mut report = ActionReport::default();
        match self.stop_service(&id) {
            Ok(_) => report.started.push(id),
            Err(err) => report.failed.push(format!("{id}: {err}")),
        }
        Ok(report)
    }

    /// Id layanan satu entri Procfile, hanya kalau entri itu benar-benar ada
    /// di Procfile situs tersebut.
    fn id_layanan_situs(&self, name: &str, layanan: &str) -> Result<String> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        let text = std::fs::read_to_string(root.join("Procfile"))
            .map_err(|_| Error::config(format!("{name} has no Procfile")))?;
        let entries = procfile::parse(&text)?;
        if !entries.iter().any(|entry| entry.name == layanan) {
            return Err(Error::config(format!(
                "{name} has no Procfile entry named {layanan}"
            )));
        }
        Ok(format!("{name}:{layanan}"))
    }

    /// Service kustom dari `Procfile` di tiap folder `www/<situs>`.
    pub fn custom_services(&self) -> Vec<ServiceSpec> {
        let mut specs = Vec::new();
        let www = self.layout.www();
        let entries = match std::fs::read_dir(&www) {
            Ok(entries) => entries,
            Err(_) => return specs,
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let procfile_path = dir.join("Procfile");
            let text = match std::fs::read_to_string(&procfile_path) {
                Ok(text) => text,
                Err(_) => continue,
            };
            let parsed = match procfile::parse(&text) {
                Ok(parsed) => parsed,
                Err(_) => continue,
            };
            let site_name = entry.file_name().to_string_lossy().to_string();
            for item in parsed {
                let (program, args) = match procfile::split_command(&item.command) {
                    Ok(parts) => parts,
                    Err(_) => continue,
                };
                let mut spec = ServiceSpec::new(
                    format!("{site_name}:{}", item.name),
                    format!("{} ({})", item.name, site_name),
                    program,
                    dir.clone(),
                )
                // Keluaran proses situs masuk ke log situs itu, bukan ke nama
                // berkas yang memuat titik dua.
                .log_name(site_name.clone());
                for arg in args {
                    spec = spec.arg(arg);
                }
                // Perintah Procfile lazim menyebut programnya dengan nama saja
                // (`web: node server.js`). Folder bin komponen Larasan masuk
                // PATH proses itu, supaya Node dan Python yang dipasang lewat
                // Components bisa dipakai tanpa dipasang global di mesin.
                if let Some(path) = self.path_proses() {
                    spec = spec.env("PATH", path.to_string_lossy().to_string());
                }
                specs.push(spec);
            }
        }
        specs
    }

    pub fn services(&mut self) -> Vec<ServiceStatus> {
        let mut statuses = self.manager.statuses();
        self.isi_terpasang(&mut statuses);
        statuses
    }

    pub fn start_service(&mut self, id: &str) -> Result<ServiceStatus> {
        // Port PHP yang dipakai program lain: jangan dipindah dan jangan
        // dibiarkan gagal bind tanpa penjelasan. Pesannya menyebut port,
        // pemiliknya, dan dua jalan keluar yang bisa diambil pengguna.
        if id == "php" || id.starts_with("php-") {
            self.periksa_port_php_bebas(id)?;
        }
        // Konfigurasi web server diperiksa tepat sebelum start. Conf dari
        // folder Apache lama, atau modul yang tidak ada di paketnya, membuat
        // httpd berhenti sebelum membuka port dengan pesan yang tidak menyebut
        // penyebabnya. Lebih baik gagal di sini dengan alasan yang jelas.
        if id == "apache" || id == "nginx" {
            // B-19: vhost TLS yang sertifikatnya hilang membuat web server
            // gagal menyala. Diperbaiki sebelum start, bukan dibiarkan.
            self.periksa_tls_situs();
            self.prepare_component_config(id)?;
        }
        // B-23: datadir MariaDB harus diinisialisasi lebih dulu. Tanpa ini
        // mysqld berhenti dengan "Table 'mysql.plugin' doesn't exist", jadi
        // pada instalasi baru service database tidak pernah menyala.
        self.pastikan_port_bebas(id)?;
        self.ensure_database_initialised(id)?;
        let mut status = self.manager.start(id)?;
        if let Some(result) = self.prepare_database_access(id) {
            match result {
                Ok(note) => status.detail = format!("{}; {note}", status.detail),
                Err(err) => {
                    status.detail = format!(
                        "{}; the default database and user could not be created: {err}",
                        status.detail
                    )
                }
            }
        }
        self.catat_keinginan(id, true);
        if id == "php" || id.starts_with("php-") {
            // Pemeriksaan sesudah start: yang penting bukan apa yang diminta
            // php.ini, tetapi apa yang benar-benar dimuat PHP.
            self.ekstensi_php = self.periksa_ekstensi_php();
        }
        Ok(status)
    }

    /// Memastikan port FastCGI satu layanan PHP tidak dipegang program lain.
    ///
    /// Port setiap versi PHP tetap dan tersimpan di state, jadi port yang
    /// sedang dipakai bukan alasan untuk memindah nomor: layanannya gagal
    /// dengan kalimat yang menyebut pemilik port dan pilihan yang tersedia.
    fn periksa_port_php_bebas(&mut self, id: &str) -> Result<()> {
        let (display, port) = match self.manager.spec(id) {
            Some(spec) => match spec.ports.first() {
                Some(&port) => (spec.display.clone(), port),
                None => return Ok(()),
            },
            None => return Ok(()),
        };
        let milik_kita = self
            .manager
            .status(id)
            .map(|status| status.running)
            .unwrap_or(false);
        if milik_kita || crate::ports::is_free(port) {
            return Ok(());
        }
        let pemilik = crate::ports::port_owner(port);
        let nama = pemilik
            .and_then(crate::platform::process_name)
            .map(|nama| format!(" by {nama}"))
            .unwrap_or_default();
        let pid = pemilik
            .map(|pid| format!(" (PID {pid})"))
            .unwrap_or_default();
        Err(Error::config(format!(
            "{} cannot start: its FastCGI port {port} is in use{nama}{pid}. Choose another PHP FastCGI port in Preferences, or stop that program.",
            display
        )))
    }

    /// Membuat user dan database awal setelah service database menyala.
    ///
    /// Mengembalikan `None` untuk service yang bukan database. Galatnya tidak
    /// mematikan service yang sudah jalan; pemanggil menampilkannya apa adanya.
    fn prepare_database_access(&mut self, id: &str) -> Option<Result<String>> {
        if id == crate::postgres::ID {
            return Some(self.buat_database_postgres());
        }
        if id != "mysql" {
            return None;
        }
        let port = self.state.settings.mysql_port;
        let base = self.active_dir("mariadb")?;
        Some(dbinit::ensure(&self.layout, &base, port).map(|access| {
            format!(
                "database {} and user {} are ready, the password is in {}",
                access.database,
                access.user,
                access.password_path.display()
            )
        }))
    }

    /// Membuat database contoh dan pengguna PostgreSQL, sekali saja.
    ///
    /// Idempoten: kalau objeknya sudah ada, `psql` menjawab "already exists"
    /// dan itu bukan kegagalan. Penandanya ditulis sesudah keduanya berhasil,
    /// jadi panel tidak mengaku siap sebelum benar-benar ada.
    pub fn buat_database_postgres(&mut self) -> Result<String> {
        let base = self.active_dir(crate::postgres::ID).ok_or_else(|| {
            Error::config("PostgreSQL is not installed, so it has no sample database".to_string())
        })?;
        let port = crate::port_aktif::baca_postgres(&self.layout)
            .utama()
            .ok_or_else(|| {
                Error::config(
                    "PostgreSQL's port could not be read from postgresql.conf, so the sample database cannot be created yet".to_string(),
                )
            })?;
        if !self
            .manager
            .status(crate::postgres::ID)
            .map(|status| status.running)
            .unwrap_or(false)
        {
            return Err(Error::config(
                "Start PostgreSQL first; the sample database is created while it is running."
                    .to_string(),
            ));
        }
        let psql = base.join("bin").join(crate::platform::exe_name("psql"));
        if !psql.is_file() {
            return Err(Error::config(format!(
                "{} is missing from the PostgreSQL folder, so the sample database cannot be created",
                psql.display()
            )));
        }
        let access = crate::postgres::akses(&self.layout, port);
        std::fs::create_dir_all(self.layout.secrets())
            .map_err(|err| Error::io(self.layout.secrets(), err))?;
        let sandi = match crate::secret::read(&access.password_path) {
            Some(sandi) => sandi,
            None => {
                let baru = crate::secret::generate_password()?;
                crate::secret::write(&access.password_path, &format!("{baru}\n"))?;
                baru
            }
        };
        // Server bisa menolak sandi superuser yang tersimpan (secrets dari
        // cadangan lama, atau sandi diubah dengan tangan). Dulu di situ
        // pengguna hanya diberi jalan keluar manual. Sekarang jalur setel
        // sandi yang sudah ada dijalankan SEKALI, lalu perintahnya diulang
        // sekali. Kalau masih ditolak, galatnya jujur dan tidak diulang lagi.
        let mut sudah_setel_ulang = false;
        loop {
            let mut ditolak: Option<String> = None;
            for sql in crate::postgres::pernyataan_contoh(&sandi) {
                // SQL memuat sandi pengguna contoh, jadi lewat stdin. Sandi
                // superuser untuk sambungannya lewat lingkungan.
                let output =
                    jalankan_psql_sql(&psql, port, &sql, &crate::postgres::psql_env(&self.layout))
                        .map_err(|err| {
                            Error::config(format!("psql could not be started: {err}"))
                        })?;
                if output.status.success() {
                    continue;
                }
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                if crate::postgres::sudah_ada(&stderr) {
                    continue;
                }
                // Sandi yang ditolak server adalah keadaan RUSAK, bukan "belum
                // siap": klaster ada, server jalan, dan setiap sambungan gagal.
                // Panel tidak boleh menampilkannya sebagai sehat.
                if crate::postgres::galat_autentikasi(&stderr) {
                    ditolak = Some(stderr.trim().to_string());
                    break;
                }
                return Err(Error::config(format!(
                    "PostgreSQL refused the sample database: {}",
                    stderr.trim()
                )));
            }
            let Some(stderr) = ditolak else {
                break;
            };
            let pesan_asli = crate::postgres::galat_sandi_ditolak(
                &crate::postgres::datadir(&self.layout),
                &crate::postgres::superuser_password_path(&self.layout),
                &stderr,
            );
            if sudah_setel_ulang {
                return Err(pesan_asli);
            }
            sudah_setel_ulang = true;
            if let Err(err) = self.setel_ulang_sandi_ditolak() {
                return Err(Error::config(format!(
                    "{}. Larasan tried once to set that password again and it failed too: {err}",
                    pesan_asli
                )));
            }
            // Setel ulang berhasil; perintah contoh diulang sekali dengan
            // sandi yang sekarang dipegang server.
        }
        let marker = crate::postgres::marker_path(&self.layout);
        crate::paths::write_atomic(&marker, b"ok\n")?;
        Ok(format!(
            "database {} and user {} are ready, the password is in {}",
            access.database,
            access.user,
            access.password_path.display()
        ))
    }

    /// Mencari port bebas mulai dari `mulai`, melewati port yang sudah dipakai
    /// Larasan sendiri. Kalau tidak ada dalam 200 langkah, sistem diminta
    /// memilihkan lewat bind ke port 0.
    fn cari_port_bebas(mulai: u16, hindari: &[u16]) -> Option<u16> {
        Self::pilih_port(mulai, hindari, crate::ports::is_free)
    }

    /// Inti pemilihan port, dengan "bebas" sebagai parameter supaya aturannya
    /// bisa dites tanpa bergantung pada port mana yang kebetulan dipakai
    /// proses lain di mesin yang menjalankan tes.
    fn pilih_port(mulai: u16, hindari: &[u16], bebas: impl Fn(u16) -> bool) -> Option<u16> {
        let awal = mulai.max(1);
        let batas = mulai.saturating_add(200);
        for kandidat in awal..=batas {
            if hindari.contains(&kandidat) {
                continue;
            }
            if bebas(kandidat) {
                return Some(kandidat);
            }
        }
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .ok()
            .and_then(|listener| listener.local_addr().ok())
            .map(|alamat| alamat.port())
    }

    /// Memastikan port service yang akan dinyalakan memang bebas.
    ///
    /// Port pilihan pengguna tetap dipakai selama kosong. Kalau port itu
    /// dipegang program lain, Larasan pindah ke port bebas berikutnya, menulis
    /// port baru ke pengaturan dan ke konfigurasi service, lalu melaporkannya.
    /// Service yang sedang menyala tidak pernah diubah portnya: portnya memang
    /// sedang dipakai prosesnya sendiri.
    fn pindahkan_port_bebas(&mut self, id: &str) -> Option<String> {
        if self
            .manager
            .status(id)
            .map(|status| status.running)
            .unwrap_or(false)
        {
            return None;
        }
        let (label, port) = match id {
            "apache" | "nginx" => ("HTTP", self.state.settings.http_port),
            "mysql" => ("MySQL", self.state.settings.mysql_port),
            _ => return None,
        };
        if crate::ports::is_free(port) {
            return None;
        }
        let settings = &self.state.settings;
        let hindari = [
            settings.http_port,
            settings.https_port,
            settings.mysql_port,
            settings.php_fastcgi_port,
        ];
        let baru = Self::cari_port_bebas(port.saturating_add(1), &hindari)?;
        if id == "mysql" {
            self.state.settings.mysql_port = baru;
        } else {
            self.state.settings.http_port = baru;
        }
        // Konfigurasi ikut port baru, dan state menyimpannya supaya sesi
        // berikutnya memakai port yang sama.
        let _ = self.rewrite_configs();
        let _ = self.save();
        self.rebuild_specs();
        let pemilik = crate::ports::port_owner(port)
            .map(|pid| format!(" (PID {pid})"))
            .unwrap_or_default();
        Some(format!(
            "{label} port {port} was in use{pemilik}, so Larasan switched to {baru}"
        ))
    }

    /// Memastikan port web server atau database tidak dipegang program lain.
    ///
    /// Dulu port HTTP/MySQL dipindah diam-diam lalu disimpan, jadi alamat situs
    /// pengguna berubah sendiri tanpa ia setujui. Sekarang start gagal dengan
    /// kalimat yang menyebut port dan pemiliknya, plus dua jalan keluar; port
    /// yang tersimpan tidak berubah. Pemindahan hanya terjadi kalau pengguna
    /// menekan tombolnya (`pindahkan_port_bebas`).
    fn pastikan_port_bebas(&mut self, id: &str) -> Result<()> {
        if self
            .manager
            .status(id)
            .map(|status| status.running)
            .unwrap_or(false)
        {
            return Ok(());
        }
        let (label, port) = match id {
            "apache" | "nginx" => ("HTTP", self.state.settings.http_port),
            "mysql" => ("MySQL", self.state.settings.mysql_port),
            _ => return Ok(()),
        };
        if crate::ports::is_free(port) {
            return Ok(());
        }
        let pemilik = crate::ports::port_owner(port);
        let nama = pemilik
            .and_then(crate::platform::process_name)
            .map(|nama| format!(" by {nama}"))
            .unwrap_or_default();
        let pid = pemilik
            .map(|pid| format!(" (PID {pid})"))
            .unwrap_or_default();
        let setting = if id == "mysql" {
            "MySQL port"
        } else {
            "HTTP port"
        };
        Err(Error::config(format!(
            "{id} cannot start: its {label} port {port} is in use{nama}{pid}. Choose another {setting} in Preferences, or stop that program."
        )))
    }

    /// Memilih ulang port untuk web server dan database sekarang juga.
    ///
    /// Dipakai tombol "pilih port lain": hanya port yang benar-benar dipakai
    /// yang dipindahkan, port yang kosong dibiarkan.
    pub fn choose_free_ports(&mut self) -> Result<Vec<String>> {
        let mut catatan = Vec::new();
        for id in ["apache", "nginx", "mysql"] {
            if let Some(note) = self.pindahkan_port_bebas(id) {
                catatan.push(note);
            }
        }
        Ok(catatan)
    }

    pub fn stop_service(&mut self, id: &str) -> Result<ServiceStatus> {
        let status = self.manager.stop(id)?;
        self.catat_keinginan(id, false);
        // Situs yang dihentikan tidak lagi punya masalah: masalah lama tidak
        // boleh menempel.
        if let Some(versi) = self.versi_dari_id_php(id) {
            self.php_gagal.remove(&versi);
        }
        Ok(status)
    }

    pub fn restart_service(&mut self, id: &str) -> Result<ServiceStatus> {
        self.pastikan_port_bebas(id)?;
        self.ensure_database_initialised(id)?;
        let status = self.manager.restart(id)?;
        self.catat_keinginan(id, true);
        Ok(status)
    }

    /// B-19: mencatat service mana yang diminta menyala, supaya keadaan itu
    /// bisa dipulihkan saat aplikasi dibuka lagi. Kegagalan menyimpan tidak
    /// boleh menggagalkan start/stop yang sudah berhasil, jadi hasilnya
    /// diabaikan.
    fn catat_keinginan(&mut self, id: &str, nyala: bool) {
        if self.state.desired_running.get(id).copied() == Some(nyala) {
            return;
        }
        self.state.desired_running.insert(id.to_string(), nyala);
        let _ = self.save();
    }

    /// B-19: menyalakan kembali service yang sebelumnya diminta menyala.
    ///
    /// Dipanggil saat aplikasi dibuka. Service yang tidak terpasang lagi
    /// dilewati tanpa galat, dan tiap percobaan dilaporkan sebagai catatan.
    pub fn resume_desired(&mut self) -> Vec<String> {
        let ids: Vec<String> = self
            .state
            .desired_running
            .iter()
            .filter(|(_, nyala)| **nyala)
            .map(|(id, _)| id.clone())
            .collect();
        let mut notes = Vec::new();
        for id in ids {
            if self.manager.spec(&id).is_none() {
                continue;
            }
            match self.start_service(&id) {
                Ok(_) => notes.push(format!(
                    "{id} was started again because it was running when Larasan last closed"
                )),
                Err(err) => notes.push(format!("{id} could not be started again: {err}")),
            }
        }
        notes
    }

    /// Memutar log situs yang sudah melewati batas ukuran.
    ///
    /// Dipanggil sebelum layanan dinyalakan: di Windows berkas log yang sedang
    /// dipegang Apache/Nginx tidak bisa diganti nama, dan mesin yang menyala
    /// berhari-hari akan mengisi disk sampai situsnya berhenti tanpa sebab yang
    /// jelas. Log yang sedang ditulis tidak pernah dihapus - ia diputar.
    fn putar_log_situs(&mut self) -> Vec<String> {
        let mut catatan = Vec::new();
        // Situs yang tidak pernah diatur (folder biasa di www) tidak punya
        // entri di state, padahal Apache tetap menulis lognya. Daftar situs
        // diambil dari folder www, digabung dengan situs yang tercatat.
        let mut nama_situs: std::collections::BTreeSet<String> =
            self.state.sites.keys().cloned().collect();
        match crate::vhost::discover_sites(&self.layout.www()) {
            Ok(discovery) => {
                for site in discovery.sites {
                    nama_situs.insert(site.name);
                }
                // Folder yang namanya tidak sah dilewati vhost, jadi lognya
                // juga tidak diputar. Perilakunya tidak diubah; sebabnya
                // dijelaskan supaya tidak tampak seperti log yang terlewat.
                if !discovery.skipped.is_empty() {
                    let mut dilewati = discovery.skipped.clone();
                    dilewati.sort();
                    catatan.push(format!(
                        "these folders in www are not valid site names, so their logs are not rotated: {}. Use lowercase letters, digits and dashes, then start again",
                        dilewati.join(", ")
                    ));
                }
            }
            Err(err) => catatan.push(format!(
                "the sites folder could not be read, so only the sites Larasan has settings for had their logs rotated: {err}"
            )),
        }
        for nama in nama_situs {
            for jenis in ["access", "error"] {
                let path = self.layout.logs().join(format!("{nama}-{jenis}.log"));
                match crate::logs::putar(&path, BATAS_LOG_SITUS, SIMPAN_LOG_SITUS) {
                    Ok(true) => catatan.push(format!(
                        "{nama}: the {jenis} log reached {BATAS_LOG_SITUS} bytes and was rotated; {SIMPAN_LOG_SITUS} older file(s) are kept"
                    )),
                    Ok(false) => {}
                    Err(err) => catatan.push(format!(
                        "{nama}: the {jenis} log could not be rotated: {err}"
                    )),
                }
            }
        }
        catatan
    }

    /// Catatan startup untuk PostgreSQL: sisa jendela trust, aturan pemilik
    /// yang akan diganti, dan server yatim yang memakai data folder ini.
    fn catatan_postgres_start(&self) -> Vec<String> {
        let mut catatan = Vec::new();
        let data = crate::postgres::datadir(&self.layout);
        if !crate::postgres::sudah_disiapkan(&data) {
            return catatan;
        }
        let hba = crate::postgres::hba_path(&data);
        let isi = std::fs::read_to_string(&hba).unwrap_or_default();
        if crate::postgres::hba_sementara_tertinggal(&isi)
            && self.pulihkan_pg_hba_sementara_tertinggal().is_ok()
        {
            catatan.push(
                "PostgreSQL was left with Larasan's temporary access rules by an interrupted password setup; the rules were closed again before starting"
                    .to_string(),
            );
        }
        if let Some(note) = self.sapu_server_postgres_yatim(&data) {
            catatan.push(note);
        }
        catatan
    }

    /// Menyapu sisa server PostgreSQL yang ditinggal proses Larasan yang mati.
    ///
    /// Server seperti itu sudah membaca aturan trust saat menyala, jadi
    /// memulihkan berkasnya saja tidak menutup sambungannya. Yang dihentikan
    /// hanya proses yang buktinya lengkap; yang tidak terbukti dibiarkan dan
    /// dilaporkan.
    fn sapu_server_postgres_yatim(&self, data: &std::path::Path) -> Option<String> {
        let isi = std::fs::read_to_string(data.join("postmaster.pid")).ok()?;
        let pid = crate::postgres::pid_postmaster(&isi)?;
        let (exe, cmdline) = info_proses(pid);
        let exe_diharapkan = self
            .active_dir(crate::postgres::ID)?
            .join("bin")
            .join(crate::platform::exe_name("postgres"));
        let port = crate::postgres::port_postmaster(&isi);
        let nama = if exe.is_none() {
            nama_proses(pid)
        } else {
            None
        };
        let bukti = crate::postgres::BuktiYatim {
            pid_berkas: pid,
            datadir_berkas: crate::postgres::datadir_postmaster(&isi),
            datadir: data,
            exe_proses: exe.as_deref(),
            nama_proses: nama.as_deref(),
            cmdline: cmdline.as_deref(),
            port_berkas: port,
            port_pemilik: port.and_then(crate::ports::port_owner),
            waktu_mulai_proses: waktu_mulai_proses(pid),
            waktu_mulai_berkas: crate::postgres::waktu_mulai_postmaster(&isi),
            exe_diharapkan: &exe_diharapkan,
        };
        if !crate::postgres::yatim_boleh_dihentikan(&bukti) {
            return Some(format!(
                "a process (PID {pid}) is using PostgreSQL's data folder but is not provably a leftover Larasan server, so it was left alone; check it yourself before starting PostgreSQL"
            ));
        }
        match crate::platform::kill_tree(pid) {
            Ok(()) => Some(format!(
                "a leftover PostgreSQL server from an interrupted run (PID {pid}) was stopped before starting"
            )),
            Err(err) => Some(format!(
                "a leftover PostgreSQL server (PID {pid}) could not be stopped: {err}"
            )),
        }
    }

    /// Mengembalikan `pg_hba.conf` kalau ia masih memuat aturan trust
    /// sementara milik Larasan.
    ///
    /// Penjaga jendela trust sudah mengembalikannya di jalur normal, tetapi
    /// proses yang mati di tengah jendela (listrik, crash, task manager)
    /// meninggalkan berkasnya di disk. Server yang sempat menyala dengan
    /// aturan itu tetap menerima sambungan tanpa sandi sampai ia berhenti,
    /// dan itu tidak bisa diperbaiki dengan menulis berkas saja - karena itu
    /// keadaan ini juga dilaporkan ke log lewat catatan Start all.
    fn pulihkan_pg_hba_sementara_tertinggal(&self) -> Result<()> {
        let data = crate::postgres::datadir(&self.layout);
        if !crate::postgres::sudah_disiapkan(&data) {
            return Ok(());
        }
        let hba = crate::postgres::hba_path(&data);
        let isi = std::fs::read_to_string(&hba).unwrap_or_default();
        if !crate::postgres::hba_sementara_tertinggal(&isi) {
            return Ok(());
        }
        crate::paths::write_atomic(&hba, crate::postgres::isi_pg_hba().as_bytes())
            .map_err(|err| crate::postgres::galat_siapkan(&data, format!("pg_hba.conf: {err}")))?;
        Ok(())
    }

    /// Memindahkan catatan lama dari folder setiap situs ke folder data.
    ///
    /// Dipanggil Start all, jadi berlaku untuk situs yang panelnya belum
    /// pernah dibuka. Mengembalikan jumlah catatan yang benar-benar pindah.
    pub fn pindahkan_catatan_lama_semua_situs(&self) -> usize {
        let nama: Vec<String> = self.state().sites.keys().cloned().collect();
        crate::sitefiles::pindahkan_catatan_lama_semua(&self.layout, &nama)
    }

    /// Menyiapkan data directory database sekali saja.
    ///
    /// Idempoten: kalau data directory sudah berisi tabel sistem, tidak
    /// melakukan apa pun. Dipanggil sebelum start, bukan dari rebuild_specs
    /// (yang jalan setiap snapshot), supaya tidak ada proses berat di jalur
    /// yang dipanggil terus-menerus.
    pub fn ensure_database_initialised(&mut self, id: &str) -> Result<()> {
        match id {
            "mysql" => self.init_mariadb(),
            "postgres" => {
                // Jendela crash: kalau Larasan mati di antara penulisan aturan
                // trust sementara dan pemulihannya, berkas itu tertinggal di
                // disk. Dipulihkan lebih dulu, sebelum apa pun menyentuh
                // klaster.
                self.pulihkan_pg_hba_sementara_tertinggal()?;
                self.init_postgres()
            }
            _ => Ok(()),
        }
    }

    /// Menyiapkan data directory PostgreSQL sekali saja.
    ///
    /// Idempoten lewat penanda `PG_VERSION`. Port yang ditulis ke
    /// `postgresql.conf` adalah port bebas pertama mulai 5432, supaya
    /// pemasangan baru tidak gagal hanya karena 5432 sudah dipakai program
    /// lain. Sesudah itu portnya hanya dibaca, tidak pernah diubah diam-diam.
    fn init_postgres(&mut self) -> Result<()> {
        let Some(base) = self.active_dir(crate::postgres::ID) else {
            return Ok(());
        };
        let data = crate::postgres::datadir(&self.layout);
        if crate::postgres::sudah_disiapkan(&data) {
            // Klaster dari versi lama dibuat dengan --auth=trust. Perbaikan
            // initdb tidak menyentuhnya, jadi sandi superuser disetel di sini.
            return self.pastikan_postgres_berkata_sandi();
        }
        let initdb = crate::postgres::exe_initdb(&base);
        if !initdb.is_file() {
            return Err(crate::postgres::galat_siapkan(
                &data,
                format!(
                    "{} is missing from the PostgreSQL folder {}",
                    initdb.display(),
                    base.display()
                ),
            ));
        }
        std::fs::create_dir_all(&data).map_err(|err| {
            crate::postgres::galat_siapkan(&data, format!("the folder could not be created: {err}"))
        })?;
        // Kata sandi superuser acak: klaster baru tidak boleh lahir dengan
        // trust, karena siapa pun di mesin yang sama akan menjadi superuser
        // tanpa sandi - dan superuser PostgreSQL bisa menjalankan perintah
        // sistem dengan hak Administrator yang dipakai Larasan.
        let sandi = crate::secret::generate_password()?;
        let pwfile = data.join(".larasan-pwfile");
        crate::secret::write(&pwfile, &sandi)?;
        let mut command = std::process::Command::new(&initdb);
        command.args(crate::postgres::argumen_initdb(&data, &pwfile));
        command.stdin(std::process::Stdio::null());
        crate::platform::hide_console(&mut command);
        let output = command.output().map_err(|err| {
            crate::postgres::galat_siapkan(&data, format!("initdb could not be started: {err}"))
        })?;
        if !output.status.success() {
            let pesan = String::from_utf8_lossy(&output.stderr);
            let ekor: Vec<&str> = pesan.lines().rev().take(3).collect();
            return Err(crate::postgres::galat_siapkan(
                &data,
                format!(
                    "initdb failed ({}): {}",
                    output.status,
                    ekor.into_iter().rev().collect::<Vec<_>>().join(" ")
                ),
            ));
        }
        // Berkas kata sandi sementara tidak boleh tertinggal di data folder.
        let _ = std::fs::remove_file(&pwfile);
        let simpan = crate::postgres::superuser_password_path(&self.layout);
        crate::secret::write(&simpan, &sandi)?;
        crate::secret::restrict_acl(&simpan)?;
        // pg_hba.conf: hanya loopback, hanya scram-sha-256. initdb menulis
        // trust untuk loopback; berkas itu ditimpa sebelum server pernah
        // menyala.
        let hba = crate::postgres::hba_path(&data);
        crate::paths::write_atomic(&hba, crate::postgres::isi_pg_hba().as_bytes())
            .map_err(|err| crate::postgres::galat_siapkan(&data, format!("pg_hba.conf: {err}")))?;
        // Port ditulis ke postgresql.conf, bukan diberikan lewat argumen -p:
        // angka itu yang dibaca server dan yang dilaporkan UI.
        let port = (crate::postgres::DEFAULT_PORT..=crate::postgres::DEFAULT_PORT + 20)
            .find(|port| crate::ports::is_free(*port))
            .unwrap_or(crate::postgres::DEFAULT_PORT);
        let conf = crate::postgres::conf_path(&self.layout);
        let teks = std::fs::read_to_string(&conf).unwrap_or_default();
        let isi = crate::postgres::sisipkan_konfigurasi(&teks, port);
        crate::paths::write_atomic(&conf, isi.as_bytes()).map_err(|err| {
            crate::postgres::galat_siapkan(&data, format!("postgresql.conf: {err}"))
        })?;
        Ok(())
    }

    /// Memberi kata sandi superuser pada klaster PostgreSQL yang sudah ada.
    ///
    /// Klaster yang dibuat versi sebelum perbaikan ini memakai `--auth=trust`:
    /// siapa pun yang bisa menghubungi 127.0.0.1 menjadi superuser tanpa sandi,
    /// dan karena Larasan berjalan sebagai Administrator, superuser PostgreSQL
    /// bisa menjalankan perintah sistem. Memperbaiki `initdb` hanya menolong
    /// klaster baru, jadi klaster lama diberi sandi di sini.
    ///
    /// Urutannya: `pg_hba.conf` dibuka sementara hanya untuk loopback, sandi
    /// disetel lewat jalur itu, lalu `pg_hba.conf` ditutup kembali ke
    /// `scram-sha-256`. Data folder pengguna tidak pernah dibuat ulang.
    fn pastikan_postgres_berkata_sandi(&mut self) -> Result<()> {
        let data = crate::postgres::datadir(&self.layout);
        if !crate::postgres::sudah_disiapkan(&data) {
            return Ok(());
        }
        let hba = crate::postgres::hba_path(&data);
        let sandi_path = crate::postgres::superuser_password_path(&self.layout);
        let isi = std::fs::read_to_string(&hba).unwrap_or_default();
        // Satu sumber kebenaran untuk "sudah punya sandi": pembacanya, bukan
        // keberadaan berkasnya. Berkas 0 byte membuat is_file() berkata sudah
        // ada sedangkan pembacanya berkata tidak ada, dan dulu klaster seperti
        // itu dianggap selesai: sandi tidak pernah disetel, dan setiap
        // pemakaian gagal autentikasi.
        let sandi_ada = crate::secret::read(&sandi_path).is_some();
        let perlu = crate::postgres::perlu_setel_sandi(sandi_ada, &isi);
        let Some(base) = self.active_dir(crate::postgres::ID) else {
            return Ok(());
        };
        let psql = base.join("bin").join(crate::platform::exe_name("psql"));
        let port = crate::port_aktif::baca_postgres(&self.layout)
            .utama()
            .unwrap_or(crate::postgres::DEFAULT_PORT);
        let tadinya_menyala = self
            .manager
            .status(crate::postgres::ID)
            .map(|status| status.running)
            .unwrap_or(false);
        // Berkas sandi yang ada BUKAN bukti sandi itu diterima klaster ini:
        // berkas secrets bisa datang dari cadangan lama, atau sandinya diubah
        // dengan tangan. Kalau server sedang menyala, tanyakan langsung.
        // Tanpa pemeriksaan ini setiap start berhenti lebih awal dan sandi
        // yang ditolak server tidak pernah diperbaiki.
        let ditolak_server = if perlu || !tadinya_menyala || !psql.is_file() {
            false
        } else {
            match crate::secret::read(&sandi_path) {
                Some(sandi) => match sandi_diterima(&psql, port, &sandi) {
                    Ok(diterima) => !diterima,
                    Err(err) => return Err(crate::postgres::galat_siapkan(&data, err)),
                },
                None => false,
            }
        };
        if !perlu && !ditolak_server {
            return Ok(());
        }
        if !psql.is_file() {
            return Err(crate::postgres::galat_siapkan(
                &data,
                format!(
                    "{} is missing, so the superuser password cannot be set",
                    psql.display()
                ),
            ));
        }

        // Dua percobaan: yang pertama memakai sandi tersimpan (kalau ada).
        // Kalau server menolaknya, percobaan kedua menyetel sandi baru di
        // jendela yang sama. Sandi tersimpan yang ditolak server tidak pernah
        // diperbaiki dengan sendirinya: klaster terlihat siap padahal setiap
        // sambungan gagal autentikasi.
        self.setel_sandi_dengan_percobaan(&data, &hba, &sandi_path, &psql, port, tadinya_menyala)
    }

    /// Dua percobaan menyetel sandi superuser, lalu galat yang jujur.
    ///
    /// Dipakai dua tempat: start biasa (klaster belum punya sandi atau
    /// pg_hba.conf belum aturan Larasan), dan penyetelan ulang ketika server
    /// menolak sandi tersimpan. Percobaan pertama memakai sandi tersimpan,
    /// kedua selalu sandi baru; tidak ada pengulangan tanpa batas.
    fn setel_sandi_dengan_percobaan(
        &mut self,
        data: &std::path::Path,
        hba: &std::path::Path,
        sandi_path: &std::path::Path,
        psql: &std::path::Path,
        port: u16,
        tadinya_menyala: bool,
    ) -> Result<()> {
        let isi = std::fs::read_to_string(hba).unwrap_or_default();
        let asing = crate::postgres::baris_aturan_asing(&isi);
        let mut sebab = String::new();
        let mut galat_pulih: Option<String> = None;
        for percobaan in 1..=2u8 {
            let (hasil, bersih) = self.setel_sandi_sekali(
                hba,
                sandi_path,
                psql,
                port,
                tadinya_menyala,
                percobaan == 2,
            );
            if let Some(pulih) = bersih.galat_pulih {
                galat_pulih = Some(pulih);
            }
            match hasil {
                Ok(()) => {
                    // Penggantian aturan dicatat DI SINI, tempat penulisan
                    // pg_hba benar-benar terjadi, bukan sebelum loop berjalan.
                    if !asing.is_empty() {
                        self.state.load_notes.push(format!(
                            "{} line(s) in pg_hba.conf were not Larasan's rules and were replaced: {}",
                            asing.len(),
                            asing.join(" | ")
                        ));
                    }
                    return Ok(());
                }
                Err(pesan) => {
                    // Sebab PERTAMA yang dilaporkan: itu akar masalahnya.
                    // Kegagalan percobaan kedua disebutkan supaya tidak hilang.
                    if sebab.is_empty() {
                        sebab = pesan;
                    } else if pesan != sebab {
                        sebab = format!("{sebab}; the second attempt also failed: {pesan}");
                    }
                }
            }
        }

        let menyala_sekarang = self
            .manager
            .status(crate::postgres::ID)
            .map(|status| status.running)
            .unwrap_or(false);
        Err(crate::postgres::galat_setel_sandi_keadaan(
            data,
            &sebab,
            tadinya_menyala && !menyala_sekarang,
            galat_pulih.as_deref(),
        ))
    }

    /// Menyetel ulang sandi superuser saat server menolak sandi tersimpan.
    ///
    /// Hanya dipanggil ketika server SEDANG MENYALA dan sudah menolak sandi
    /// itu; buktinya sambungan psql yang gagal dengan galat autentikasi, bukan
    /// tebakan. Maksimal satu penyetelan ulang per kejadian: dua percobaan
    /// psql di dalamnya, dan hasilnya diperiksa dengan sambungan percobaan.
    fn setel_ulang_sandi_ditolak(&mut self) -> Result<()> {
        let Some(base) = self.active_dir(crate::postgres::ID) else {
            return Err(Error::config(
                "PostgreSQL is not installed, so its password cannot be reset".to_string(),
            ));
        };
        let data = crate::postgres::datadir(&self.layout);
        if !crate::postgres::sudah_disiapkan(&data) {
            return Err(Error::config(format!(
                "{} is not a PostgreSQL cluster yet, so there is no password to reset",
                data.display()
            )));
        }
        let psql = base.join("bin").join(crate::platform::exe_name("psql"));
        if !psql.is_file() {
            return Err(Error::config(format!(
                "{} is missing, so the superuser password cannot be reset",
                psql.display()
            )));
        }
        let port = crate::port_aktif::baca_postgres(&self.layout)
            .utama()
            .unwrap_or(crate::postgres::DEFAULT_PORT);
        let hba = crate::postgres::hba_path(&data);
        let sandi_path = crate::postgres::superuser_password_path(&self.layout);
        // Server menyala saat fungsi ini dipanggil; jalur setel sandi
        // menghentikan dan menyalakannya lagi, lalu memeriksa hasilnya.
        self.setel_sandi_dengan_percobaan(&data, &hba, &sandi_path, &psql, port, true)
    }

    /// Satu percobaan menyetel sandi superuser, beserta pemeriksaannya.
    ///
    /// Seluruh jendela trust berada di dalam satu penjaga: menulis aturan
    /// sementara, menyalakan server, menjalankan psql, memulihkan pg_hba, dan
    /// menghentikan server yang dinyalakan jalur ini. Setiap jalan keluar -
    /// galat, `?`, return dini, panic - melewati pembersihan yang sama.
    fn setel_sandi_sekali(
        &mut self,
        hba: &std::path::Path,
        sandi_path: &std::path::Path,
        psql: &std::path::Path,
        port: u16,
        tadinya_menyala: bool,
        paksa_sandi_baru: bool,
    ) -> (std::result::Result<(), String>, BersihTrust) {
        let mut penjaga = JendelaTrust::buka(&mut self.manager, hba);
        let hasil = (|| -> std::result::Result<(), String> {
            // 1. Jalan sementara, hanya untuk loopback. Server membaca pg_hba
            //    saat menyala, jadi ia dimatikan dulu kalau sedang menyala.
            crate::paths::write_atomic(hba, crate::postgres::isi_pg_hba_sementara().as_bytes())
                .map_err(|err| format!("pg_hba.conf: {err}"))?;
            if tadinya_menyala {
                penjaga.hentikan(crate::postgres::ID);
            }
            penjaga.nyalakan(crate::postgres::ID)?;

            // 2. Sandi: pakai yang sudah tersimpan, atau buat baru. Percobaan
            //    kedua selalu memakai sandi baru: sandi tersimpan sudah
            //    ditolak server pada percobaan pertama.
            let sandi = match crate::secret::read(sandi_path) {
                Some(sandi) if !paksa_sandi_baru => sandi,
                _ => {
                    let baru = crate::secret::generate_password().map_err(|err| {
                        format!("the superuser password could not be made: {err}")
                    })?;
                    // Berkas sandi yang baru dibuat tetapi belum dipakai server
                    // dibuang lagi oleh penjaga kalau langkah berikutnya gagal.
                    penjaga.catat_sandi_baru(sandi_path);
                    crate::secret::write(sandi_path, &baru).map_err(|err| {
                        format!("the superuser password could not be saved: {err}")
                    })?;
                    crate::secret::restrict_acl(sandi_path).map_err(|err| {
                        format!("the superuser password file could not be restricted: {err}")
                    })?;
                    baru
                }
            };
            // Tanda kutip tunggal di sandi dilipat, bukan dibiarkan memutus
            // kalimat SQL: sandi yang memutus kalimat membuat psql mencetak
            // pernyataannya sendiri, dan itu memuat sandi.
            let sandi_sql = sandi.replace('\'', "''");
            let sql = format!("ALTER ROLE postgres WITH PASSWORD '{sandi_sql}';");
            let output = jalankan_psql_sql(psql, port, &sql, &[])
                .map_err(|err| format!("psql could not be started: {err}"))?;
            if !output.status.success() {
                let mentah = String::from_utf8_lossy(&output.stderr).to_string();
                return Err(bersihkan_galat_psql(&mentah, &sandi));
            }
            // Server sudah memakai sandi ini: berkasnya tidak boleh dibuang
            // lagi walaupun langkah berikutnya gagal.
            penjaga.sandi_dipakai();

            // 3. Tutup lagi: hanya scram-sha-256, lalu mulai ulang supaya
            //    aturannya benar-benar dipakai.
            crate::paths::write_atomic(hba, crate::postgres::isi_pg_hba().as_bytes())
                .map_err(|err| format!("pg_hba.conf: {err}"))?;
            penjaga.hentikan(crate::postgres::ID);
            penjaga.nyalakan(crate::postgres::ID)?;

            // 4. Periksa dengan sambungan sungguhan. ALTER ROLE yang berhasil
            //    belum berarti server menerima sandi itu: aturan scram baru
            //    berlaku sesudah server menyala ulang, dan sandi tersimpan bisa
            //    saja bukan sandi yang dikenal klaster ini.
            if !sandi_diterima(psql, port, &sandi)? {
                return Err(
                    "the superuser password was rejected by the server when Larasan checked it (SELECT 1 failed)"
                        .to_string(),
                );
            }

            if !tadinya_menyala {
                penjaga.hentikan(crate::postgres::ID);
            }
            // Server sudah diurus langkah ini; penjaga tidak perlu berbuat apa
            // pun lagi selain memastikan pg_hba sudah benar.
            penjaga.selesai();
            Ok(())
        })();
        let bersih = penjaga.tutup();
        (hasil, bersih)
    }

    fn init_mariadb(&mut self) -> Result<()> {
        let Some(base) = self.active_dir("mariadb") else {
            return Ok(());
        };
        let data = self.layout.data().join("mysql");
        // N-09: penanda ditulis sendiri setelah init berhasil. Memakai folder
        // `mysql` di dalam datadir sebagai penanda berbahaya: folder itu
        // terbentuk di tengah proses, jadi init yang gagal akan dianggap
        // selesai selamanya.
        let marker = data.join(".larasan-init-ok");
        // Folder sistem `mysql/` berarti inisialisasi sudah pernah selesai.
        // Datadir dari versi Larasan yang belum menulis penanda juga termasuk
        // di sini, jadi data lama tidak diinisialisasi ulang.
        if marker.is_file() || data.join("mysql").is_dir() {
            if !marker.is_file() {
                let _ = std::fs::write(&marker, "ok\n");
            }
            return Ok(());
        }
        // Sisa percobaan yang gagal: tanpa folder sistem `mysql/` tidak ada
        // data pengguna di dalamnya, jadi dibuang supaya init bisa diulang
        // dari awal. Tanpa ini, datadir setengah jadi membuat setiap start
        // berikutnya gagal dengan sebab yang sama.
        if data.exists() {
            std::fs::remove_dir_all(&data).map_err(|e| Error::io(&data, e))?;
        }
        std::fs::create_dir_all(&data).map_err(|e| Error::io(&data, e))?;

        let mut command = perintah_init_mariadb(&base, &data, &self.layout.tmp())?;
        command.current_dir(&base);
        platform::hide_console(&mut command);
        let output = command.output().map_err(|e| {
            Error::process(format!(
                "MariaDB data directory could not be initialised: {e}"
            ))
        })?;
        if !output.status.success() {
            // Datadir yang belum selesai dibuang supaya percobaan berikutnya
            // benar-benar mengulang inisialisasi dari awal.
            let _ = std::fs::remove_dir_all(&data);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(Error::process(format!(
                "MariaDB data directory could not be initialised (exit {}): {}{}",
                output.status,
                stderr.trim(),
                if stderr.trim().is_empty() {
                    stdout.trim().to_string()
                } else {
                    String::new()
                }
            )));
        }
        std::fs::write(&marker, "ok\n").map_err(|e| Error::io(&marker, e))?;
        Ok(())
    }

    /// B-19: mematikan TLS situs yang sertifikatnya sudah tidak ada.
    ///
    /// Menghapus sertifikat di Windows tidak menyentuh vhost yang sudah
    /// ditulis, jadi vhost itu tetap memuat SSLEngine on dan menunjuk berkas
    /// yang hilang. Apache dan Nginx lalu gagal menyala, dan satu-satunya jalan
    /// keluar adalah Sync sites yang tidak disebut di mana pun. Sekarang
    /// pemeriksaan ini berjalan sebelum web server dinyalakan: situs seperti
    /// itu dimatikan TLS-nya, vhost ditulis ulang tanpa TLS, dan pengguna
    /// mendapat satu kalimat tentang apa yang terjadi.
    pub fn periksa_tls_situs(&mut self) -> Vec<String> {
        let mut catatan = Vec::new();
        let situs: Vec<String> = self
            .state
            .sites
            .iter()
            .filter(|(_, site)| site.tls)
            .map(|(nama, _)| nama.clone())
            .collect();
        let mut berubah = false;
        for nama in situs {
            let (cert, key) = crate::ssl::cert_paths(&self.layout, &nama);
            if cert.is_file() && key.is_file() {
                continue;
            }
            self.state.set_site_tls(&nama, false);
            catatan.push(format!(
                "the certificate for {nama} is no longer in the certificates folder, so its vhost now runs without HTTPS. Run SSL on that site to make a new certificate."
            ));
            berubah = true;
        }
        if berubah {
            let _ = self.save();
            let _ = self.sync_sites();
        }
        catatan
    }

    pub fn start_all(&mut self, fetcher: &dyn crate::download::Fetcher) -> ActionReport {
        let mut notes = self.periksa_tls_situs();
        // Catatan lama di folder situs dipindahkan untuk SEMUA situs sebelum
        // layanan menyala. Dulu pemindahan hanya terjadi saat panel satu situs
        // dibuka, jadi situs yang tidak pernah dibuka terus menyimpan berkas
        // catatan di folder yang disajikan web server.
        notes.extend(self.putar_log_situs());
        notes.extend(self.catatan_postgres_start());
        let dipindah = self.pindahkan_catatan_lama_semua_situs();
        if dipindah > 0 {
            notes.push(format!(
                "{dipindah} site note(s) moved out of the site folder"
            ));
        }
        notes.extend(self.rebuild_specs());
        let mut report = ActionReport {
            notes,
            ..Default::default()
        };
        // Pemeriksaan paket Apache ada di sini, bukan di lapisan command,
        // supaya tray dan autostart mendapat jalur yang sama.
        let apache_siap = match self.siapkan_apache(fetcher) {
            Ok(Some(catatan)) => {
                report.notes.push(catatan);
                true
            }
            Ok(None) => true,
            Err(err) => {
                report.failed.push(format!("apache: {err}"));
                false
            }
        };
        let ids: Vec<String> = self
            .manager
            .specs()
            .into_iter()
            .map(|spec| spec.id)
            .collect();
        for id in ids {
            if id == "apache" && !apache_siap {
                continue;
            }
            // Port yang dipegang program lain: layanan ini dilaporkan gagal
            // dengan alasannya, bukan dipindah ke port lain. Port yang berubah
            // sendiri membuat alamat situs pengguna ikut berubah.
            if let Err(err) = self.pastikan_port_bebas(&id) {
                report.failed.push(format!("{id}: {err}"));
                continue;
            }
            if let Err(err) = self.ensure_database_initialised(&id) {
                report.failed.push(format!("{id}: {err}"));
                continue;
            }
            match self.manager.start(&id) {
                Ok(_) => {
                    if let Some(result) = self.prepare_database_access(&id) {
                        match result {
                            Ok(note) => report.notes.push(format!("{id}: {note}")),
                            Err(err) => report.notes.push(format!(
                                "{id}: the default database and user could not be created: {err}"
                            )),
                        }
                    }
                    report.started.push(id)
                }
                Err(err) => report.failed.push(format!("{id}: {err}")),
            }
        }
        // Pemeriksaan ekstensi sesudah Start All: satu kali untuk versi aktif,
        // supaya UI bisa menampilkan satu baris per ekstensi.
        if report
            .started
            .iter()
            .any(|id| id == "php" || id.starts_with("php-"))
        {
            self.ekstensi_php = self.periksa_ekstensi_php();
            let gagal: Vec<String> = self
                .ekstensi_php
                .iter()
                .filter(|ext| ext.enabled && ext.loaded == Some(false))
                .map(|ext| ext.name.clone())
                .collect();
            if !gagal.is_empty() {
                report.notes.push(format!(
                    "PHP did not load these extensions even though php.ini enables them: {}",
                    gagal.join(", ")
                ));
            }
        }
        // B-19: "Start All" juga mencatat keinginan, bukan hanya start satuan.
        let mut berubah = false;
        for id in &report.started {
            if self.state.desired_running.get(id).copied() != Some(true) {
                self.state.desired_running.insert(id.clone(), true);
                berubah = true;
            }
        }
        if berubah {
            let _ = self.save();
        }
        self.catat_hasil_php(&report);
        report
    }

    pub fn stop_all(&mut self) -> ActionReport {
        let mut report = ActionReport::default();
        for (id, result) in self.manager.stop_all() {
            match result {
                Ok(()) => {
                    // B-19: "Stop All" berarti semua service memang tidak
                    // diminta menyala lagi saat aplikasi dibuka berikutnya.
                    self.state.desired_running.insert(id.clone(), false);
                    report.started.push(id)
                }
                Err(err) => report.failed.push(format!("{id}: {err}")),
            }
        }
        let _ = self.save();
        report
    }

    pub fn start_profile(
        &mut self,
        name: &str,
        fetcher: &dyn crate::download::Fetcher,
    ) -> Result<ActionReport> {
        let profile = self
            .state
            .profiles
            .get(name)
            .cloned()
            .ok_or_else(|| Error::config(format!("profile '{name}' does not exist")))?;
        // Profil harus benar-benar mengubah pengaturan: web server dan versi
        // PHP yang dipilih profil diterapkan dulu, baru service dinyalakan.
        let plan = crate::profiles::plan(&profile)?;
        if let Some(web) = &plan.web_server {
            if self.state.settings.web_server != *web {
                self.state.settings.web_server = web.clone();
            }
        }
        if let Some(php) = &plan.php_version {
            if let Some(entry) = self.state.components.get_mut("php") {
                if entry.versions.iter().any(|version| version == php) {
                    entry.active = Some(php.clone());
                }
            }
        }
        // Versi database yang dipatok profil diterapkan dengan aturan yang
        // sama seperti versi PHP: hanya kalau versinya terpasang. Versi yang
        // tidak terpasang tidak menggagalkan perpindahan profil - sisanya
        // tetap dijalankan - tetapi disebutkan di laporan, karena diam-diam
        // memakai versi lain membuat pengguna mengira susunannya sesuai profil.
        let mut catatan_versi: Vec<String> = Vec::new();
        for (id, versi) in [
            ("mysql", plan.mysql_version.as_ref()),
            ("postgres", plan.postgres_version.as_ref()),
        ] {
            let Some(versi) = versi else { continue };
            let terpasang = self
                .state
                .components
                .get(id)
                .map(|entry| entry.versions.iter().any(|ada| ada == versi))
                .unwrap_or(false);
            if !terpasang {
                let aktif = self
                    .state
                    .components
                    .get(id)
                    .and_then(|entry| entry.active.clone())
                    .unwrap_or_else(|| "nothing".to_string());
                catatan_versi.push(format!(
                    "profile '{}' pins {id} {versi}, but that version is not installed; {id} stays on {aktif}",
                    profile.name
                ));
                continue;
            }
            if let Some(entry) = self.state.components.get_mut(id) {
                entry.active = Some(versi.clone());
            }
        }
        self.save()?;

        // Berpindah profil, bukan menumpuk: service yang menyala dan tidak ada
        // di profil ini dihentikan lebih dulu, dan laporannya menyebut apa
        // yang berhenti. Membiarkannya menyala membuat pengguna mengira
        // lingkungannya sesuai profil padahal tidak.
        let mut report = ActionReport::default();
        report.notes.extend(catatan_versi);
        for status in self.manager.statuses() {
            if !status.running || plan.services.iter().any(|id| id == &status.id) {
                continue;
            }
            match self.manager.stop(&status.id) {
                Ok(_) => report.stopped.push(status.id.clone()),
                Err(err) => report
                    .failed
                    .push(format!("{}: could not be stopped: {err}", status.id)),
            }
        }

        let notes = self.rebuild_specs();
        report.notes.extend(notes);
        let apache_siap = match self.siapkan_apache(fetcher) {
            Ok(Some(catatan)) => {
                report.notes.push(catatan);
                true
            }
            Ok(None) => true,
            Err(err) => {
                report.failed.push(format!("apache: {err}"));
                false
            }
        };
        for service in plan.services {
            if service == "apache" && !apache_siap {
                continue;
            }
            if let Err(err) = self.ensure_database_initialised(&service) {
                report.failed.push(format!("{service}: {err}"));
                continue;
            }
            if self.manager.spec(&service).is_none() {
                report.skipped.push(format!("{service} (not installed)"));
                continue;
            }
            match self.manager.start(&service) {
                Ok(_) => {
                    if let Some(result) = self.prepare_database_access(&service) {
                        match result {
                            Ok(note) => report.notes.push(format!("{service}: {note}")),
                            Err(err) => report.notes.push(format!(
                                "{service}: the default database and user could not be created: {err}"
                            )),
                        }
                    }
                    report.started.push(service)
                }
                Err(err) => report.failed.push(format!("{service}: {err}")),
            }
        }
        Ok(report)
    }

    /// Menyimpan profil: menambah yang baru atau mengubah isi yang sudah ada.
    ///
    /// Nama tidak bisa diubah lewat jalur ini. Profil bawaan boleh diubah
    /// isinya, tetapi namanya tetap, karena mesin migrasi mencari profil
    /// bawaan berdasarkan nama; mengganti nama berarti pengguna dari versi
    /// lama tidak dikenali lagi.
    pub fn save_profile(&mut self, name: &str, profile: crate::profiles::Profile) -> Result<()> {
        let nama = name.trim();
        if nama.is_empty() {
            return Err(Error::config("profile name must not be empty"));
        }
        if profile.name.trim() != nama {
            return Err(Error::config(format!(
                "profile '{nama}' cannot be saved under the name '{}': a profile keeps its name",
                profile.name.trim()
            )));
        }
        // Isi profil diperiksa dengan aturan yang sama seperti saat dijalankan,
        // supaya profil yang tidak bisa dinyalakan ditolak di sini, bukan nanti
        // saat pengguna menekan Start.
        crate::profiles::plan(&profile)?;
        self.state.profiles.insert(nama.to_string(), profile);
        self.save()
    }

    /// Menghapus profil. Profil bawaan tidak bisa dihapus, hanya diubah isinya.
    ///
    /// Profil yang sedang berjalan juga tidak bisa dihapus: menghapusnya tidak
    /// akan menghentikan apa pun, jadi yang tersisa hanya lingkungan yang
    /// menyala tanpa susunan yang menjelaskannya. Pengguna menghentikannya
    /// lebih dulu, dan itu satu langkah yang terlihat.
    pub fn delete_profile(&mut self, name: &str) -> Result<()> {
        if crate::profiles::bawaan(name) {
            return Err(Error::config(format!(
                "profile '{name}' is built in, so it cannot be deleted; change its contents instead"
            )));
        }
        let Some(profile) = self.state.profiles.get(name).cloned() else {
            return Err(Error::config(format!("profile '{name}' does not exist")));
        };
        let menyala: Vec<String> = self
            .manager
            .statuses()
            .into_iter()
            .filter(|status| status.running)
            .map(|status| status.id)
            .collect();
        if crate::profiles::berjalan(&profile, &menyala) {
            return Err(Error::config(format!(
                "profile '{name}' is running, so it cannot be deleted; stop it first"
            )));
        }
        self.state.profiles.remove(name);
        self.save()
    }

    pub fn profiles(&self) -> Vec<ProfileView> {
        self.state
            .profiles
            .values()
            .map(|profil| ProfileView {
                bawaan: crate::profiles::bawaan(&profil.name),
                profil: profil.clone(),
            })
            .collect()
    }

    /// Memindai `www`, menulis virtual host, dan memperbarui file hosts.
    pub fn sync_sites(&mut self) -> Result<SyncReport> {
        let discovery = vhost::discover_sites(&self.layout.www())?;
        let mut sites = Vec::new();
        // Akar dokumen tersimpan yang tidak lagi sah: vhost situs itu tidak
        // ditulis ulang dan tidak dihapus. Menulis ulang berarti web server
        // menyajikan akar situs (dengan .env dan .git) tanpa catatan;
        // menghapus berarti situsnya mati diam-diam.
        let mut akar_tidak_sah: Vec<String> = Vec::new();
        let mut catatan_docroot: Vec<String> = Vec::new();
        for mut site in discovery.sites {
            let stored = self.state.site_state(&site.name);
            site.paused = stored.paused;
            site.tls = stored.tls && ssl::cert_aktif(&self.layout, &site.name);
            site.php_version = stored.php_version.clone();
            if let Some(rel) = stored
                .document_root
                .as_deref()
                .map(str::trim)
                .filter(|rel| !rel.is_empty())
            {
                if vhost::validasi_akar_dokumen(&site.root, rel).is_err() {
                    akar_tidak_sah.push(site.name.clone());
                    catatan_docroot.push(format!(
                        "{}: the document root \"{}\" is not there any more, so its web server configuration was left as it was. Fix the document root in the site panel, or create that folder again.",
                        site.name, rel
                    ));
                }
            }
            site.docroot = akar_dokumen_efektif(&site.root, stored.document_root.as_deref());
            // Situs tanpa versi sendiri memakai versi aktif, dan portnya juga
            // harus tercatat supaya vhost dan proses memakai angka yang sama.
            let versi = site
                .php_version
                .clone()
                .or_else(|| self.state.component("php").active.clone());
            site.php_port = match versi {
                Some(versi) => match self.port_php_untuk(&versi) {
                    Ok(port) => Some(port),
                    Err(err) => {
                        self.state.load_notes.push(err.to_string());
                        None
                    }
                },
                None => None,
            };
            sites.push(site);
        }

        let mut catatan_phpmyadmin = self.tambah_phpmyadmin(&mut sites);
        // config.inc.php selalu mengikuti port MySQL saat ini, jadi port yang
        // diubah pengguna ikut terbawa tanpa menimpa berkas yang sudah benar.
        if let Some(folder) = crate::phpmyadmin::terpasang(&self.layout) {
            if let Err(err) =
                crate::phpmyadmin::pastikan_config(&folder, self.state.settings.mysql_port)
            {
                catatan_phpmyadmin.push(format!(
                    "phpMyAdmin config.inc.php could not be written: {err}"
                ));
            }
        }

        // B-19: situs yang meminta HTTPS tetapi sertifikatnya sudah tidak ada
        // turun ke HTTP biasa (lihat apache_vhost/nginx_server), dan keadaannya
        // disebut di catatan supaya pengguna tahu kenapa HTTPS-nya hilang.
        for site in &sites {
            if !site.tls {
                continue;
            }
            let hostname = site.hostname(&self.state.settings.tld);
            if !crate::ssl::has_cert(&self.layout, &site.name) {
                catatan_phpmyadmin.push(format!(
                    "the certificate for {hostname} is gone, so the site is served over http until you create a new certificate"
                ));
                continue;
            }
            // Sertifikat kedaluwarsa tidak dipakai untuk HTTPS, dan pengguna
            // diberi tahu tanggalnya serta dua jalan keluar.
            if crate::ssl::cert_kedaluwarsa(&self.layout, &site.name) {
                let tanggal = crate::ssl::cert_expiry_date(&self.layout, &site.name)
                    .unwrap_or_else(|| "an unknown date".to_string());
                catatan_phpmyadmin.push(format!(
                    "the certificate for {hostname} expired on {tanggal}, so the site is served over http until you renew it. Create a new certificate for this site, or turn HTTPS off for it in the site panel"
                ));
            }
        }
        let (written, vhosts_changed, cadangan_vhost) = vhost::write_vhosts_kecuali(
            &sites,
            &self.state.settings,
            &self.layout,
            &akar_tidak_sah,
        )?;
        // Suntingan pengguna pada vhost buatan Larasan disalin lebih dulu, dan
        // jalur salinannya disebut supaya bisa diambil kembali.
        for salinan in &cadangan_vhost {
            catatan_phpmyadmin.push(format!(
                "your edits to a vhost file were replaced by the current site settings; the old file was kept as {}",
                salinan.display()
            ));
        }
        let entries = vhost::hosts_entries(&sites, &self.state.settings);
        // B-10: baris milik pengguna yang menunjuk hostname situs dibaca
        // sebelum blok ditulis, lalu dilaporkan. Larasan tidak mengubahnya.
        let hosts_conflicts = match std::fs::read_to_string(&self.hosts_path) {
            Ok(text) => hosts::conflicting_lines(&text, &entries),
            Err(_) => Vec::new(),
        };
        // D-2: blok hosts milik salinan ini diberi penanda berisi identitas
        // folder data, dan kunci berkas hosts berlaku lintas salinan.
        let identitas = hosts::identitas(&self.layout.data());
        let kunci = hosts::ambil_kunci(&self.hosts_path, &self.layout.data())?;
        // D-2: blok hosts membawa identitas folder data. Sesudah folder data
        // dipindah, blok untuk folder lama menunjuk situs yang sudah tidak ada
        // di tempat itu. Blok itu dibersihkan lebih dulu, bukan ditinggal
        // berdampingan dengan blok baru (yang membuat satu hostname punya dua
        // baris). Identitasnya disimpan di state supaya hanya blok milik
        // salinan ini yang disentuh.
        if let Some(lama) = self.state.hosts_identitas.clone() {
            if lama != identitas {
                match hosts::hapus_blok(&self.hosts_path, &lama) {
                    Ok(true) => catatan_phpmyadmin.push(
                        "the hosts block written for the previous data folder was removed, because its sites moved with the data folder"
                            .to_string(),
                    ),
                    Ok(false) => {}
                    Err(err) => catatan_phpmyadmin.push(format!(
                        "the hosts block written for the previous data folder could not be removed: {err}"
                    )),
                }
            }
        }
        if self.state.hosts_identitas.as_deref() != Some(identitas.as_str()) {
            self.state.hosts_identitas = Some(identitas.clone());
            if let Err(err) = self.save() {
                catatan_phpmyadmin.push(format!(
                    "the data folder identity for the hosts block could not be saved: {err}"
                ));
            }
        }
        let (hosts_changed, hosts_tak_terbaca) =
            hosts::sync_file_terperinci(&self.hosts_path, &entries, &identitas)?;
        drop(kunci);
        if !hosts_tak_terbaca.is_empty() {
            // H-1: baris hosts yang bukan UTF-8 tidak menghalangi penulisan
            // blok, tetapi pengguna harus tahu di mana barisnya.
            let daftar = hosts_tak_terbaca
                .iter()
                .map(|nomor| nomor.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let pesan = format!(
                "The hosts file has {} line(s) that are not valid UTF-8 (line {daftar}). Those lines were left byte for byte as they were, and the Larasan block was still written.",
                hosts_tak_terbaca.len()
            );
            crate::cleanup::catat(&self.layout, &pesan);
            if !self
                .state
                .load_notes
                .iter()
                .any(|catatan| catatan == &pesan)
            {
                self.state.load_notes.push(pesan);
            }
        }
        // B-07: Apache dan Nginx hanya membaca konfigurasi saat start, jadi
        // vhost baru tidak berlaku sampai server dimuat ulang. Tanpa langkah
        // ini UI melaporkan "paused." padahal situsnya masih terbuka.
        // N-16: web server hanya dimuat ulang kalau ada vhost yang benar-benar
        // berubah. Memuat ulang Apache berarti stop+start, jadi melakukannya
        // untuk aksi yang tidak menyentuh server (ganti tema) memutus situs.
        let (reloaded, reload_skipped) = if vhosts_changed {
            self.reload_web_server()?
        } else {
            (None, Some("unchanged".to_string()))
        };

        for catatan in &catatan_phpmyadmin {
            crate::cleanup::catat(&self.layout, catatan);
        }
        // Situs yang akar dokumennya tidak lagi sah: dilaporkan di tempat yang
        // sama dengan catatan sinkronisasi lainnya, bukan dihilangkan diam-diam.
        for catatan in &catatan_docroot {
            catatan_phpmyadmin.push(catatan.clone());
            crate::cleanup::catat(&self.layout, catatan);
        }
        // Spec dibangun ulang di sini juga, bukan hanya di snapshot: spec
        // layanan Procfile berasal dari folder www, jadi situs yang dihapus
        // atau diganti namanya kehilangan spec-nya, dan prosesnya harus
        // berhenti walaupun UI belum memuat snapshot berikutnya.
        for catatan in self.rebuild_specs() {
            crate::cleanup::catat(&self.layout, &catatan);
        }
        // Baris hosts milik pengguna yang menunjuk hostname situs ke alamat
        // lain tidak diubah, tapi harus bisa ditemukan lagi sesudah jendela
        // ditutup: dicatat ke log, bukan hanya dikirim ke UI.
        if !hosts_conflicts.is_empty() {
            crate::cleanup::catat(
                &self.layout,
                &format!(
                    "{} hosts line(s) outside the Larasan block point a site hostname somewhere else and were left alone: {}",
                    hosts_conflicts.len(),
                    hosts_conflicts.join("; ")
                ),
            );
        }
        Ok(SyncReport {
            sites: sites.iter().map(|site| self.view_situs(site)).collect(),
            hosts_changed,
            files_written: written.len(),
            skipped_folders: discovery.skipped,
            reloaded,
            reload_skipped,
            hosts_conflicts,
            listen_loopback_forced: self.listen_dipaksa_loopback(),
            vhost_dilewati: catatan_docroot.clone(),
        })
    }

    /// Isi httpd.conf yang seharusnya, dibuat di memori.
    fn apache_conf_contents(&self) -> Result<String> {
        let source = match self.component_exe("apache", "conf/httpd.conf") {
            Some(path) => path,
            None => return Err(self.berkas_bawaan_hilang("apache", "Apache", "conf/httpd.conf")),
        };
        let text = std::fs::read_to_string(&source).map_err(|e| Error::io(&source, e))?;
        let server_root = self
            .active_dir("apache")
            .ok_or_else(|| Error::process("Apache is not installed".to_string()))?;
        Ok(vhost::patch_httpd_conf(
            &text,
            &self.state.settings,
            &self.layout,
            &server_root,
        ))
    }

    /// Isi nginx.conf yang seharusnya, dibuat di memori.
    fn nginx_conf_contents(&self) -> Result<String> {
        let source = match self.component_exe("nginx", "conf/nginx.conf") {
            Some(path) => path,
            None => return Err(self.berkas_bawaan_hilang("nginx", "Nginx", "conf/nginx.conf")),
        };
        let text = std::fs::read_to_string(&source).map_err(|e| Error::io(&source, e))?;
        Ok(vhost::patch_nginx_conf(
            &text,
            &self.state.settings,
            &self.layout,
        ))
    }

    /// Mencari berkas mkcert apa pun namanya di folder komponen, memilih yang
    /// paling baru kalau ada beberapa.
    fn mkcert_exe(&self) -> Option<PathBuf> {
        let dir = self.active_dir("mkcert")?;
        let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
            .ok()?
            .filter_map(|entry| entry.ok().map(|item| item.path()))
            .filter(|path| {
                path.is_file()
                    && path
                        .file_name()
                        .map(|name| {
                            let name = name.to_string_lossy().to_ascii_lowercase();
                            name.starts_with("mkcert") && name.ends_with(".exe")
                        })
                        .unwrap_or(false)
            })
            .collect();
        found.sort();
        found.pop()
    }

    /// Memuat ulang web server yang sedang berjalan supaya vhost baru
    /// berlaku.
    ///
    /// N-13: Apache di Larasan berjalan sebagai proses biasa, bukan service
    /// Windows, dan `httpd -k graceful` hanya bekerja untuk service. Jadi
    /// Apache dihentikan lalu dimulai lagi lewat ServiceManager yang sudah
    /// teruji. Nginx memakai `-s reload` karena membaca pid file di prefix
    /// yang sama.
    fn reload_web_server(&mut self) -> Result<(Option<String>, Option<String>)> {
        let nginx = self.state.settings.web_server == "nginx";
        let id = if nginx { "nginx" } else { "apache" };

        let installed = if nginx {
            self.component_exe("nginx", "nginx.exe").is_some()
        } else {
            self.component_exe("apache", "bin/httpd.exe").is_some()
        };
        if !installed {
            return Ok((None, Some("not-installed".to_string())));
        }
        if !self.manager.is_running(id) {
            return Ok((None, Some("not-running".to_string())));
        }

        if nginx {
            let exe = self
                .component_exe("nginx", "nginx.exe")
                .ok_or_else(|| Error::process("nginx is not installed".to_string()))?;
            let conf = self.layout.etc().join("nginx").join("nginx.conf");
            let mut command = std::process::Command::new(&exe);
            command
                .arg("-c")
                .arg(&conf)
                .arg("-p")
                .arg(self.layout.root())
                .arg("-s")
                .arg("reload")
                .current_dir(self.layout.root());
            platform::hide_console(&mut command);
            let output = command.output().map_err(|e| {
                Error::process(format!(
                    "the vhost files were written, but nginx could not be reloaded: {e}"
                ))
            })?;
            if !output.status.success() {
                let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(Error::process(format!(
                    "the vhost files were written, but nginx refused to reload{}",
                    if detail.is_empty() {
                        String::new()
                    } else {
                        format!(": {detail}")
                    }
                )));
            }
            return Ok((Some("nginx".to_string()), None));
        }

        // Apache: stop lalu start, karena -k hanya untuk instalasi service.
        self.manager.stop(id)?;
        self.manager.start(id)?;
        Ok((Some("apache".to_string()), None))
    }

    /// Menulis satu baris ke `logs/larasan.log`.
    pub fn catat_log(&self, pesan: &str) {
        crate::cleanup::catat(&self.layout, pesan);
    }

    /// Menyetel versi PHP satu situs.
    ///
    /// Versi yang diminta harus benar-benar terpasang; memakai versi lain
    /// diam-diam bukan pilihan. Tahap ini hanya menerima versi yang sama dengan
    /// versi PHP aktif, karena beberapa PHP-FPM belum dijalankan berdampingan:
    /// vhost yang menunjuk FPM yang tidak hidup akan membuat situs mati tanpa
    /// penjelasan, dan itu lebih buruk daripada penolakan yang jelas.
    pub fn set_site_php(&mut self, name: &str, version: &str) -> Result<SyncReport> {
        let discovery = vhost::discover_sites(&self.layout.www())?;
        if !discovery.sites.iter().any(|site| site.name == name) {
            return Err(Error::config(format!("there is no site named {name}")));
        }
        let terpasang = version::installed_versions(&self.layout, "php")?;
        if !terpasang.iter().any(|ada| ada == version) {
            return Err(Error::config(format!(
                "PHP {version} is not installed, so {name} cannot use it. Installed versions: {}",
                if terpasang.is_empty() {
                    "none".to_string()
                } else {
                    terpasang.join(", ")
                }
            )));
        }
        self.state.set_site_php(name, Some(version.to_string()));
        self.state.save(&self.layout.state_file())?;
        self.sync_sites()
    }

    /// Mengubah akar dokumen satu situs. Hanya subfolder di dalam folder situs
    /// yang diterima; nilai kosong mengembalikannya ke folder situs.
    pub fn set_site_document_root(
        &mut self,
        name: &str,
        rel: Option<String>,
    ) -> Result<SyncReport> {
        let discovery = vhost::discover_sites(&self.layout.www())?;
        let site = discovery
            .sites
            .iter()
            .find(|site| site.name == name)
            .ok_or_else(|| Error::config(format!("there is no site named {name}")))?;
        let rel = rel
            .map(|nilai| nilai.trim().to_string())
            .filter(|nilai| !nilai.is_empty());
        if let Some(nilai) = rel.as_deref() {
            // Gagal di sini berarti pengguna mengetik folder yang tidak ada
            // atau di luar folder situs; jangan simpan nilai yang tidak bisa
            // disajikan.
            vhost::validasi_akar_dokumen(&site.root, nilai)?;
        }
        // Pilihan eksplisit disimpan apa adanya: string kosong berarti
        // "folder situs itu sendiri" dan tidak boleh ditimpa deteksi bawaan.
        self.state
            .set_site_document_root(name, Some(rel.unwrap_or_default()));
        self.state.save(&self.layout.state_file())?;
        self.sync_sites()
    }

    /// Berkas di folder satu situs. Hasil kedua adalah jumlah entri yang tidak
    /// dikirim karena melewati batas (symlink ke luar folder situs, entri yang
    /// tidak terbaca, atau lebih dari `sitefiles::BATAS_ENTRI`).
    pub fn site_files(&self, name: &str) -> Result<(Vec<crate::sitefiles::SiteFile>, usize)> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        crate::sitefiles::daftar(&root)
    }

    /// Catatan situs. Berkas yang belum ada berarti catatan kosong.
    ///
    /// Catatan disimpan di folder data aplikasi, bukan di folder situs: folder
    /// situs disajikan web server, jadi catatan di sana terbaca siapa pun yang
    /// menjangkau situs itu. Catatan lama di folder situs dipindahkan di sini.
    pub fn site_notes(&self, name: &str) -> Result<String> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        crate::sitefiles::baca_catatan(&self.layout, name, &root)
    }

    /// Menulis catatan situs, di folder data aplikasi.
    pub fn write_site_notes(&self, name: &str, teks: &str) -> Result<()> {
        // Nama situs divalidasi lebih dulu: catatan disimpan dengan nama itu.
        crate::sitefiles::root_situs(&self.layout.www(), name)?;
        crate::sitefiles::tulis_catatan(&self.layout, name, teks)
    }

    /// Cek Linux: rujukan berkas di folder situs yang ejaannya berbeda dari
    /// nama di disk.
    ///
    /// Hanya membaca berkas. Tidak ada service, port, atau berkas hosts yang
    /// disentuh, jadi cek ini aman dijalankan sambil semua service menyala.
    pub fn cek_linux_situs(&self, name: &str) -> Result<crate::cek_linux::LaporanCek> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        crate::cek_linux::cek(&root)
    }

    /// Paket hosting satu situs: zip berisi berkas situs dan dump yang sudah
    /// dirapikan untuk hosting Linux.
    ///
    /// Paket ditulis ke `data/paket`, bukan ke folder situs: folder situs
    /// disajikan web server, dan zip yang bisa diunduh siapa pun bukan cara
    /// mengirim paket ke pemiliknya sendiri. Alamat lokal yang diganti diambil
    /// dari alamat situs di pengaturan, jadi pengguna tidak perlu menulisnya
    /// lagi dan tidak ada alamat yang salah ketik.
    ///
    /// `sql` boleh berupa path relatif terhadap folder situs, karena berkas
    /// dump biasanya diletakkan di samping proyeknya.
    pub fn paket_hosting_situs(
        &self,
        name: &str,
        url_live: &str,
        sql: Option<&str>,
    ) -> Result<crate::paket_hosting::Laporan> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        let url_live = crate::paket_hosting::rapikan_url_live(url_live)?;
        let mut url_lokal = vec![vhost::site_url_with_port(
            name,
            &self.state.settings.tld,
            false,
            self.state.settings.http_port,
        )];
        if self.state.site_state(name).tls {
            url_lokal.push(vhost::site_url_with_port(
                name,
                &self.state.settings.tld,
                true,
                self.state.settings.https_port,
            ));
        }
        let sql_path = match sql.map(str::trim).filter(|teks| !teks.is_empty()) {
            Some(teks) => {
                let path = PathBuf::from(teks);
                Some(if path.is_absolute() {
                    path
                } else {
                    root.join(path)
                })
            }
            None => None,
        };
        let folder = self.layout.data().join("paket");
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|delta| delta.as_secs())
            .unwrap_or(0);
        let keluar = folder.join(crate::paket_hosting::nama_paket(name, epoch));
        let opsi = crate::paket_hosting::Opsi {
            url_lokal,
            url_live,
            sql: sql_path,
        };
        crate::paket_hosting::buat(&root, &keluar, &opsi)
    }

    pub fn sites(&self) -> Result<Vec<SiteView>> {
        let discovery = vhost::discover_sites(&self.layout.www())?;
        let mut daftar = discovery.sites;
        self.tambah_phpmyadmin(&mut daftar);
        Ok(daftar
            .into_iter()
            .map(|site| {
                let stored = self.state.site_state(&site.name);
                let mut site = site;
                site.paused = stored.paused;
                site.tls = stored.tls && ssl::cert_aktif(&self.layout, &site.name);
                site.php_version = stored.php_version.clone();
                site.docroot = akar_dokumen_efektif(&site.root, stored.document_root.as_deref());
                // Di sini port hanya dibaca: `sites()` tidak boleh mengubah
                // state. Alokasinya terjadi di sync_sites dan rebuild_specs.
                site.php_port = site
                    .php_version
                    .as_deref()
                    .and_then(|versi| self.state.php_fpm_port(versi));
                self.view_situs(&site)
            })
            .collect())
    }

    pub fn set_site_paused(&mut self, name: &str, paused: bool) -> Result<SyncReport> {
        self.state.set_site_paused(name, paused);
        self.save()?;
        self.sync_sites()
    }

    /// Menyimpan pengaturan baru dan menyiapkan ulang service serta vhost.
    /// Salinan pengaturan saat ini.
    pub fn settings(&self) -> Settings {
        self.state.settings.clone()
    }

    pub fn apply_settings(&mut self, mut settings: Settings) -> Result<()> {
        // N-04: aturan TLD sama dengan aturan nama situs, supaya UI dan engine
        // tidak berbeda pendapat. Huruf kecil, angka, tanda hubung, tanpa
        // titik, tidak diakhiri tanda hubung.
        settings.tld = validate_tld(&settings.tld)?;
        // Folder PHP sistem yang tidak bisa dipakai ditolak di sini, bukan
        // disimpan lalu gagal saat PHP dinyalakan.
        if let Some(dir) = settings.system_php_dir.clone() {
            settings.system_php_dir = Some(crate::bootstrap::validate_system_php_dir(
                &dir,
                self.layout.root(),
            )?);
        }
        if settings.backup_keep == 0 {
            return Err(Error::config("keep at least 1 backup"));
        }
        if settings.http_port == settings.https_port {
            return Err(Error::config(
                "the HTTP and HTTPS ports must differ".to_string(),
            ));
        }
        for (label, port) in [
            ("HTTP", settings.http_port),
            ("HTTPS", settings.https_port),
            ("MySQL", settings.mysql_port),
            ("PHP FastCGI", settings.php_fastcgi_port),
        ] {
            if port == 0 {
                return Err(Error::config(format!(
                    "the {label} port must be between 1 and 65535"
                )));
            }
        }
        let mut seen: Vec<(&str, u16)> = vec![
            ("HTTP", settings.http_port),
            ("HTTPS", settings.https_port),
            ("MySQL", settings.mysql_port),
            ("PHP FastCGI", settings.php_fastcgi_port),
        ];
        seen.sort_by_key(|(_, port)| *port);
        for pair in seen.windows(2) {
            if let [(first_label, first_port), (second_label, second_port)] = pair {
                if first_port == second_port {
                    return Err(Error::config(format!(
                        "the {first_label} and {second_label} ports must differ (both are {first_port})"
                    )));
                }
            }
        }
        if settings.web_server != "apache" && settings.web_server != "nginx" {
            return Err(Error::config(format!(
                "unknown web server: {}",
                settings.web_server
            )));
        }
        // B-04: hanya perubahan yang benar-benar mengubah cara service
        // dijalankan (port, web server, PHP sistem) yang perlu menghentikan
        // service. Mengganti tema tidak boleh mematikan Apache/PHP/MySQL.
        let previous = self.state.settings.clone();
        let hosts_lama = self.hosts_path.clone();
        let hosts_path_baru = settings
            .hosts_path
            .clone()
            .unwrap_or_else(platform::default_hosts_path);
        if settings_need_restart(&previous, &settings) {
            // Port bisa berubah di sini. Proses yang masih hidup memegang port
            // lama, jadi ia harus berhenti dulu; kalau tidak, konfigurasi baru
            // tidak pernah dipakai dan start berikutnya menemukan port lama
            // sibuk.
            self.manager.stop_all();
        }

        self.state.settings = settings;
        self.hosts_path = hosts_path_baru;
        // Konfigurasi ditulis lebih dulu. Kalau gagal, pengaturan lama
        // dikembalikan supaya tidak ada state tersimpan yang tidak cocok
        // dengan berkas konfigurasi di disk.
        if let Err(err) = self.rewrite_configs() {
            self.state.settings = previous;
            self.hosts_path = self
                .state
                .settings
                .hosts_path
                .clone()
                .unwrap_or_else(platform::default_hosts_path);
            return Err(err);
        }
        // B-37: spec disusun ulang lebih dulu (sync memuat ulang web server
        // memakai spec, jadi spec lama akan memuat ulang konfigurasi lama),
        // lalu situs dan hosts ditulis, baru state disimpan. Kalau hosts gagal
        // (misalnya tidak Administrator), tidak ada state tersimpan yang
        // mengaku berhasil.
        self.rebuild_specs();
        if let Err(err) = self.sync_sites() {
            // Konfigurasi dikembalikan ke pengaturan lama supaya state.json di
            // disk dan berkas konfigurasi tidak berbeda pendapat: keduanya
            // tetap versi lama, dan pengguna melihat galatnya.
            self.state.settings = previous;
            self.hosts_path = hosts_lama.clone();
            let _ = self.rewrite_configs();
            self.rebuild_specs();
            return Err(Error::config(format!(
                "the settings were not saved because writing the vhost and hosts files failed: {err}"
            )));
        }
        self.save()?;
        // B-21: blok Larasan di berkas hosts lama dibersihkan setelah berkas
        // baru benar-benar ditulis. Urutan sebaliknya akan menghapus entri
        // situs dari berkas lama padahal pengganti belum ada, dan pengguna
        // kehilangan hosts sampai sync berikutnya.
        if hosts_lama != self.hosts_path {
            // Blok yang ditulis Larasan membawa identitas salinan ini, bukan id
            // "lama". `sync_file(&[], ...)` hanya mengenali blok format lama,
            // jadi blok beridentitas dulu tertinggal di berkas hosts lama dan
            // satu hostname punya dua baris - satu dari berkas lama, satu dari
            // berkas baru.
            let identitas = hosts::identitas(&self.layout.data());
            if let Err(err) = hosts::hapus_blok(&hosts_lama, &identitas) {
                return Err(Error::config(format!(
                    "settings were saved and the new hosts file was written, but the Larasan block in the old file {} could not be removed: {err}",
                    hosts_lama.display()
                )));
            }
            // Berkas hosts dari versi Larasan yang lebih tua bisa memuat blok
            // tanpa identitas; blok itu juga dibersihkan, dan kegagalannya
            // tidak menutupi hasil di atas.
            let _ = hosts::sync_file(&hosts_lama, &[]);
        }
        Ok(())
    }

    pub fn set_web_server(&mut self, id: &str) -> Result<()> {
        if id != "apache" && id != "nginx" {
            return Err(Error::config(format!("unknown web server: {id}")));
        }
        self.state.settings.web_server = id.to_string();
        self.save()
    }

    pub fn install(
        &mut self,
        component: &Component,
        fetcher: &dyn Fetcher,
    ) -> Result<InstallReport> {
        let prepared = download::prepare_component(component, &self.layout, fetcher)?;
        self.install_prepared(component, &prepared)
    }

    /// Apakah paket Apache siap dipakai: conf menunjuk folder versi aktif,
    /// folder modules ada dan berisi, dan setiap modul yang dimuat ada
    /// berkasnya. Hasilnya dipakai sebelum start supaya httpd tidak berhenti
    /// dengan "Cannot load modules/... module could not be found" tanpa
    /// penjelasan.
    pub fn periksa_apache(&self) -> ApacheSiap {
        let Some(server_root) = self.active_dir("apache") else {
            return ApacheSiap::TidakBisaDiperbaiki {
                pesan: "Apache is not installed".to_string(),
            };
        };
        if !server_root.join("bin").join("httpd.exe").exists() {
            return ApacheSiap::TidakBisaDiperbaiki {
                pesan: format!(
                    "the Apache folder {} has no bin/httpd.exe",
                    server_root.display()
                ),
            };
        }
        let jumlah_so = jumlah_modul(&server_root);
        // Folder modules yang hilang seluruhnya (atau kosong) adalah paket
        // tidak lengkap, dan repair bisa mengembalikannya: pemasangan ulang
        // membuat folder itu lagi. Dulu pemeriksaan konfigurasi menolak lebih
        // dulu, hasilnya TidakBisaDiperbaiki, dan perbaikan otomatis tidak
        // pernah dijalankan sehingga pengguna berhenti di galat Apache mentah.
        if !server_root.join("modules").is_dir() || jumlah_so == 0 {
            return ApacheSiap::PerluPerbaikan {
                server_root,
                jumlah_so,
                modul_hilang: Vec::new(),
                sebab: "the modules folder in the Apache version folder is missing or empty"
                    .to_string(),
            };
        }
        // Conf vendor (conf/httpd.conf di folder versi) yang hilang bukan
        // "Apache tidak terpasang": folder versinya ada, httpd.exe ada, dan
        // repair mengembalikan berkas itu. Dulu keadaan ini berakhir sebagai
        // TidakBisaDiperbaiki "Apache is not installed", jadi repair tidak
        // pernah jalan dan pengguna diarahkan memasang ulang dari nol.
        if !server_root.join("conf").join("httpd.conf").is_file() {
            return ApacheSiap::PerluPerbaikan {
                server_root,
                jumlah_so,
                modul_hilang: Vec::new(),
                sebab: "conf/httpd.conf is missing from the Apache version folder".to_string(),
            };
        }
        let conf = match self.ensure_apache_conf() {
            Ok(conf) => conf,
            Err(err) => {
                return ApacheSiap::TidakBisaDiperbaiki {
                    // Tanpa awalan jenis galat: layar menampilkan sebabnya saja.
                    pesan: err.pesan_murni(),
                };
            }
        };
        let isi = match std::fs::read_to_string(&conf) {
            Ok(isi) => isi,
            Err(err) => {
                return ApacheSiap::TidakBisaDiperbaiki {
                    pesan: format!("{}: {err}", conf.display()),
                }
            }
        };
        let mut hilang = vhost::modul_yang_hilang(&isi, &server_root);
        // Modul wajib yang berkasnya tidak ada juga membuat paket tidak
        // lengkap, walaupun generator sudah menonaktifkan barisnya di conf.
        // Tanpa ini, paket yang kehilangan mod_ssl dianggap siap dan vhost SSL
        // gagal saat dipakai.
        for (_, berkas) in MODUL_WAJIB {
            let jalur = server_root.join("modules").join(berkas);
            if !jalur.is_file() && !hilang.iter().any(|item| item.contains(berkas)) {
                hilang.push(format!("{berkas} (missing from the package)"));
            }
        }
        // Conf yang tidak memuat satu pun baris LoadModule untuk modul wajib
        // (mis. conf vendor yang kosong) membuat httpd berhenti pada baris
        // pertama yang memuat modul, padahal berkas modulnya ada sehingga
        // pemeriksaan modul hilang tidak menangkapnya. Patokannya bukan jumlah
        // baris conf, tapi apakah modul wajib benar-benar dimuat.
        if modul_wajib_belum_aktif(&isi, &server_root) {
            let belum: Vec<String> = MODUL_WAJIB
                .iter()
                .filter(|(nama, berkas)| {
                    server_root.join("modules").join(berkas).exists()
                        && !isi.lines().any(|baris| {
                            baris
                                .trim_start()
                                .starts_with(&format!("LoadModule {nama} "))
                        })
                })
                .map(|(nama, _)| format!("{nama} (not loaded by httpd.conf)"))
                .collect();
            return ApacheSiap::PerluPerbaikan {
                server_root,
                jumlah_so,
                modul_hilang: belum,
                sebab: "conf/httpd.conf does not load the modules Apache needs".to_string(),
            };
        }
        let modules_kosong = !server_root.join("modules").is_dir() || jumlah_so == 0;
        if !modules_kosong && hilang.is_empty() {
            return ApacheSiap::Siap;
        }
        ApacheSiap::PerluPerbaikan {
            server_root,
            jumlah_so,
            modul_hilang: hilang,
            sebab: String::new(),
        }
    }

    /// Pesan untuk Repair saat Apache sudah lengkap: memasang ulang paket yang
    /// sehat hanya menambah risiko (folder dihapus lalu ditulis lagi) tanpa
    /// manfaat apa pun.
    pub fn apache_sudah_lengkap(&self) -> Option<String> {
        let ApacheSiap::Siap = self.periksa_apache() else {
            return None;
        };
        let versi = self.versi_aktif("apache").unwrap_or_default();
        let jumlah_so = self
            .active_dir("apache")
            .map(|dir| jumlah_modul(&dir))
            .unwrap_or(0);
        Some(format!(
            "Apache {versi} is already complete: bin/httpd.exe is there and {jumlah_so} module files are present, so nothing was reinstalled."
        ))
    }

    /// Memeriksa paket Apache dan memasang ulangnya sekali kalau tidak
    /// lengkap, dengan mengunduh lewat fetcher. Dipakai jalur start yang tidak
    /// lewat lapisan command: start_all (tray, autostart) dan start_profile.
    pub fn siapkan_apache(
        &mut self,
        fetcher: &dyn crate::download::Fetcher,
    ) -> Result<Option<String>> {
        // Pemulihan cadangan tidak boleh bergantung pada jaringan: dikerjakan
        // sebelum apa pun yang mengunduh.
        let dipulihkan = self
            .versi_aktif("apache")
            .and_then(|versi| self.pulihkan_cadangan_komponen("apache", &versi));
        let (versi, jumlah_so, modul_hilang) = match self.periksa_apache() {
            ApacheSiap::Siap => return Ok(dipulihkan),
            // Keadaan yang tidak bisa diperbaiki otomatis (mis. bin/httpd.exe
            // hilang) tetap diberitahukan sebagai catatan. Apache yang memang
            // belum dipasang bukan keadaan rusak, jadi tidak ada catatan.
            ApacheSiap::TidakBisaDiperbaiki { pesan } => {
                return if self.versi_aktif("apache").is_some() {
                    Ok(Some(pesan))
                } else {
                    Ok(None)
                };
            }
            ApacheSiap::PerluPerbaikan {
                jumlah_so,
                modul_hilang,
                ..
            } => (
                self.versi_aktif("apache")
                    .ok_or_else(|| Error::config("Apache is not installed".to_string()))?,
                jumlah_so,
                modul_hilang,
            ),
        };
        let _ = (jumlah_so, modul_hilang);
        let checksum = self.checksum_perbaikan("apache", &versi).ok_or_else(|| {
            Error::config(format!(
                "Apache {versi} was installed by an older Larasan that did not record the SHA-256 of its download, and this version has no checksum built into the app, so it cannot be reinstalled automatically without verifying it. Open Components, press Repair on Apache and paste the SHA-256 from the vendor's page."
            ))
        })?;
        let template = crate::catalog::find_template("apache")
            .ok_or_else(|| Error::config("component 'apache' is not in the catalog".to_string()))?;
        let mut component = crate::catalog::resolve(&template, &versi, Some(&checksum))?;
        if let Some(url) = self.url_tersimpan("apache", &versi) {
            component.url = url;
        }
        let prepared = crate::download::prepare_component(&component, &self.layout, fetcher)?;
        self.perbaiki_apache_dengan(&component, &prepared)
    }

    /// Memeriksa paket Apache dan, kalau tidak lengkap, memasang ulangnya
    /// SEKALI dari paket yang sudah diunduh. Pemeriksaan diulang sesudahnya:
    /// kalau masih tidak lengkap (paket sumbernya sendiri kurang), galatnya
    /// menyebut ServerRoot, jumlah berkas .so, dan modul pertama yang hilang.
    /// Satu percobaan per pemanggilan, tanpa percobaan ulang di latar belakang.
    pub fn perbaiki_apache_dengan(
        &mut self,
        component: &Component,
        prepared: &download::Prepared,
    ) -> Result<Option<String>> {
        let sebelum = self.periksa_apache();
        let (jumlah_so, modul_hilang, sebab) = match sebelum {
            ApacheSiap::Siap => return Ok(None),
            ApacheSiap::TidakBisaDiperbaiki { pesan } => return Err(Error::config(pesan)),
            ApacheSiap::PerluPerbaikan {
                jumlah_so,
                modul_hilang,
                sebab,
                ..
            } => (jumlah_so, modul_hilang, sebab),
        };
        let laporan = self.repair_prepared(component, prepared)?;
        match self.periksa_apache() {
            ApacheSiap::Siap => Ok(Some(catatan_perbaikan(
                &laporan,
                &sebab,
                jumlah_so,
                modul_hilang.len(),
            ))),
            ApacheSiap::PerluPerbaikan {
                server_root,
                jumlah_so,
                modul_hilang,
                sebab,
            } => Err(Error::config(format!(
                "Apache is still incomplete after reinstalling it. ServerRoot: {}. Module files found: {}. First missing module: {}. Cause: {}. The downloaded package itself is incomplete; install Apache again from Components.",
                server_root.display(),
                jumlah_so,
                modul_hilang
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string()),
                if sebab.is_empty() {
                    "the module files in the package are incomplete".to_string()
                } else {
                    sebab
                }
            ))),
            ApacheSiap::TidakBisaDiperbaiki { pesan } => Err(Error::config(pesan)),
        }
    }

    /// SHA-256 yang dicatat saat versi komponen itu dipasang. `None` berarti
    /// versi itu dipasang oleh Larasan lama yang belum mencatat checksum.
    pub fn checksum_tersimpan(&self, id: &str, version: &str) -> Option<String> {
        self.state.component(id).checksums.get(version).cloned()
    }

    /// Folder versi aktif sebuah komponen, untuk dibuka dari UI.
    pub fn folder_komponen_aktif(&self, id: &str) -> Option<std::path::PathBuf> {
        self.active_dir(id)
    }

    /// URL arsip yang berhasil dipakai saat versi itu dipasang.
    pub fn url_tersimpan(&self, id: &str, version: &str) -> Option<String> {
        self.state.component(id).urls.get(version).cloned()
    }

    /// Checksum yang dipakai untuk memasang ulang: yang dicatat saat versi itu
    /// dipasang, atau yang ditanam di aplikasi untuk versi yang didukung.
    /// `None` berarti unduhan tidak bisa diverifikasi, dan pemasangan ulang
    /// otomatis tidak boleh menebak.
    pub fn checksum_perbaikan(&self, id: &str, version: &str) -> Option<String> {
        self.checksum_tersimpan(id, version)
            .or_else(|| crate::checksum_bawaan::cari(id, version).map(str::to_string))
    }

    /// Versi aktif sebuah komponen, untuk menyusun komponen yang dipasang ulang.
    pub fn versi_aktif(&self, id: &str) -> Option<String> {
        let component = self.state.component(id);
        version::resolve_active(&component.versions, component.active.as_deref())
            .map(str::to_string)
    }

    /// Memasang ulang komponen yang sudah terpasang.
    ///
    /// Folder versi lama TIDAK dihapus lebih dulu. Pemasangan berjalan ke
    /// folder sementara di sebelah folder versi, hasilnya diperiksa lengkap
    /// (`download::verifikasi_paket`), baru folder lama ditukar dengan folder
    /// baru dalam satu langkah rename. Kalau unduhan terputus, ekstraksi
    /// gagal, atau disk penuh, folder lama tetap utuh dan masih bisa dipakai:
    /// sebelum ini, repair menghapus folder lama lebih dulu sehingga kegagalan
    /// di tengah meninggalkan pengguna tanpa komponen sama sekali.
    ///
    /// Hanya folder versi komponen itu yang disentuh; situs, hosts, database,
    /// dan konfigurasi pengguna tidak.
    pub fn repair_prepared(
        &mut self,
        component: &Component,
        prepared: &download::Prepared,
    ) -> Result<RepairReport> {
        let layanan = match component.id.as_str() {
            "mariadb" => "mysql",
            lain => lain,
        };
        let menyala = self
            .manager
            .status(layanan)
            .map(|status| status.running)
            .unwrap_or(false);
        if menyala {
            self.manager.stop(layanan)?;
        }
        let mut hasil = self.pasang_ulang_aman(component, prepared);
        // Service dinyalakan lagi HANYA kalau repair berhasil. Menyalakan
        // kembali sesudah repair gagal berarti menjalankan service dengan
        // konfigurasi yang belum benar, dan pengguna melihat galat yang
        // membingungkan; lebih jujur membiarkannya mati dengan pesan jelas.
        let mut gagal_nyala: Option<String> = None;
        let berhasil = hasil.is_ok();
        let dinyalakan = if menyala && berhasil {
            match self.manager.start(layanan) {
                Ok(status) => Some(status.running),
                Err(err) => {
                    gagal_nyala = Some(err.pesan_murni());
                    Some(false)
                }
            }
        } else {
            None
        };
        match &mut hasil {
            Ok(report) => {
                report.dihentikan = menyala;
                report.dinyalakan_kembali = dinyalakan;
            }
            Err(err) => {
                if menyala {
                    let teks = format!(
                        "{} was running before the repair and is stopped now, because starting it again with a repair that failed would only hide the problem. Start it from the Services list once the repair succeeds.",
                        component.display
                    );
                    *err = Error::msg(format!("{} {}", err.pesan_murni(), teks));
                }
                let _ = &gagal_nyala;
            }
        }
        hasil
    }

    /// Inti pemasangan ulang: pasang ke folder sementara, verifikasi, tukar.
    /// Service dan keadaan menyala tidak disentuh di sini; pemanggil yang
    /// mengurusnya.
    fn pasang_ulang_aman(
        &mut self,
        component: &Component,
        prepared: &download::Prepared,
    ) -> Result<RepairReport> {
        let target = self
            .layout
            .component_version_dir(&component.id, &component.version);
        let induk = target
            .parent()
            .ok_or_else(|| Error::io(&target, std::io::Error::from(std::io::ErrorKind::NotFound)))?
            .to_path_buf();
        std::fs::create_dir_all(&induk).map_err(|e| Error::io(&induk, e))?;
        // Folder sementara dan cadangan berada di folder induk yang sama
        // dengan folder versi, jadi penukarannya rename di satu volume:
        // tidak ada salinan setengah jalan yang bisa terlihat sebagai versi
        // terpasang. Namanya diawali titik dan bukan angka, sehingga
        // `version::installed_versions` tidak pernah membacanya sebagai versi.
        let sementara = induk.join(format!(".repair-{}-{}", component.id, component.version));
        let cadangan = induk.join(format!(".lama-{}-{}", component.id, component.version));

        // Aplikasi bisa berhenti tepat di antara dua rename penukaran: folder
        // versi sudah pindah ke cadangan, folder baru belum masuk. Dalam
        // keadaan itu cadangan adalah SATU-SATUNYA salinan instalasi, jadi ia
        // dipulihkan lebih dulu, bukan dihapus.
        let mut dipulihkan = false;
        if !target.exists()
            && cadangan.is_dir()
            && cadangan_layak(component, &cadangan)
            && std::fs::rename(&cadangan, &target).is_ok()
        {
            dipulihkan = true;
        }
        // Sisa folder sementara dari percobaan sebelumnya dibersihkan; kalau
        // tidak bisa, repair tidak dimulai dan pengguna diberi tahu jalurnya,
        // bukan dibiarkan dengan folder seukuran paket Apache yang tak terpakai.
        if sementara.exists() {
            std::fs::remove_dir_all(&sementara).map_err(|e| {
                Error::msg(format!(
                    "the leftover folder {} from an earlier repair could not be removed, so the repair was not started: {e}",
                    sementara.display()
                ))
            })?;
        }
        let mut sisa: Vec<std::path::PathBuf> = Vec::new();
        // Cadangan yang masih ada padahal folder versi ada hanyalah salinan
        // lama. Kalau pembersihannya gagal, jalurnya dilaporkan, bukan
        // ditelan.
        if target.exists() && cadangan.exists() && std::fs::remove_dir_all(&cadangan).is_err() {
            sisa.push(cadangan.clone());
        }

        // Angka pembanding diambil dari arsip sumber sebelum arsipnya dihapus
        // oleh fase pasang.
        let harapan_so = download::hitung_so_arsip(&prepared.path);
        let report = match download::install_ke(component, &self.layout, prepared, &sementara) {
            Ok(report) => report,
            Err(err) => {
                if std::fs::remove_dir_all(&sementara).is_err() && sementara.exists() {
                    sisa.push(sementara.clone());
                }
                return Err(gagal_dengan_sisa(err, &sisa));
            }
        };
        if let Err(err) = download::verifikasi_paket(component, &sementara, harapan_so) {
            if std::fs::remove_dir_all(&sementara).is_err() && sementara.exists() {
                sisa.push(sementara.clone());
            }
            return Err(gagal_dengan_sisa(err, &sisa));
        }
        let dihapus = target.exists();
        if dihapus {
            if let Err(err) = std::fs::rename(&target, &cadangan) {
                if std::fs::remove_dir_all(&sementara).is_err() && sementara.exists() {
                    sisa.push(sementara.clone());
                }
                return Err(gagal_dengan_sisa(Error::io(&target, err), &sisa));
            }
        }
        if let Err(err) = std::fs::rename(&sementara, &target) {
            let pulih = !dihapus || std::fs::rename(&cadangan, &target).is_ok();
            if std::fs::remove_dir_all(&sementara).is_err() && sementara.exists() {
                sisa.push(sementara.clone());
            }
            let pesan = if pulih {
                format!(
                    "the new {} folder could not be moved into place, so the previous installation was restored: {err}",
                    component.display
                )
            } else {
                format!(
                    "the new {} folder could not be moved into place, and the previous installation could not be restored; it is still at {}: {err}",
                    component.display,
                    cadangan.display()
                )
            };
            return Err(gagal_dengan_sisa(Error::msg(pesan), &sisa));
        }
        if dihapus && std::fs::remove_dir_all(&cadangan).is_err() && cadangan.exists() {
            sisa.push(cadangan.clone());
        }
        let entry = self
            .state
            .components
            .entry(component.id.clone())
            .or_default();
        if !entry.versions.iter().any(|v| v == &report.version) {
            entry.versions.push(report.version.clone());
        }
        version::sort_versions(&mut entry.versions);
        entry.active = Some(report.version.clone());
        if !prepared.checksum.is_empty() {
            entry
                .checksums
                .insert(report.version.clone(), prepared.checksum.clone());
        }
        if !prepared.url.is_empty() {
            entry
                .urls
                .insert(report.version.clone(), prepared.url.clone());
        }
        self.save()?;
        // Konfigurasi yang gagal disiapkan sesudah penukaran tidak boleh
        // ditelan: pengguna akan melihat "reinstalled" padahal httpd.conf atau
        // php.ini tidak ikut disiapkan.
        let config_error = self.siapkan_konfigurasi(&component.id);
        self.rebuild_specs();
        Ok(RepairReport {
            version: report.version,
            folder: target,
            dihapus,
            dihentikan: false,
            dipulihkan,
            dinyalakan_kembali: None,
            sisa_folder: sisa,
            config_error,
        })
    }

    /// Memasang ulang komponen: unduh (lewat fetcher) lalu pasang.
    pub fn repair(
        &mut self,
        component: &Component,
        fetcher: &dyn crate::download::Fetcher,
    ) -> Result<RepairReport> {
        // Cadangan sisa penukaran dipulihkan lebih dulu, sebelum unduhan:
        // kalau pemulihan berhasil, tidak ada yang perlu diunduh.
        if let Some(pesan) = self.pulihkan_cadangan_komponen(&component.id, &component.version) {
            self.state.load_notes.push(pesan);
        }
        let prepared = download::prepare_component(component, &self.layout, fetcher)?;
        self.repair_prepared(component, &prepared)
    }

    /// Memasang komponen yang berkasnya sudah diunduh dan diverifikasi.
    ///
    /// B-32: unduhan bisa berjalan lama, dan dulu seluruh proses itu berjalan
    /// sambil memegang kunci state aplikasi sehingga semua perintah lain
    /// menunggu. Fase unduh dipisah (`download::prepare_component`) supaya
    /// pemanggil bisa melepas kunci selama jaringan bekerja.
    pub fn install_prepared(
        &mut self,
        component: &Component,
        prepared: &download::Prepared,
    ) -> Result<InstallReport> {
        let report = download::install_prepared(component, &self.layout, prepared)?;
        let entry = self
            .state
            .components
            .entry(component.id.clone())
            .or_default();
        if !entry.versions.iter().any(|v| v == &report.version) {
            entry.versions.push(report.version.clone());
        }
        version::sort_versions(&mut entry.versions);
        if entry.active.is_none() {
            entry.active = Some(report.version.clone());
        }
        if !prepared.checksum.is_empty() {
            entry
                .checksums
                .insert(report.version.clone(), prepared.checksum.clone());
        }
        if !prepared.url.is_empty() {
            entry
                .urls
                .insert(report.version.clone(), prepared.url.clone());
        }
        self.save()?;
        let _ = self.siapkan_konfigurasi(&component.id);
        self.rebuild_specs();
        Ok(report)
    }

    pub fn switch_version(&mut self, id: &str, version: &str) -> Result<()> {
        let installed = version::installed_versions(&self.layout, id)?;
        if !installed.iter().any(|item| item == version) {
            return Err(Error::config(format!(
                "version {version} of {id} is not installed"
            )));
        }
        // Versi PHP mana yang tadinya menyala, dicatat sebelum id-nya berubah.
        // Mengganti versi aktif mengubah id layanan ("php" menjadi
        // "php-<versi lama>"), jadi id lama tidak bisa dipakai lagi sesudahnya.
        let php_berjalan: Vec<String> = if id == "php" {
            let status = self.manager.statuses();
            let menyala: Vec<String> = status
                .iter()
                .filter(|status| status.running)
                .filter_map(|status| self.versi_dari_id_php(&status.id))
                .collect();
            // Proses yang berjalan harus dihentikan sebelum id layanannya
            // berubah: proses versi lama masih memegang port versi itu, dan
            // port setiap versi sekarang TETAP (tidak dipindah saat dipakai).
            // Tanpa penghentian ini, versi lama tidak bisa menyala lagi dengan
            // id barunya karena portnya dipegang proses yang salah id.
            let id_menyala: Vec<String> = status
                .iter()
                .filter(|status| status.running)
                .filter(|status| self.versi_dari_id_php(&status.id).is_some())
                .map(|status| status.id.clone())
                .collect();
            for layanan in id_menyala {
                let _ = self.manager.stop(&layanan);
            }
            menyala
        } else {
            Vec::new()
        };

        self.state.set_active(id, version);
        self.save()?;
        self.rebuild_specs();
        // B-28: konfigurasi yang menunjuk folder versi (php.ini, httpd.conf,
        // nginx.conf, my.ini) harus disiapkan untuk versi baru, dan service
        // yang sedang menyala harus dijalankan ulang. Tanpa itu aplikasi
        // melaporkan versi baru sementara proses yang berjalan masih versi
        // lama.
        let _ = self.prepare_component_config(id);
        let layanan = match id {
            "mariadb" => "mysql",
            other => other,
        };
        let menyala = self
            .manager
            .status(layanan)
            .map(|status| status.running)
            .unwrap_or(false);
        if menyala && id != "php" {
            self.manager.restart(layanan)?;
        }

        // P2-6: situs yang dipin ke versi lama harus tetap menyala sesudah
        // versi aktif diganti. Kegagalan satu versi dicatat pada situs yang
        // memakainya (php_masalah), bukan sebagai kegagalan global, dan versi
        // lain tetap dinyalakan.
        if id == "php" {
            let mut laporan = ActionReport::default();
            // PHP tadinya menyala: versi aktif yang baru ikut dinyalakan,
            // supaya mengganti versi aktif tidak mematikan PHP untuk situs yang
            // mengikuti versi aktif.
            let ada_yang_menyala = !php_berjalan.is_empty();
            for versi in php_berjalan {
                let id_baru = self.id_layanan_php(&versi);
                if self.manager.spec(&id_baru).is_none() {
                    // Tidak ada situs yang memakai versi itu lagi: tidak ada
                    // yang perlu dinyalakan.
                    continue;
                }
                match self.start_service(&id_baru) {
                    Ok(_) => laporan.started.push(id_baru),
                    Err(err) => laporan.failed.push(format!("{id_baru}: {err}")),
                }
            }
            if ada_yang_menyala && self.manager.spec("php").is_some() {
                match self.start_service("php") {
                    Ok(_) => laporan.started.push("php".to_string()),
                    Err(err) => laporan.failed.push(format!("php: {err}")),
                }
            }
            self.catat_hasil_php(&laporan);
        }
        Ok(())
    }

    /// Menambahkan phpMyAdmin sebagai situs sintetis kalau ia terpasang.
    ///
    /// phpMyAdmin dipasang di bin/phpmyadmin, bukan di www, jadi ia tidak
    /// ditemukan discover_sites. Supaya bisa dibuka seperti situs, ia memakai
    /// jalur vhost dan hosts yang sama. Kalau pengguna sudah punya situs
    /// bernama phpmyadmin, situs pengguna yang menang dan phpMyAdmin tidak
    /// dipublikasikan.
    fn tambah_phpmyadmin(&self, sites: &mut Vec<vhost::Site>) -> Vec<String> {
        let mut catatan = Vec::new();
        let Some(folder) = crate::phpmyadmin::terpasang(&self.layout) else {
            return catatan;
        };
        if sites
            .iter()
            .any(|site| site.name.eq_ignore_ascii_case("phpmyadmin"))
        {
            catatan.push(
                "phpMyAdmin is installed, but there is already a site named phpmyadmin, so the site is used and phpMyAdmin is not published".to_string(),
            );
            return catatan;
        }
        let mut situs = vhost::Site::new("phpmyadmin", &folder);
        situs.php = true;
        sites.push(situs);
        catatan
    }

    /// Menjalankan Composer (install atau update) untuk satu situs.
    ///
    /// Tidak pernah dipanggil otomatis: hanya dari perintah pengguna.
    pub fn composer_run(
        &mut self,
        name: &str,
        aksi: &str,
    ) -> Result<crate::composer::ComposerReport> {
        let root = crate::sitefiles::root_situs(&self.layout.www(), name)?;
        let aksi = crate::composer::Aksi::dari_teks(aksi)?;
        let versi = self.versi_php_situs(name);
        let path = self.path_proses();
        crate::composer::jalankan_dengan_path(
            &self.layout,
            name,
            &root,
            aksi,
            versi.as_deref(),
            path.as_deref(),
        )
    }

    /// Versi PHP yang dipakai satu situs: versi situs itu sendiri, atau versi
    /// aktif kalau situs tidak memilih. Aturan yang sama dengan penulisan
    /// vhost, dipakai juga saat menjalankan Composer: Composer yang dijalankan
    /// dengan versi lain bisa menolak atau memasang paket yang tidak cocok.
    pub fn versi_php_situs(&self, name: &str) -> Option<String> {
        self.state
            .site_state(name)
            .php_version
            .clone()
            .or_else(|| self.state.component("php").active.clone())
    }

    /// Membuka phpMyAdmin di peramban.
    ///
    /// Menolak dengan pesan jelas kalau phpMyAdmin belum terpasang atau MariaDB
    /// belum menyala: membuka halaman yang pasti galat bukan bantuan.
    pub fn open_phpmyadmin(&mut self) -> Result<String> {
        let folder = crate::phpmyadmin::terpasang(&self.layout).ok_or_else(|| {
            Error::config(
                "phpMyAdmin is not installed. Install it from Tools > Components... first."
                    .to_string(),
            )
        })?;
        let mysql_menyala = self
            .manager
            .statuses()
            .iter()
            .any(|status| status.id == "mysql" && status.running);
        if !mysql_menyala {
            return Err(Error::config(
                "MariaDB is not running, so phpMyAdmin cannot connect. Start MariaDB first."
                    .to_string(),
            ));
        }
        crate::phpmyadmin::pastikan_config(&folder, self.state.settings.mysql_port)?;
        self.sync_sites()?;
        let url = crate::phpmyadmin::url(&self.state.settings);
        crate::platform::open_url(&url)?;
        Ok(url)
    }

    /// Menghentikan layanan yang dinyalakan sebuah profil.
    ///
    /// Hanya layanan yang tercantum di profil itu yang disentuh; layanan yang
    /// dinyalakan di luar profil dibiarkan. Laporan menyebut mana yang
    /// dihentikan dan mana yang memang tidak menyala, supaya pengguna tidak
    /// menebak.
    pub fn stop_profile(&mut self, name: &str) -> Result<ActionReport> {
        let profile = self
            .state
            .profiles
            .get(name)
            .cloned()
            .ok_or_else(|| Error::config(format!("profile '{name}' does not exist")))?;
        let plan = crate::profiles::plan(&profile)?;
        let mut report = ActionReport::default();
        for service in plan.services {
            // Layanan yang memang belum menyala bukan kegagalan, dan bukan
            // juga "dihentikan": pengguna tidak boleh melihat galat untuk hal
            // yang bukan salahnya, atau laporan yang mengaku menghentikan
            // sesuatu yang tidak pernah berjalan.
            let menyala = self.manager.is_running(&service);
            match self.stop_service(&service) {
                Ok(status) if status.running => {
                    report.failed.push(format!("{service}: still running"));
                }
                Ok(_) if !menyala => {
                    report.skipped.push(format!("{service}: was not running"));
                }
                Ok(_) => report.started.push(service),
                Err(Error::NotRunning(_)) => {
                    report.skipped.push(format!("{service}: was not running"));
                }
                Err(err) => report.failed.push(format!("{service}: {err}")),
            }
        }
        Ok(report)
    }

    /// Komponen yang belum punya satu versi pun terpasang.
    /// Komponen yang belum bisa dipakai. Ukurannya sama dengan bagian lain
    /// aplikasi: berkas programnya ada di disk. Folder versi tanpa program
    /// termasuk belum bisa dipakai, dan `komponen_tanpa_program` menyebutnya
    /// supaya UI bisa membedakan dua keadaan itu.
    pub fn missing_components(&self) -> Vec<String> {
        ["apache", "php", "mariadb"]
            .iter()
            .filter(|id| {
                let di_disk = version::installed_versions(&self.layout, id).unwrap_or_default();
                self.versi_lengkap(&di_disk, id).is_empty()
            })
            .map(|id| id.to_string())
            .collect()
    }

    /// Komponen yang folder versinya ada di disk tetapi berkas programnya
    /// tidak ditemukan.
    pub fn komponen_tanpa_program(&self) -> Vec<String> {
        ["apache", "php", "mariadb"]
            .iter()
            .filter(|id| {
                let di_disk = version::installed_versions(&self.layout, id).unwrap_or_default();
                !di_disk.is_empty() && self.versi_lengkap(&di_disk, id).is_empty()
            })
            .map(|id| id.to_string())
            .collect()
    }

    /// Ambil versi terbaru dan checksum resmi dari manifes vendor.
    pub fn bootstrap_items(
        &self,
        fetcher: &dyn crate::download::Fetcher,
    ) -> Result<Vec<crate::bootstrap::BootstrapItem>> {
        use crate::bootstrap as bs;
        let apache_url = bs::parse_apache_index(&fetcher.fetch_text(bs::APACHE_INDEX_URL)?)?;
        let apache_file = apache_url
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let apache_sums = fetcher.fetch_text(&bs::apache_checksum_url(&apache_url))?;
        let apache_sha = bs::parse_apache_checksum(&apache_sums, &apache_file)?;
        let php = bs::parse_php_manifest(
            &fetcher.fetch_text(bs::PHP_MANIFEST_URL)?,
            bs::DEFAULT_PHP_BRANCH,
        )?;
        let maria_version = bs::DEFAULT_MARIADB_VERSION;
        let maria_file = format!("mariadb-{maria_version}-winx64.zip");
        let maria_sha = bs::parse_mariadb_sums(
            &fetcher.fetch_text(&bs::mariadb_sums_url(maria_version))?,
            &maria_file,
        )?;
        Ok(bs::items(
            apache_url,
            apache_sha,
            php,
            maria_version,
            maria_sha,
        ))
    }

    /// Pasang satu komponen hasil penyiapan, memakai checksum vendor yang sudah diambil.
    pub fn bootstrap_install(
        &mut self,
        item: &crate::bootstrap::BootstrapItem,
        fetcher: &dyn crate::download::Fetcher,
    ) -> Result<InstallReport> {
        use crate::catalog::{Component, ComponentKind};
        let kind = match item.id.as_str() {
            "apache" | "nginx" => ComponentKind::WebServer,
            "php" => ComponentKind::Php,
            "mariadb" => ComponentKind::Database,
            _ => ComponentKind::Tool,
        };
        let component = Component {
            id: item.id.clone(),
            display: item.display.clone(),
            kind,
            version: item.version.clone(),
            url: item.url.clone(),
            checksum_url: None,
            checksum: Some(item.checksum.clone()),
            install: item.install,
            strip_prefix: item.strip_prefix.clone(),
            homepage: String::new(),
        };
        let report = download::install_component(&component, &self.layout, fetcher)?;
        let entry = self
            .state
            .components
            .entry(component.id.clone())
            .or_default();
        if !entry.versions.iter().any(|v| v == &report.version) {
            entry.versions.push(report.version.clone());
        }
        version::sort_versions(&mut entry.versions);
        if entry.active.is_none() {
            entry.active = Some(report.version.clone());
        }
        self.save()?;
        let _ = self.prepare_component_config(&component.id);
        self.rebuild_specs();
        Ok(report)
    }

    /// Memasang komponen dari paket yang ikut installer, tanpa jaringan.
    ///
    /// Dipakai saat pertama jalan kalau build ini membundel arsipnya. Arsip
    /// yang tidak ada atau hash-nya tidak cocok dilaporkan apa adanya, bukan
    /// diganti unduhan diam-diam: aplikasi tetap bisa dipakai, dan pengguna
    /// bisa mencoba lagi lewat Setup biasa.
    pub fn pasang_dari_bawaan(
        &mut self,
        folder: &std::path::Path,
    ) -> crate::bundled::LaporanBawaan {
        match crate::bundled::semua() {
            Ok(manifest) => self.pasang_bawaan_menurut(&manifest, folder),
            Err(err) => crate::bundled::LaporanBawaan {
                terpasang: Vec::new(),
                tidak_ada: Vec::new(),
                gagal: vec![err.to_string()],
            },
        }
    }

    /// Memasang satu komponen dari paket bawaan, kalau arsipnya ikut installer.
    ///
    /// `None` berarti tidak ada paket bawaan untuk komponen itu, dan pemanggil
    /// lanjut ke unduhan biasa. Arsip yang ada tetapi tidak bisa dipasang
    /// dilaporkan sebagai galat, bukan diganti unduhan diam-diam: pengguna
    /// berhak tahu paket yang ikut installer ternyata rusak.
    pub fn pasang_komponen_dari_bawaan(&mut self, id: &str) -> Result<Option<String>> {
        let manifest = crate::bundled::semua()?;
        let folder = crate::bundled::folder_bawaan(&self.layout);
        self.pasang_komponen_bawaan_menurut(&manifest, &folder, id)
    }

    /// Sama seperti di atas dengan manifest dan folder yang diberikan
    /// pemanggil. Dipakai uji dengan arsip kecil.
    pub(crate) fn pasang_komponen_bawaan_menurut(
        &mut self,
        manifest: &crate::bundled::Manifest,
        folder: &std::path::Path,
        id: &str,
    ) -> Result<Option<String>> {
        let Some(entri) = manifest.komponen.iter().find(|entri| entri.id == id) else {
            return Ok(None);
        };
        if !folder.join(&entri.archive).is_file() {
            return Ok(None);
        }
        let satu = crate::bundled::Manifest {
            catatan: manifest.catatan.clone(),
            komponen: vec![entri.clone()],
        };
        let laporan = self.pasang_bawaan_menurut(&satu, folder);
        if let Some(galat) = laporan.gagal.first() {
            return Err(Error::process(format!(
                "the bundled {id} could not be installed: {galat}"
            )));
        }
        if laporan.terpasang.is_empty() {
            return Ok(None);
        }
        Ok(Some(entri.version.clone()))
    }

    /// Sama seperti `pasang_dari_bawaan`, tetapi manifest-nya diberikan
    /// pemanggil. Dipakai uji untuk memakai arsip kecil dengan checksum yang
    /// benar-benar cocok, dan supaya aturan pemasangan bisa diuji tanpa
    /// menyentuh manifest yang ditanam di aplikasi.
    pub fn pasang_bawaan_menurut(
        &mut self,
        manifest: &crate::bundled::Manifest,
        folder: &std::path::Path,
    ) -> crate::bundled::LaporanBawaan {
        let mut laporan = crate::bundled::LaporanBawaan::default();
        let fetcher = crate::bundled::BawaanFetcher { folder };
        for entri in &manifest.komponen {
            let arsip = folder.join(&entri.archive);
            if !arsip.is_file() {
                laporan
                    .tidak_ada
                    .push(format!("{} ({})", entri.display, arsip.display()));
                continue;
            }
            let component = crate::bundled::komponen(entri);
            match crate::download::install_component(&component, &self.layout, &fetcher) {
                Ok(report) => {
                    let entry = self
                        .state
                        .components
                        .entry(component.id.clone())
                        .or_default();
                    if !entry.versions.iter().any(|versi| versi == &report.version) {
                        entry.versions.push(report.version.clone());
                    }
                    crate::version::sort_versions(&mut entry.versions);
                    if entry.active.is_none() {
                        entry.active = Some(report.version.clone());
                    }
                    entry
                        .checksums
                        .insert(report.version.clone(), report.checksum.clone());
                    entry
                        .urls
                        .insert(report.version.clone(), component.url.clone());
                    let _ = self.save();
                    let _ = self.prepare_component_config(&component.id);
                    laporan
                        .terpasang
                        .push(format!("{} {}", component.display, report.version));
                }
                Err(err) => laporan.gagal.push(format!("{}: {}", entri.id, err)),
            }
        }
        let _ = self.rebuild_specs();
        laporan
    }

    pub fn components(&self) -> Vec<ComponentView> {
        let mut views: Vec<ComponentView> = Vec::new();
        for template in crate::catalog::templates() {
            let component = self.state.component(&template.id);
            let di_disk =
                version::installed_versions(&self.layout, &template.id).unwrap_or_default();
            let installed = self.versi_lengkap(&di_disk, &template.id);
            let tanpa_program: Vec<String> = di_disk
                .iter()
                .filter(|versi| !installed.iter().any(|ada| ada == *versi))
                .cloned()
                .collect();
            let active = version::resolve_active(&installed, component.active.as_deref())
                .map(|value| value.to_string());
            let repair_checksum = active
                .as_deref()
                .and_then(|versi| self.checksum_perbaikan(&template.id, versi));
            let ports = if template.id == "php" {
                installed
                    .iter()
                    .filter_map(|versi| {
                        self.state
                            .php_fpm_port(versi)
                            .map(|port| (versi.clone(), port))
                    })
                    .collect()
            } else {
                std::collections::BTreeMap::new()
            };
            views.push(ComponentView {
                id: template.id.clone(),
                display: template.display.clone(),
                installed,
                tanpa_program,
                active,
                repair_checksum,
                ports,
            });
        }
        views
    }

    /// Menyiapkan konfigurasi komponen sesudah pemasangan. Komponen yang memang
    /// tidak punya berkas konfigurasi (ngrok, mkcert, Composer, phpMyAdmin,
    /// Node.js, Python) bukan kegagalan, jadi tidak dilaporkan sebagai
    /// peringatan.
    fn siapkan_konfigurasi(&self, id: &str) -> Option<String> {
        if !matches!(id, "apache" | "nginx" | "php" | "mariadb") {
            return None;
        }
        self.prepare_component_config(id)
            .err()
            .map(|err| err.pesan_murni())
    }

    fn prepare_component_config(&self, id: &str) -> Result<PathBuf> {
        match id {
            "apache" => self.ensure_apache_conf(),
            "nginx" => self.ensure_nginx_conf(),
            "php" => self.ensure_php_ini(),
            "mariadb" => self.ensure_mysql_conf(),
            other => Err(Error::config(format!(
                "no configuration template for {other}"
            ))),
        }
    }

    /// Menulis ulang konfigurasi yang memuat port, supaya perubahan
    /// pengaturan benar-benar sampai ke berkas yang dibaca service.
    ///
    /// Berkas ini dibuat oleh Larasan, bukan disunting tangan, jadi
    /// dibuang lalu dibuat lagi dari pengaturan saat ini.
    /// B-36: kegagalan menulis konfigurasi tidak boleh senyap. Berkas lama
    /// tidak dihapus lebih dulu, karena kalau pengganti gagal ditulis kita
    /// hanya akan kehilangan konfigurasi yang tadinya masih benar.
    fn rewrite_configs(&mut self) -> Result<()> {
        // Port yang dipakai service harus sama dengan pengaturan baru. Berkas
        // yang ada diperiksa dulu; kalau port-nya masih port lama, berkas itu
        // dibuat ulang.
        let settings = self.state.settings.clone();
        let mut problems: Vec<String> = Vec::new();

        // Komponen yang belum dipasang tidak punya konfigurasi untuk ditulis;
        // itu bukan kegagalan.
        let apache_installed = self.component_exe("apache", "bin/httpd.exe").is_some();
        let apache_target = self.layout.etc().join("apache").join("httpd.conf");
        if apache_installed {
            // N-20: berkas lama tidak dihapus lebih dulu. Isi baru dibuat di
            // memori lalu ditulis atomik; kalau gagal, konfigurasi lama tetap
            // utuh dan Apache masih bisa menyala.
            if conf_needs_rewrite(
                &apache_target,
                &[
                    format!("Listen 127.0.0.1:{}", settings.http_port),
                    format!("Listen 127.0.0.1:{}", settings.https_port),
                ],
            ) {
                match self.apache_conf_contents() {
                    Ok(text) => {
                        if let Err(err) =
                            crate::paths::write_atomic(&apache_target, text.as_bytes())
                        {
                            problems.push(format!("httpd.conf: {err}"));
                        }
                    }
                    Err(err) => problems.push(format!("httpd.conf: {err}")),
                }
            }
            if let Err(err) = self.ensure_apache_conf() {
                problems.push(format!("httpd.conf: {err}"));
            } else if let Ok(text) = std::fs::read_to_string(&apache_target) {
                // N-15: penanda harus sama dengan yang ditulis vhost.rs.
                if !text.contains(&format!("Listen 127.0.0.1:{}", settings.http_port)) {
                    problems.push(format!(
                        "httpd.conf still does not listen on port {}",
                        settings.http_port
                    ));
                }
                // Port HTTPS diperiksa juga: tanpa Listen untuk port itu, blok
                // <VirtualHost *:https> tidak pernah dilayani dan situs HTTPS
                // mati diam-diam.
                if !text.contains(&format!("Listen 127.0.0.1:{}", settings.https_port)) {
                    problems.push(format!(
                        "httpd.conf still does not listen on port {}",
                        settings.https_port
                    ));
                }
            }
        }

        let nginx_installed = self.component_exe("nginx", "nginx.exe").is_some();
        let nginx_target = self.layout.etc().join("nginx").join("nginx.conf");
        if nginx_installed {
            if conf_needs_rewrite(
                &nginx_target,
                &[format!("listen 127.0.0.1:{};", settings.http_port)],
            ) {
                match self.nginx_conf_contents() {
                    Ok(text) => {
                        if let Err(err) = crate::paths::write_atomic(&nginx_target, text.as_bytes())
                        {
                            problems.push(format!("nginx.conf: {err}"));
                        }
                    }
                    Err(err) => problems.push(format!("nginx.conf: {err}")),
                }
            }
            if let Err(err) = self.ensure_nginx_conf() {
                problems.push(format!("nginx.conf: {err}"));
            }
        }

        let mysql_installed = self.component_exe("mariadb", "bin/mysqld.exe").is_some();
        let mysql_target = self.layout.etc().join("mysql").join("my.ini");
        if mysql_installed {
            // B-22: my.ini milik pengguna disunting di tempat, bukan ditulis
            // ulang. Dulu seluruh berkas dibuat ulang dari pola bawaan setiap
            // kali port berubah, sehingga max_connections, komentar, dan
            // suntingan lain pengguna hilang. Hanya direktif port di bagian
            // [mysqld] dan [client] yang diganti; baris lain tetap kata per
            // kata.
            if let Ok(isi) = std::fs::read_to_string(&mysql_target) {
                if !memakai_port(&isi, settings.mysql_port) {
                    match sesuaikan_port_mysql(&isi, settings.mysql_port) {
                        Some(baru) => {
                            if let Err(err) =
                                crate::paths::write_atomic(&mysql_target, baru.as_bytes())
                            {
                                problems.push(format!("my.ini: {err}"));
                            }
                        }
                        // Tidak ada bagian [mysqld]: berkas ini bukan my.ini
                        // yang bisa disunting dengan aman, dan menulis ulang
                        // seluruhnya berarti membuang isi pengguna.
                        None => problems.push(format!(
                            "my.ini has no [mysqld] section, so port {} could not be written; the file was left untouched",
                            settings.mysql_port
                        )),
                    }
                }
            }
            if let Err(err) = self.ensure_mysql_conf() {
                problems.push(format!("my.ini: {err}"));
            } else if let Ok(text) = std::fs::read_to_string(&mysql_target) {
                if !memakai_port(&text, settings.mysql_port) {
                    problems.push(format!(
                        "my.ini still does not use port {}",
                        settings.mysql_port
                    ));
                }
            }
        }

        // phpMyAdmin membaca port MySQL dari config.inc.php. Port bisa
        // berpindah tanpa pengguna membuka phpMyAdmin (port lama dipakai
        // program lain), jadi berkas ini ikut ditulis di sini. Tanpa itu,
        // membuka phpmyadmin.test dari bookmark mencoba port lama dan gagal
        // connect.
        if let Some(folder) = crate::phpmyadmin::terpasang(&self.layout) {
            if let Err(err) = crate::phpmyadmin::pastikan_config(&folder, settings.mysql_port) {
                problems.push(format!("phpMyAdmin config.inc.php: {err}"));
            }
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::config(format!(
                "the configuration files could not be rewritten, so the new settings were not saved: {}",
                problems.join("; ")
            )))
        }
    }

    /// t8: apakah httpd.conf yang dipakai sekarang memaksa Listen ke loopback.
    ///
    /// Dibaca dari berkasnya, bukan dari niat di kode, supaya yang dilaporkan
    /// ke pengguna adalah keadaan yang benar-benar berlaku.
    fn listen_dipaksa_loopback(&self) -> bool {
        let target = self.layout.etc().join("apache").join("httpd.conf");
        std::fs::read_to_string(&target)
            .map(|isi| isi.contains(crate::vhost::KOMENTAR_LOOPBACK))
            .unwrap_or(false)
    }

    fn ensure_apache_conf(&self) -> Result<PathBuf> {
        let dir = self.layout.etc().join("apache");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let target = dir.join("httpd.conf");
        // ServerRoot harus folder versi Apache: path relatif di httpd.conf
        // (modules/, conf/extra/, htdocs/) dihitung dari situ.
        let server_root = self
            .active_dir("apache")
            .ok_or_else(|| Error::process("Apache is not installed".to_string()))?;
        // Paket Apache yang tidak lengkap dilaporkan sebagai itu, bukan
        // diteruskan ke httpd sebagai "module could not be found" di baris
        // pertama yang memuat modul.
        if !server_root.join("bin").join("httpd.exe").exists() {
            return Err(Error::config(format!(
                "the Apache folder {} has no bin/httpd.exe, so Apache cannot start. Install Apache again or choose another version",
                server_root.display()
            )));
        }
        if !server_root.join("modules").is_dir() {
            return Err(Error::config(format!(
                "the Apache folder {} has no modules folder, so Apache would stop before it opens a port. Install Apache again",
                server_root.display()
            )));
        }
        let penanda = format!("ServerRoot \"{}\"", self.layout.config_path(&server_root));
        let conf_text = match std::fs::read_to_string(&target) {
            // Berkas yang sudah ada dipakai ulang hanya kalau ia menunjuk
            // folder Apache yang sekarang DAN setiap modul yang dimuatnya ada.
            // Tanpa pemeriksaan ini, conf dari versi Apache lama (folder yang
            // sudah dihapus) tetap dipakai: httpd berhenti dengan "Cannot load
            // modules/mod_access_compat.so ... module could not be found".
            Ok(isi)
                if isi.contains(&penanda)
                    && vhost::modul_yang_hilang(&isi, &server_root).is_empty()
                    && !modul_wajib_belum_aktif(&isi, &server_root) =>
            {
                isi
            }
            _ => {
                let source = self
                    .component_exe("apache", "conf/httpd.conf")
                    .ok_or_else(|| Error::process("Apache is not installed".to_string()))?;
                let text = std::fs::read_to_string(&source).map_err(|e| Error::io(&source, e))?;
                let patched = vhost::patch_httpd_conf(
                    &text,
                    &self.state.settings,
                    &self.layout,
                    &server_root,
                );
                crate::paths::write_atomic(&target, patched.as_bytes())?;
                patched
            }
        };
        // Conf yang dipakai ulang juga bisa disunting tangan: baris Listen di
        // dalamnya harus loopback seperti berkas include. Dulu hanya berkas
        // Include yang diperiksa, jadi "Listen 0.0.0.0:80" di httpd.conf lolos
        // dan Apache mengikat semua antarmuka.
        let conf_text = match vhost::loopback_kan_listen(&conf_text) {
            Some(baru) => {
                crate::paths::write_atomic(&target, baru.as_bytes())?;
                baru
            }
            None => conf_text,
        };
        // Berkas include yang diaktifkan pengguna (mis. conf/extra/httpd-ssl.conf)
        // membawa Listen sendiri yang mengikat semua antarmuka. Larasan adalah
        // server lokal, jadi baris itu diubah menjadi 127.0.0.1. Penelusuran
        // ini berjalan setiap kali, termasuk saat httpd.conf tidak berubah:
        // berkas include bisa disunting kapan saja di antara dua start.
        let (_, sisa_listen) = self.loopbackkan_include(&conf_text, &server_root);
        if !sisa_listen.is_empty() {
            return Err(Error::config(format!(
                "Apache would listen outside this machine, so it was not started. These Listen lines in included files still bind other interfaces and could not be rewritten: {}. Change each one to 127.0.0.1:<port>, or remove the include line that loads that file, then start again",
                sisa_listen.join("; ")
            )));
        }
        Ok(target)
    }

    /// Menelusuri semua berkas `Include`/`IncludeOptional` yang aktif, termasuk
    /// yang bersarang, dan memastikan tidak ada `Listen` yang mengikat
    /// antarmuka selain loopback.
    ///
    /// Mengembalikan berkas yang diubah dan sisa `Listen` non-loopback beserta
    /// berkas serta nomor barisnya. Sisa itu dilaporkan, bukan diabaikan:
    /// berkas yang tidak bisa ditulis (mis. hanya-baca) tidak boleh membuat
    /// Apache menyala dengan port terbuka ke jaringan.
    fn loopbackkan_include(
        &self,
        conf_text: &str,
        server_root: &std::path::Path,
    ) -> (Vec<std::path::PathBuf>, Vec<String>) {
        let mut diubah = Vec::new();
        let mut sisa = Vec::new();
        let mut dikunjungi = std::collections::HashSet::new();
        self.telusuri_include(
            conf_text,
            server_root,
            0,
            &mut dikunjungi,
            &mut diubah,
            &mut sisa,
        );
        (diubah, sisa)
    }

    fn telusuri_include(
        &self,
        conf_text: &str,
        server_root: &std::path::Path,
        kedalaman: usize,
        dikunjungi: &mut std::collections::HashSet<std::path::PathBuf>,
        diubah: &mut Vec<std::path::PathBuf>,
        sisa: &mut Vec<String>,
    ) {
        // Batas kedalaman hanya jaring pengaman; include yang saling memanggil
        // sudah ditahan oleh daftar berkas yang sudah dikunjungi.
        if kedalaman > 8 {
            return;
        }
        for baris in conf_text.lines() {
            let trimmed = baris.trim();
            let Some(argumen) = vhost::direktif(trimmed, "IncludeOptional")
                .or_else(|| vhost::direktif(trimmed, "Include"))
            else {
                continue;
            };
            let pola = argumen.trim().trim_matches('"');
            if pola.is_empty() || pola.starts_with("http://") || pola.starts_with("https://") {
                continue;
            }
            // Berkas di luar folder versi Apache bukan milik Larasan: menulis
            // ulang berkas itu berarti mengubah berkas di luar folder aplikasi
            // (dan, di Windows, mengganti ACL-nya). Ditolak dan dilaporkan,
            // bukan diperbaiki diam-diam.
            if let Some(alasan) = include_di_luar_apache(self.layout.root(), server_root, pola) {
                sisa.push(format!("Include {pola}: {alasan}"));
                continue;
            }
            for berkas in berkas_include(server_root, pola) {
                let kunci = std::fs::canonicalize(&berkas).unwrap_or_else(|_| berkas.clone());
                if !dikunjungi.insert(kunci) {
                    continue;
                }
                let Ok(isi) = std::fs::read_to_string(&berkas) else {
                    continue;
                };
                let terkini = match vhost::loopback_kan_listen(&isi) {
                    Some(baru) => {
                        if crate::paths::write_atomic(&berkas, baru.as_bytes()).is_ok() {
                            diubah.push(berkas.clone());
                            baru
                        } else {
                            isi.clone()
                        }
                    }
                    None => isi.clone(),
                };
                for (nomor, isi_baris) in vhost::listen_non_loopback(&terkini) {
                    sisa.push(format!("{}:{nomor}: {isi_baris}", berkas.display()));
                }
                // Include bersarang ditelusuri setiap kali, bukan hanya kalau
                // berkas induknya berubah: berkas induk yang sudah benar tetap
                // bisa memuat berkas anak yang baru disunting.
                self.telusuri_include(
                    &terkini,
                    server_root,
                    kedalaman + 1,
                    dikunjungi,
                    diubah,
                    sisa,
                );
            }
        }
    }

    fn ensure_nginx_conf(&self) -> Result<PathBuf> {
        let dir = self.layout.etc().join("nginx");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        // B-08: nginx.conf dan vhost meng-include berkas lain (mime.types,
        // fastcgi_params). Berkas itu harus ada di etc/nginx sebelum nginx
        // dijalankan, kalau tidak nginx menolak start saat parse konfigurasi.
        self.copy_nginx_support_files(&dir)?;

        let target = dir.join("nginx.conf");
        if target.exists() {
            return Ok(target);
        }
        let source = self
            .component_exe("nginx", "conf/nginx.conf")
            .ok_or_else(|| Error::process("Nginx is not installed".to_string()))?;
        let text = std::fs::read_to_string(&source).map_err(|e| Error::io(&source, e))?;
        let patched = vhost::patch_nginx_conf(&text, &self.state.settings, &self.layout);
        crate::paths::write_atomic(&target, patched.as_bytes())?;
        Ok(target)
    }

    /// Menyalin berkas pendukung nginx dari paket ke etc/nginx. Berkas yang
    /// sudah ada tidak ditimpa sembarangan.
    ///
    /// N-25: hash berkas sumber dicatat. Berkas tujuan ditimpa hanya kalau
    /// hash sumbernya berubah (misalnya setelah ganti versi nginx) DAN berkas
    /// tujuan belum disunting pengguna. Suntingan pengguna selalu menang.
    fn copy_nginx_support_files(&self, dir: &std::path::Path) -> Result<()> {
        let mut ledger = self.read_support_ledger();
        let mut ledger_berubah = false;
        for name in [
            "mime.types",
            "fastcgi_params",
            "fastcgi.conf",
            "scgi_params",
            "uwsgi_params",
        ] {
            let target = dir.join(name);
            let wajib = name == "mime.types" || name == "fastcgi_params";
            let Some(source) = self.component_exe("nginx", &format!("conf/{name}")) else {
                // N-26: mime.types dan fastcgi_params wajib ada; tanpa itu
                // nginx gagal start dengan pesan yang jauh dari penyebabnya.
                // Berkas tujuan yang sudah ada tetap dipakai.
                if wajib && !target.exists() {
                    return Err(Error::process(format!(
                        "the nginx package does not contain conf/{name}; reinstall the Nginx component"
                    )));
                }
                continue;
            };
            let source_sha = crate::checksum::sha256_file(&source)?;
            let target_sha = if target.exists() {
                crate::checksum::sha256_file(&target).ok()
            } else {
                None
            };
            let catatan = ledger.files.get(name).cloned();

            let salin = match (&target_sha, &catatan) {
                // Belum ada berkas tujuan: salin.
                (None, _) => true,
                (Some(target_sha), Some(catatan)) => {
                    if catatan.source_sha256 == source_sha {
                        // Sumber tidak berubah sejak salinan terakhir: apa pun
                        // yang ada di tujuan (termasuk suntingan pengguna)
                        // dibiarkan.
                        false
                    } else {
                        // Sumber berubah. Timpa hanya kalau tujuan masih persis
                        // seperti yang kita salin.
                        target_sha == &catatan.copied_sha256
                    }
                }
                (Some(target_sha), None) => {
                    // Berkas ada tetapi belum pernah dicatat. Kalau isinya sama
                    // dengan paket aktif, ini salinan bersih: catat saja. Kalau
                    // berbeda tetapi cocok dengan paket versi nginx lain yang
                    // terpasang, ini sisa versi lama yang belum pernah dicatat
                    // dan aman diperbarui. Selain itu dianggap suntingan
                    // pengguna.
                    if target_sha == &source_sha {
                        ledger.files.insert(
                            name.to_string(),
                            SupportEntry {
                                source_sha256: source_sha.clone(),
                                copied_sha256: source_sha.clone(),
                            },
                        );
                        ledger_berubah = true;
                        false
                    } else {
                        self.nginx_support_cocok_versi_lain(name, target_sha)
                    }
                }
            };

            if salin {
                std::fs::copy(&source, &target).map_err(|e| Error::io(&target, e))?;
                ledger.files.insert(
                    name.to_string(),
                    SupportEntry {
                        source_sha256: source_sha.clone(),
                        copied_sha256: source_sha,
                    },
                );
                ledger_berubah = true;
            }
        }
        if ledger_berubah {
            self.write_support_ledger(&ledger)?;
        }
        Ok(())
    }

    /// Apakah isi berkas pendukung ini sama dengan salinan paket dari versi
    /// nginx lain yang terpasang. Dipakai untuk mengenali sisa salinan versi
    /// lama, bukan suntingan pengguna.
    fn nginx_support_cocok_versi_lain(&self, name: &str, sha: &str) -> bool {
        let component = self.state.component("nginx");
        component.versions.iter().any(|versi| {
            let path = self
                .layout
                .component_version_dir("nginx", versi)
                .join("conf")
                .join(name);
            crate::checksum::sha256_file(&path)
                .map(|lain| lain == sha)
                .unwrap_or(false)
        })
    }

    fn support_ledger_path(&self) -> PathBuf {
        self.layout.data().join("nginx-support.json")
    }

    fn read_support_ledger(&self) -> SupportLedger {
        std::fs::read_to_string(self.support_ledger_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write_support_ledger(&self, ledger: &SupportLedger) -> Result<()> {
        let path = self.support_ledger_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let text = serde_json::to_string_pretty(ledger).map_err(|e| {
            Error::config(format!(
                "the nginx support ledger could not be written: {e}"
            ))
        })?;
        crate::paths::write_atomic(&path, text.as_bytes())
    }

    /// B-29: `php.ini` disimpan di `etc/php`, bukan di folder versi PHP.
    ///
    /// Kalau disimpan di folder versi, mengganti versi PHP berarti seluruh
    /// pengaturan (memory_limit, ekstensi, upload_max_filesize) hilang dan
    /// pengguna harus menyetelnya ulang tanpa penjelasan.
    pub fn php_ini_path(&self) -> PathBuf {
        self.layout.etc().join("php").join("php.ini")
    }

    fn ensure_php_ini(&self) -> Result<PathBuf> {
        let target = self.php_ini_path();
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let aktif = self.active_dir("php");
        let mut dibuat = false;
        if !target.exists() {
            let Some(dir) = aktif.as_deref() else {
                return Err(Error::process(
                    "php.ini does not exist yet and PHP is not installed, so it cannot be created"
                        .to_string(),
                ));
            };
            let template = ["php.ini-development", "php.ini-production"]
                .iter()
                .map(|nama| dir.join(nama))
                .find(|path| path.exists())
                .ok_or_else(|| {
                    Error::process(
                        "php.ini does not exist and the php.ini-development template was not found"
                            .to_string(),
                    )
                })?;
            let isi = std::fs::read(&template).map_err(|e| Error::io(&template, e))?;
            crate::paths::write_atomic(&target, &isi)?;
            dibuat = true;
        }
        // Berkas ini dipakai bersama semua versi PHP, sedangkan folder `ext`
        // berbeda per versi. Tanpa path absolut, ekstensi tidak ditemukan
        // setelah versi diganti.
        if let Some(dir) = aktif.as_deref() {
            let ext = dir.join("ext");
            if ext.is_dir() {
                let text = self.read_php_ini_text(&target)?;
                let diinginkan = format!("\"{}\"", self.layout.config_path(&ext));
                if phpini::get_directive(&text, "extension_dir").as_deref()
                    != Some(diinginkan.as_str())
                {
                    let baru = phpini::set_directive(&text, "extension_dir", &diinginkan);
                    crate::paths::write_atomic(&target, baru.as_bytes())?;
                }
            }
            if dibuat {
                for catatan in self.aktifkan_ekstensi_bawaan(&target, dir) {
                    crate::cleanup::catat(&self.layout, &catatan);
                }
            } else {
                for catatan in self.ekstensi_bawaan_sekali(&target, dir) {
                    crate::cleanup::catat(&self.layout, &catatan);
                }
            }
        }
        Ok(target)
    }

    /// Apakah DLL ekstensi ada di folder `ext` versi ini. Nama berkas di
    /// Windows tidak membedakan huruf besar-kecil, jadi isi folder dibaca dan
    /// dibandingkan tanpa membedakan huruf.
    fn dll_ekstensi_ada(ext: &Path, nama: &str) -> bool {
        let dicari = format!("php_{nama}.dll").to_ascii_lowercase();
        match std::fs::read_dir(ext) {
            Ok(isi) => isi
                .flatten()
                .any(|item| item.file_name().to_string_lossy().to_ascii_lowercase() == dicari),
            Err(_) => false,
        }
    }

    /// intl butuh DLL ICU di folder PHP. Tanpa ICU, PHP menolak start, jadi
    /// intl tidak dinyalakan sama sekali kalau DLL-nya tidak ada.
    fn icu_ada(php_dir: &Path) -> bool {
        let Ok(isi) = std::fs::read_dir(php_dir) else {
            return false;
        };
        let mut ada_icu = false;
        let mut ada_data = false;
        for item in isi.flatten() {
            let nama = item.file_name().to_string_lossy().to_ascii_lowercase();
            if !nama.ends_with(".dll") {
                continue;
            }
            if nama.starts_with("icuin") || nama.starts_with("icuuc") {
                ada_icu = true;
            }
            if nama.starts_with("icudt") {
                ada_data = true;
            }
        }
        ada_icu && ada_data
    }

    /// Menyalakan ekstensi bawaan pada php.ini. Mengembalikan catatan untuk
    /// log: ekstensi yang dilewati karena DLL-nya tidak ada, dan hasil
    /// penulisan berkas.
    fn aktifkan_ekstensi_bawaan(&self, target: &Path, php_dir: &Path) -> Vec<String> {
        let ext = php_dir.join("ext");
        let mut catatan = Vec::new();
        let Ok(mut text) = self.read_php_ini_text(target) else {
            return vec![format!(
                "{} could not be read, so the default PHP extensions were not enabled",
                target.display()
            )];
        };
        for nama in EKSTENSI_BAWAAN {
            if !Self::dll_ekstensi_ada(&ext, nama) {
                catatan.push(format!(
                    "PHP extension {nama} is not in {}, so it was left off",
                    ext.display()
                ));
                continue;
            }
            if nama == "intl" && !Self::icu_ada(php_dir) {
                catatan.push(format!(
                    "PHP extension intl was left off because the ICU DLLs are not in {}",
                    php_dir.display()
                ));
                continue;
            }
            match phpini::set_extension(&text, nama, true) {
                Ok(baru) => text = baru,
                Err(err) => catatan.push(format!("PHP extension {nama}: {err}")),
            }
        }
        // opcache sengaja MATI: cache opcode membuat perubahan berkas tidak
        // langsung terlihat di mesin pengembangan.
        if let Ok(baru) = phpini::set_extension(&text, "opcache", false) {
            text = baru;
        }
        if !text.contains(PENANDA_EKSTENSI) {
            text.push_str(PENANDA_EKSTENSI);
            text.push('\n');
        }
        match crate::paths::write_atomic(target, text.as_bytes()) {
            Ok(()) => catatan.push(format!(
                "the default PHP extensions were enabled in {}",
                target.display()
            )),
            Err(err) => catatan.push(format!("{}: {err}", target.display())),
        }
        catatan
    }

    /// php.ini yang sudah ada dari versi Larasan sebelumnya: kalau sama sekali
    /// tidak ada baris `extension=` yang aktif dan belum pernah disentuh
    /// Larasan, nyalakan bawaan sekali. Berkas yang sudah punya ekstensi aktif
    /// tidak disentuh, karena itu pilihan pengguna.
    fn ekstensi_bawaan_sekali(&self, target: &Path, php_dir: &Path) -> Vec<String> {
        let Ok(text) = self.read_php_ini_text(target) else {
            return Vec::new();
        };
        if text.contains(PENANDA_EKSTENSI) {
            return Vec::new();
        }
        let ada_aktif = text.lines().any(|baris| {
            let trimmed = baris.trim();
            !trimmed.starts_with(';')
                && (trimmed.to_ascii_lowercase().starts_with("extension=")
                    || trimmed.to_ascii_lowercase().starts_with("zend_extension="))
        });
        if ada_aktif {
            return Vec::new();
        }
        // Berkas yang tidak memuat satu pun direktif extension bukan template
        // PHP (mis. php.ini buatan pengguna yang hanya berisi dua direktif).
        // Menambahkan ekstensi di sana berarti mengubah berkas pengguna.
        if !text.to_ascii_lowercase().contains("extension") {
            return Vec::new();
        }
        let mut catatan = vec![format!(
            "{} had no PHP extension enabled, so Larasan turned on the defaults once",
            target.display()
        )];
        catatan.extend(self.aktifkan_ekstensi_bawaan(target, php_dir));
        catatan
    }

    /// Memeriksa ekstensi PHP yang benar-benar dimuat: `php -m` dijalankan
    /// dengan php.ini yang dipakai versi aktif, lalu hasilnya dibandingkan
    /// dengan daftar yang diminta aktif di php.ini. Satu baris per ekstensi,
    /// supaya pengguna bisa melihat sendiri bahwa ekstensinya hidup tanpa
    /// membuka berkas.
    pub fn periksa_ekstensi_php(&self) -> Vec<EkstensiPhp> {
        let versi = self.state.component("php").active.clone();
        let Some(versi) = versi else {
            return Vec::new();
        };
        let ini = self.php_ini_untuk(&versi);
        let diminta = phpini::list_extensions(&self.read_php_ini_text(&ini).unwrap_or_default());
        let dir = self.layout.component_version_dir("php", &versi);
        let exe = if dir.join("php.exe").is_file() {
            dir.join("php.exe")
        } else if dir.join("php-cgi.exe").is_file() {
            dir.join("php-cgi.exe")
        } else {
            return diminta
                .into_iter()
                .map(|ext| EkstensiPhp {
                    name: ext.name,
                    enabled: ext.enabled,
                    loaded: None,
                })
                .collect();
        };
        let mut command = Command::new(&exe);
        command
            .arg("-c")
            .arg(ini.parent().unwrap_or(&dir))
            .arg("-m")
            .stdin(Stdio::null());
        platform::hide_console(&mut command);
        let output = command.output().ok();
        let termuat: Vec<String> = output
            .as_ref()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(|baris| baris.trim().to_ascii_lowercase())
                    .filter(|baris| !baris.is_empty() && !baris.starts_with('['))
                    .collect()
            })
            .unwrap_or_default();
        diminta
            .into_iter()
            .map(|ext| {
                let dicari = ext.name.to_ascii_lowercase();
                let loaded = output.as_ref().map(|_| {
                    termuat
                        .iter()
                        .any(|modul| *modul == dicari || modul.ends_with(&format!(" {dicari}")))
                });
                EkstensiPhp {
                    name: ext.name,
                    enabled: ext.enabled,
                    loaded,
                }
            })
            .collect()
    }

    /// Hasil `php -m` terakhir, diisi sesudah PHP dinyalakan.
    pub fn ekstensi_php_terakhir(&self) -> &[EkstensiPhp] {
        &self.ekstensi_php
    }

    /// Membaca php.ini sebagai teks. Berkas yang bukan UTF-8 ditolak dengan
    /// pesan yang jelas: menulis ulang berkas seperti itu akan merusak isinya.
    fn read_php_ini_text(&self, path: &Path) -> Result<String> {
        let isi = std::fs::read(path).map_err(|e| Error::io(path, e))?;
        String::from_utf8(isi).map_err(|_| {
            Error::config(format!(
                "{} is not valid UTF-8, so it will not be overwritten. Convert the file to UTF-8 or edit it manually.",
                path.display()
            ))
        })
    }

    pub fn read_php_ini(&self) -> Result<String> {
        let path = self.ensure_php_ini()?;
        self.read_php_ini_text(&path)
    }

    pub fn set_php_directive(&self, key: &str, value: &str) -> Result<()> {
        phpini::validate_directive(key, value)?;
        let path = self.ensure_php_ini()?;
        let text = self.read_php_ini_text(&path)?;
        let updated = phpini::set_directive(&text, key, value);
        crate::paths::write_atomic(&path, updated.as_bytes())
    }

    pub fn php_extensions(&self) -> Result<Vec<Extension>> {
        let text = self.read_php_ini()?;
        Ok(phpini::list_extensions(&text))
    }

    pub fn set_php_extension(&self, name: &str, enabled: bool) -> Result<()> {
        let path = self.ensure_php_ini()?;
        let text = self.read_php_ini_text(&path)?;
        let updated = phpini::set_extension(&text, name, enabled)?;
        crate::paths::write_atomic(&path, updated.as_bytes())
    }

    fn ensure_mysql_conf(&self) -> Result<PathBuf> {
        let dir = self.layout.etc().join("mysql");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let target = dir.join("my.ini");
        let base = self
            .active_dir("mariadb")
            .ok_or_else(|| Error::process("MariaDB is not installed".to_string()))?;
        if target.exists() {
            // Berkas milik pengguna. Memasang versi MariaDB baru atau mengganti
            // versi aktif tidak boleh memakai basedir lama: mysqld akan gagal
            // start atau membaca folder yang salah. Karena itu hanya nilai
            // direktif `basedir` yang disesuaikan ke folder versi yang aktif;
            // komentar, urutan, dan suntingan lain tetap kata per kata.
            // Direktif yang tidak ada tidak ditambahkan, dan `datadir` tidak
            // disentuh: memindahkannya berarti memindahkan data pengguna.
            let isi = std::fs::read_to_string(&target).map_err(|e| Error::io(&target, e))?;
            let diinginkan = self.layout.config_path(&base);
            if let Some(baru) = sesuaikan_basedir(&isi, &diinginkan) {
                crate::paths::write_atomic(&target, baru.as_bytes())?;
            }
            return Ok(target);
        }
        let data = self.layout.data().join("mysql");
        std::fs::create_dir_all(&data).map_err(|e| Error::io(&data, e))?;
        let content = format!(
            "# dibuat otomatis oleh Larasan\n[mysqld]\nbasedir=\"{base}\"\ndatadir=\"{data}\"\nport={port}\nbind-address=127.0.0.1\nskip-name-resolve\n\n[client]\nport={port}\nhost=127.0.0.1\n",
            base = self.layout.config_path(&base),
            data = self.layout.config_path(&data),
            port = self.state.settings.mysql_port
        );
        crate::paths::write_atomic(&target, content.as_bytes())?;
        Ok(target)
    }

    pub fn tail_log(&self, service: &str, lines: usize) -> Result<Vec<String>> {
        // Nama service dipakai sebagai nama berkas, jadi harus cocok dengan id
        // yang dikenal. Tanpa ini, "../../Windows/win.ini" akan dibaca.
        let known = self.manager.spec(service).is_some()
            || matches!(service, "apache" | "nginx" | "php" | "mysql");
        if !known {
            return Err(Error::config(format!("unknown service: {service}")));
        }
        // Nama berkas log mengikuti cara `start` menamainya: service Procfile
        // menulis ke log situsnya (log_name), bukan ke id "situs:web" yang
        // memuat titik dua dan tidak pernah jadi nama berkas di Windows.
        let dasar = self
            .manager
            .spec(service)
            .and_then(|spec| spec.log_name.clone())
            .unwrap_or_else(|| service.to_string());
        let file_name = format!("{dasar}.log");
        if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
            return Err(Error::config(format!("unknown service: {service}")));
        }
        let path = self.layout.logs().join(file_name);
        logs::tail(&path, lines)
    }

    /// Menyusun perintah dump untuk mesin database tertentu.
    fn dump_command(&self, engine: &str, database: &str) -> Result<backup::BackupCommand> {
        match engine {
            "mysql" => {
                let root = self
                    .active_dir("mariadb")
                    .ok_or_else(|| Error::process("MariaDB is not installed".to_string()))?;
                Ok(backup::mysql_dump(
                    &self.layout,
                    &self.state.settings,
                    &root,
                    database,
                ))
            }
            "postgres" => {
                let root = self
                    .active_dir(crate::postgres::ID)
                    .ok_or_else(|| Error::process("PostgreSQL is not installed".to_string()))?;
                let port = crate::port_aktif::baca_postgres(&self.layout)
                    .utama()
                    .unwrap_or(crate::postgres::DEFAULT_PORT);
                Ok(backup::postgres_dump(&self.layout, port, &root, database))
            }
            other => Err(Error::config(format!("unknown database engine: {other}"))),
        }
    }

    /// Menandai pekerjaan database yang sedang berjalan.
    ///
    /// Satu penjaga untuk dua hal: dua dump bersamaan bisa saling menimpa
    /// berkas sementara, dan backup yang mulai di tengah restore memotret
    /// database yang setengah dipulihkan.
    fn mulai_sibuk(&mut self, kerja: &'static str) -> Result<()> {
        if let Some(lain) = self.sibuk {
            return Err(Error::config(format!(
                "a database {lain} is already running, so {kerja} was not started"
            )));
        }
        self.sibuk = Some(kerja);
        Ok(())
    }

    fn selesai_sibuk(&mut self) {
        self.sibuk = None;
    }

    /// Apakah ada pekerjaan database yang sedang berjalan.
    pub fn database_sibuk(&self) -> Option<&'static str> {
        self.sibuk
    }

    pub fn backup_now(&mut self, engine: &str, database: &str) -> Result<PathBuf> {
        self.mulai_sibuk("backup")?;
        let hasil = self.backup_now_inner(engine, database);
        self.selesai_sibuk();
        hasil
    }

    fn backup_now_inner(&mut self, engine: &str, database: &str) -> Result<PathBuf> {
        let command = self.dump_command(engine, database)?;
        let path = backup::run(&command)?;
        // Rotasi per mesin: backup MariaDB tidak boleh memangkas backup
        // PostgreSQL, dan sebaliknya. Hasilnya DICATAT, bukan dibuang:
        // kebijakan "simpan N terbaru" memang tertulis di panel, tetapi
        // pengguna tetap harus tahu berapa berkas yang hilang pada putaran itu.
        self.catat_rotasi_backup(engine);
        Ok(path)
    }

    /// Menjalankan rotasi backup untuk satu mesin dan mencatat hasilnya.
    ///
    /// Kegagalan rotasi juga dicatat: kalau manifest tidak bisa ditulis atau
    /// berkas tidak bisa dihapus, pengguna harus tahu bahwa folder backup
    /// tidak dipangkas, bukan mengira semuanya beres.
    fn catat_rotasi_backup(&mut self, engine: &str) {
        let simpan = self.state.settings.backup_keep.max(1);
        match backup::prune_mesin(&self.layout.backups(), simpan, engine) {
            Ok(dihapus) if dihapus.is_empty() => {}
            Ok(dihapus) => self.state.load_notes.push(format!(
                "{engine}: {} old backup file(s) were removed by rotation; the {simpan} newest are kept",
                dihapus.len()
            )),
            Err(err) => self.state.load_notes.push(format!(
                "{engine}: old backups were not rotated this time, so the backup folder keeps every file: {err}"
            )),
        }
    }

    /// Backup otomatis, kalau jadwalnya sudah tiba.
    ///
    /// Yang terlewat karena aplikasi tidak menyala dijalankan SEKALI saat
    /// aplikasi dibuka berikutnya, bukan dikejar satu per satu: satu backup
    /// untuk satu jeda yang hilang sudah cukup.
    ///
    /// Waktu terakhir hanya dicatat kalau berhasil, dan kegagalannya disimpan
    /// supaya panel Database bisa menyebutnya - percobaan yang gagal tidak
    /// boleh tersembunyi di balik keberhasilan lama.
    pub fn backup_otomatis(&mut self) -> Result<Option<PathBuf>> {
        let sekarang = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|durasi| durasi.as_secs())
            .unwrap_or(0);
        // Jadwal berlaku untuk SETIAP mesin yang Larasan urus, bukan hanya
        // MariaDB: dulu PostgreSQL tidak pernah ikut dan tidak ada yang
        // memberitahu pemakainya.
        let mut mesin: Vec<(String, String)> = Vec::new();
        for akses in self.database_akses() {
            if akses.engine != backup::ENGINE && akses.engine != backup::ENGINE_POSTGRES {
                continue;
            }
            if self.active_dir(crate::postgres::ID).is_none()
                && akses.engine == backup::ENGINE_POSTGRES
            {
                continue;
            }
            mesin.push((akses.engine, akses.database));
        }
        if mesin.is_empty() {
            mesin.push((
                backup::ENGINE.to_string(),
                self.database_akses()
                    .into_iter()
                    .find(|akses| akses.engine == backup::ENGINE)
                    .map(|akses| akses.database)
                    .unwrap_or_else(|| "larasan".to_string()),
            ));
        }

        let mut terakhir_sukses: Option<PathBuf> = None;
        let mut galat_pertama: Option<Error> = None;
        for (engine, database) in mesin {
            let coba_terakhir = self.state.backup_coba_per_mesin.get(&engine).copied();
            if !backup::perlu_otomatis(
                sekarang,
                coba_terakhir,
                self.state.settings.backup_interval_hours,
            ) {
                continue;
            }
            if self.sibuk.is_some() {
                // Restore atau backup lain sedang berjalan: lewati putaran ini,
                // jangan antre di belakangnya.
                continue;
            }
            let hasil = self.backup_now(&engine, &database);
            // Waktu percobaan dicatat untuk berhasil maupun gagal: percobaan
            // yang gagal tidak boleh diulang setiap putaran, dan jadwal
            // berikutnya dihitung dari percobaan terakhir - satu kali, lalu
            // maju. Dicatat PER MESIN, jadi kegagalan PostgreSQL tidak
            // menunda jadwal MariaDB.
            self.state
                .backup_coba_per_mesin
                .insert(engine.clone(), sekarang);
            match hasil {
                Ok(path) => {
                    self.state
                        .backup_terakhir_per_mesin
                        .insert(engine.clone(), sekarang);
                    self.state.backup_gagal_per_mesin.remove(&engine);
                    terakhir_sukses = Some(path);
                }
                Err(err) => {
                    // Satu mesin gagal tidak menghentikan mesin lain: putaran
                    // tetap lanjut, dan galatnya disimpan per mesin.
                    self.state
                        .backup_gagal_per_mesin
                        .insert(engine.clone(), err.to_string());
                    if galat_pertama.is_none() {
                        galat_pertama = Some(err);
                    }
                }
            }
        }
        self.save()?;
        match (terakhir_sukses, galat_pertama) {
            (Some(path), _) => Ok(Some(path)),
            (None, Some(err)) => Err(err),
            (None, None) => Ok(None),
        }
    }

    /// Restore database dari berkas backup Larasan. Cadangan pengaman dibuat
    /// lebih dulu (tanpa prune, supaya berkas yang sedang dipulihkan tidak ikut
    /// terhapus), jadi isi lama masih bisa dipulihkan kalau restore gagal.
    /// Backup yang tercatat di manifest `data/backups`, terbaru dulu.
    ///
    /// Hanya berkas yang benar-benar ada yang dikembalikan: manifest bisa
    /// menyebut berkas yang sudah dihapus pengguna, dan tombol Restore tidak
    /// boleh menawarkan berkas yang tidak ada. Manifest yang rusak atau belum
    /// ada dibaca sebagai daftar kosong, bukan galat.
    pub fn backups(&self) -> Vec<(backup::BackupEntry, PathBuf)> {
        let dir = self.layout.backups();
        let manifest = backup::load_manifest(&dir);
        let mut hasil: Vec<(backup::BackupEntry, PathBuf)> = manifest
            .entries
            .into_iter()
            // Cadangan dari versi yang masih memakai PostgreSQL tidak
            // ditawarkan: perintah restore-nya sudah tidak ada, dan menawarkan
            // berkas yang pasti gagal bukan pilihan. Berkasnya sendiri tidak
            // disentuh.
            .filter(|entry| entry.engine == backup::ENGINE)
            .map(|entry| {
                let path = dir.join(&entry.file);
                (entry, path)
            })
            // Entri yang berkasnya sudah tidak ada tetap ditampilkan: backup
            // yang hilang diam-diam lebih membingungkan daripada backup yang
            // jelas tidak bisa dipulihkan. Ukurannya dilaporkan 0 (lihat
            // `BackupItem::byte_size`) dan restore-nya akan gagal dengan pesan
            // yang menyebut berkasnya tidak ada.
            .collect();
        hasil.sort_by_key(|(entry, _)| std::cmp::Reverse(entry.created_at));
        hasil
    }

    /// Sebab manifest cadangan tidak terbaca, kalau memang rusak.
    ///
    /// B-20: pengguna perlu tahu bahwa yang rusak hanya catatannya, bukan
    /// berkas cadangannya, dan bahwa pemulihan paksa masih tersedia.
    pub fn manifest_cadangan_rusak(&self) -> Option<String> {
        let dir = self.layout.backups();
        match backup::baca_manifest(&dir).1 {
            backup::ManifestState::Rusak(sebab) => Some(sebab),
            _ => None,
        }
    }

    /// Berkas `.sql` di folder cadangan, untuk jalur pemulihan paksa.
    pub fn cadangan_tanpa_manifest(&self) -> Vec<(String, u64)> {
        backup::berkas_tanpa_manifest(&self.layout.backups())
    }

    /// B-20: pemulihan paksa. Dipakai hanya saat manifest tidak terbaca;
    /// pengguna menyebut sendiri database tujuannya, dan `confirmed` wajib
    /// true. Cadangan pengaman sebelum menimpa tetap dijalankan seperti jalur
    /// biasa.
    pub fn restore_backup_paksa(
        &mut self,
        database: &str,
        dump: &Path,
        confirmed: bool,
    ) -> Result<backup::RestoreReport> {
        let plan = backup::plan_restore_paksa(&self.layout, database, dump, confirmed)?;
        self.mulai_sibuk("restore")?;
        let hasil = self.restore_dengan_rencana(plan, &DumpSungguhan);
        self.selesai_sibuk();
        hasil
    }

    pub fn restore_backup(
        &mut self,
        engine: &str,
        database: &str,
        dump: &Path,
        confirmed: bool,
    ) -> Result<backup::RestoreReport> {
        self.restore_backup_dengan(engine, database, dump, confirmed, &DumpSungguhan)
    }

    /// Jalur `restore_backup` dengan penjalan dump yang bisa diganti.
    ///
    /// Hanya dipakai uji: jalur produksi selalu memakai `DumpSungguhan`.
    pub(crate) fn restore_backup_dengan(
        &mut self,
        engine: &str,
        database: &str,
        dump: &Path,
        confirmed: bool,
        penjalan: &dyn PenjalanDump,
    ) -> Result<backup::RestoreReport> {
        let plan = backup::plan_restore(&self.layout, engine, database, dump, confirmed)?;
        self.mulai_sibuk("restore")?;
        let hasil = self.restore_dengan_rencana(plan, penjalan);
        self.selesai_sibuk();
        hasil
    }

    /// Sisa jalur restore sesudah rencananya sah: cadangan pengaman, lalu
    /// penimpaan. Dipakai jalur biasa dan jalur paksa (B-20).
    fn restore_dengan_rencana(
        &mut self,
        plan: backup::RestorePlan,
        penjalan: &dyn PenjalanDump,
    ) -> Result<backup::RestoreReport> {
        let engine = plan.engine.clone();
        let database = plan.database.clone();
        // Perintah restore disusun lebih dulu: kalau komponennya belum
        // terpasang, itu penyebab yang harus dilaporkan, bukan kegagalan
        // cadangan pengaman.
        let command = match plan.engine.as_str() {
            backup::ENGINE_POSTGRES => {
                let root = self
                    .active_dir(crate::postgres::ID)
                    .ok_or_else(|| Error::process("PostgreSQL is not installed".to_string()))?;
                let port = crate::port_aktif::baca_postgres(&self.layout)
                    .utama()
                    .unwrap_or(crate::postgres::DEFAULT_PORT);
                backup::postgres_restore(&self.layout, &root, port, &plan)
            }
            _ => {
                let root = self
                    .active_dir("mariadb")
                    .ok_or_else(|| Error::process("MariaDB is not installed".to_string()))?;
                backup::mysql_restore(&self.layout, &root, &self.state.settings, &plan)
            }
        };
        // Cadangan pengaman wajib berhasil. Kalau gagal, restore dibatalkan:
        // menimpa isi database yang belum terselamatkan tidak bisa dibatalkan.
        let safety = self
            .dump_command(&engine, &database)
            .and_then(|command| penjalan.jalankan(&command))
            .map_err(|err| {
                Error::process(format!(
                    "the restore was not started because the current contents of {database} could not be saved first: {err}"
                ))
            })?;
        // Ukuran dibaca dari berkasnya sendiri: klaim "isinya sudah disimpan"
        // hanya boleh dibuat untuk berkas yang benar-benar ada dan berisi.
        let safety_bytes = std::fs::metadata(&safety)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() > 0)
            .map(|meta| meta.len());
        match backup::restore(&self.layout, &plan, &command) {
            Ok(()) => Ok(backup::RestoreReport {
                database: plan.database,
                engine: plan.engine,
                dump: plan.dump,
                safety_backup: safety_bytes.map(|_| safety.clone()),
                safety_bytes,
            }),
            Err(err) => {
                let tujuan = match safety_bytes {
                    Some(bytes) => format!("{} ({bytes} bytes)", safety.display()),
                    None => format!(
                        "{} (Larasan could not confirm that file exists)",
                        safety.display()
                    ),
                };
                Err(Error::msg(format!(
                    "{err}. The previous contents were saved to {tujuan}"
                )))
            }
        }
    }

    pub fn quick_app(
        &mut self,
        kind: QuickAppKind,
        name: &str,
        checksum: Option<&str>,
        fetcher: &dyn Fetcher,
    ) -> Result<QuickAppPlan> {
        let php = self
            .component_exe("php", "php.exe")
            .unwrap_or_else(|| PathBuf::from("php"));
        let composer = self
            .component_exe("composer", "composer.phar")
            .unwrap_or_else(|| PathBuf::from("composer.phar"));
        let mut plan = quicksite::plan(kind, name, &self.layout.www(), &php, &composer)?;
        // Situs dibangun di folder sementara `www/.creating-<nama>` dan baru
        // diganti nama menjadi `www/<nama>` sesudah semua langkah selesai.
        // Kalau proses mati di tengah (Keluar, listrik, Composer yang masih
        // berjalan), yang tertinggal adalah folder .creating-* yang tidak
        // pernah terdaftar sebagai situs dan tidak pernah ditulis ke hosts atau
        // vhost: discovery melewati nama yang dimulai dengan titik.
        let dir_akhir = plan.dir.clone();
        let sementara = self.layout.www().join(format!(".creating-{name}"));
        if sementara.exists() {
            // Sisa percobaan sebelumnya: dibuang, karena pembuatan ulang dengan
            // nama yang sama adalah cara melanjutkannya.
            std::fs::remove_dir_all(&sementara).map_err(|e| Error::io(&sementara, e))?;
        }
        plan.dir = sementara.clone();
        // Berkas dan perintah di rencana masih menunjuk folder akhir; keduanya
        // dipindahkan ke folder sementara supaya tidak ada satu pun tulisan ke
        // www/<nama> sebelum seluruh langkah selesai.
        let akhir_teks = dir_akhir.to_string_lossy().to_string();
        let sementara_teks = sementara.to_string_lossy().to_string();
        plan.files = plan
            .files
            .into_iter()
            .map(|(path, isi)| {
                let relatif = path
                    .strip_prefix(&dir_akhir)
                    .map(|sisa| sisa.to_path_buf())
                    .unwrap_or_else(|_| {
                        path.file_name()
                            .map(std::path::PathBuf::from)
                            .unwrap_or_default()
                    });
                (sementara.join(relatif), isi)
            })
            .collect();
        plan.commands = plan
            .commands
            .into_iter()
            .map(|perintah| {
                perintah
                    .into_iter()
                    .map(|argumen| {
                        if argumen == akhir_teks {
                            sementara_teks.clone()
                        } else {
                            argumen
                        }
                    })
                    .collect()
            })
            .collect();
        quicksite::scaffold(&plan)?;

        // Unduhan Quick App harus benar-benar terjadi. Dulu `download` hanya
        // diisi di rencana dan tidak pernah dipakai, sehingga WordPress
        // menghasilkan folder kosong dengan pesan sukses.
        let result = (|| -> Result<()> {
            if let Some(url) = plan.download.as_deref() {
                let user_checksum = checksum
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty());
                std::fs::create_dir_all(self.layout.tmp())
                    .map_err(|err| Error::io(self.layout.tmp(), err))?;

                // Checksum wajib untuk setiap Quick App yang mengunduh
                // arsip: tanpa itu instalasi tidak bisa diverifikasi.
                let expected = user_checksum.ok_or_else(|| {
                    Error::config(
                        "this Quick App downloads an archive, so a SHA-256 checksum is required"
                            .to_string(),
                    )
                })?;
                let file_name = crate::catalog::file_name_from_url(url)?;
                let archive = self.layout.tmp().join(&file_name);
                fetcher.fetch(url, &archive)?;
                crate::checksum::verify_file(&archive, &expected).inspect_err(|_| {
                    let _ = std::fs::remove_file(&archive);
                })?;
                let extracted = download::extract_zip(&archive, &plan.dir)?;
                let _ = std::fs::remove_file(&archive);
                if extracted == 0 {
                    return Err(Error::Archive {
                        path: archive.clone(),
                        reason: "the archive was empty".to_string(),
                    });
                }
                // N-02: arsip WordPress berisi satu folder akar (`wordpress/`).
                // Tanpa dilucuti, index.php berada di www/<nama>/wordpress/,
                // akar situs kosong, dan vhost menghasilkan 403/404.
                strip_single_root(&plan.dir)?;
                let wordpress = plan
                    .download
                    .as_deref()
                    .map(|url| url.contains("wordpress"))
                    .unwrap_or(false);
                if wordpress && !plan.dir.join("index.php").is_file() {
                    return Err(Error::config(format!(
                        "the WordPress archive was extracted but index.php is not in {}. The archive layout was not understood",
                        plan.dir.display()
                    )));
                }
            }
            for command in &plan.commands {
                let mut parts = command.iter();
                let program = parts
                    .next()
                    .ok_or_else(|| Error::config("empty command".to_string()))?;
                let args: Vec<&String> = parts.collect();
                self.run_external(program, &args, &plan.dir)?;
            }
            Ok(())
        })();

        if let Err(err) = result {
            // Jangan tinggalkan folder setengah jadi.
            let _ = std::fs::remove_dir_all(&sementara);
            return Err(err);
        }

        // Selesai: baru sekarang folder sementara menjadi situs sungguhan.
        // Rename adalah penanda selesai; tidak ada cara lain untuk menganggap
        // folder .creating-* sudah jadi.
        std::fs::rename(&sementara, &dir_akhir).map_err(|e| Error::io(&dir_akhir, e))?;
        plan.dir = dir_akhir;
        // Akar dokumen dideteksi sekali saat situs jadi: Laravel disajikan dari
        // `public/`, situs biasa dari akarnya. Pengguna bisa mengubahnya di
        // panel situs kalau aplikasinya memakai pola lain.
        let akar = vhost::deteksi_akar_dokumen(&plan.dir);
        if akar.is_some() {
            self.state.set_site_document_root(name, akar);
            self.state.save(&self.layout.state_file())?;
        }
        self.sync_sites()?;
        Ok(plan)
    }

    pub fn run_external(&self, program: &str, args: &[&String], cwd: &Path) -> Result<String> {
        let mut command = Command::new(program);
        command
            .args(args.iter().map(|arg| arg.as_str()))
            .current_dir(cwd)
            .stdin(Stdio::null());
        platform::hide_console(&mut command);
        let output = command
            .output()
            .map_err(|e| Error::process(format!("{program} could not be started: {e}")))?;
        if !output.status.success() {
            return Err(Error::process(format!(
                "{program} exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub fn make_cert(&mut self, name: &str) -> Result<()> {
        // N-11: katalog mengunduh mkcert dengan nama aslinya
        // (mkcert-v1.4.4-windows-amd64.exe), jadi berkas dicari dengan pola,
        // bukan nama tetap mkcert.exe.
        let mkcert = self
            .mkcert_exe()
            .ok_or_else(|| Error::process("mkcert is not installed".to_string()))?;
        let plan = ssl::plan(&self.layout, &mkcert, &self.state.settings.tld, name)?;
        for command in &plan.commands {
            let mut parts = command.iter();
            let program = parts
                .next()
                .ok_or_else(|| Error::config("empty command".to_string()))?;
            let args: Vec<&String> = parts.collect();
            self.run_external(program, &args, self.layout.root())?;
        }
        // Kunci privat hasil mkcert hanya boleh dibaca pemilik. Tanpa ini
        // mkcert menulisnya dengan izin bawaan sistem.
        ssl::amankan_berkas(&plan)?;
        // Penanda bahwa CA lokal di mesin ini dipasang Larasan sendiri. Hanya
        // CA berpenanda ini yang boleh dicabut saat pencopotan; CA milik
        // mkcert pengguna tidak pernah disentuh. `-install` sudah berhasil di
        // atas, jadi catatan ini benar walaupun sertifikat situsnya gagal
        // dibuat kemudian.
        if let Some(caroot) = crate::copot::caroot_bawaan() {
            self.state.mkcert_ca = Some(crate::state::PenandaCa {
                caroot,
                dipasang_pada: crate::state::timestamp_utc_iso(),
            });
        }
        self.state.set_site_tls(name, true);
        self.save()?;
        self.sync_sites()?;
        Ok(())
    }

    /// Menyalakan tunnel untuk satu situs.
    ///
    /// Satu tunnel hanya menunjuk satu port, dan port itu melayani semua situs.
    /// Tanpa host header, tautan publiknya membuka situs pertama - tautan yang
    /// membuka situs yang salah lebih buruk daripada tidak ada tautan, karena
    /// pengguna mengirimkannya ke orang lain. Karena itu host header situs ini
    /// yang dikirim ngrok.
    ///
    /// Kalau tunnel lain sedang menyala untuk situs lain, tunnel itu diganti,
    /// dan laporannya menyebut kedua nama. Tidak ada pertukaran senyap.
    /// Situs yang digantikan tunnel baru, kalau ada.
    ///
    /// Satu tunnel hanya menunjuk satu situs, jadi menyalakan tunnel untuk
    /// situs lain menggantikan yang lama. Keputusan ini dipisahkan dari
    /// prosesnya supaya bisa diuji tanpa menjalankan ngrok sama sekali: di
    /// sinilah satu-satunya tempat pertukaran tunnel bisa salah, dan kesalahan
    /// di sini berarti dua tautan publik hidup tanpa ada yang menjelaskannya.
    fn situs_yang_digantikan(sebelumnya: Option<&str>, baru: &str) -> Option<String> {
        match sebelumnya {
            Some(lama) if lama != baru => Some(lama.to_string()),
            _ => None,
        }
    }

    pub fn ngrok_start_situs(&mut self, situs: &str) -> Result<NgrokTunnel> {
        let situs = vhost::validate_name(situs)?;
        if !self.layout.www().join(&situs).is_dir() {
            return Err(Error::config(format!(
                "site '{situs}' does not exist, so there is nothing to expose"
            )));
        }
        let host = format!("{}.{}", situs, self.state.settings.tld);
        let digantikan = Self::situs_yang_digantikan(self.state.ngrok_situs.as_deref(), &situs);
        if digantikan.is_some() {
            // Tunnel lama dihentikan lebih dulu: ngrok hanya satu proses, dan
            // membiarkannya menyala membuat dua tautan publik hidup untuk dua
            // situs tanpa ada yang menjelaskannya.
            self.manager.stop("ngrok").ok();
        }

        let exe = self
            .component_exe("ngrok", platform::exe_name("ngrok").as_str())
            .ok_or_else(|| Error::process("ngrok is not installed".to_string()))?;
        let command = ngrok::command_dengan_host(
            &self.layout,
            &exe,
            self.state.settings.http_port,
            None,
            Some(&host),
        )?;
        let mut spec = ServiceSpec::new(
            "ngrok",
            "ngrok tunnel",
            &command.program,
            self.layout.root(),
        );
        for arg in &command.args {
            spec = spec.arg(arg.clone());
        }
        for (key, value) in &command.env {
            spec = spec.env(key.clone(), value.clone());
        }
        self.manager.register(spec);
        self.manager.start("ngrok")?;

        self.state.ngrok_situs = Some(situs.clone());
        self.save()?;

        let log_path = self.layout.logs().join("ngrok.log");
        // Keluaran ngrok ditulis apa adanya ke log. Kalau ngrok menggemakan
        // token saat menolaknya, token itu tidak boleh tertinggal di berkas
        // yang bisa dibaca pengguna.
        self.sensor_token_di_log(&log_path);
        Ok(NgrokTunnel {
            site: situs,
            host,
            replaced: digantikan,
            log_path: log_path.to_string_lossy().to_string(),
        })
    }

    /// Mengganti token di log ngrok dengan penanda, kalau ada.
    fn sensor_token_di_log(&self, path: &std::path::Path) {
        let Ok(isi) = std::fs::read_to_string(path) else {
            return;
        };
        let bersih = ngrok::sensor_token(&self.layout, &isi);
        if bersih != isi {
            let _ = std::fs::write(path, bersih);
        }
    }

    pub fn ngrok_start(&mut self, domain: Option<&str>) -> Result<String> {
        let exe = self
            .component_exe("ngrok", platform::exe_name("ngrok").as_str())
            .ok_or_else(|| Error::process("ngrok is not installed".to_string()))?;
        let command = ngrok::command(&self.layout, &exe, self.state.settings.http_port, domain)?;
        let mut spec = ServiceSpec::new(
            "ngrok",
            "ngrok tunnel",
            &command.program,
            self.layout.root(),
        );
        for arg in &command.args {
            spec = spec.arg(arg.clone());
        }
        for (key, value) in &command.env {
            spec = spec.env(key.clone(), value.clone());
        }
        self.manager.register(spec);
        self.manager.start("ngrok")?;
        Ok(self
            .layout
            .logs()
            .join("ngrok.log")
            .to_string_lossy()
            .to_string())
    }

    pub fn ngrok_stop(&mut self) -> Result<()> {
        self.manager.stop("ngrok").map(|_| ())?;
        // Tanpa ini, UI akan terus menyebut situs lama sebagai yang diekspos
        // padahal tunnelnya sudah mati.
        if self.state.ngrok_situs.take().is_some() {
            self.save()?;
        }
        Ok(())
    }

    /// Situs yang sedang diekspos ngrok, kalau tunnel menyala.
    pub fn ngrok_situs(&self) -> Option<String> {
        self.state.ngrok_situs.clone()
    }

    pub fn ngrok_public_url(&self) -> Result<Option<String>> {
        let path = self.layout.logs().join("ngrok.log");
        let lines = logs::tail(&path, 200)?;
        for line in lines.iter().rev() {
            if let Some(url) = ngrok::parse_public_url(line) {
                return Ok(Some(url));
            }
        }
        // Log tidak selalu memuat URL (format log berubah antar versi), jadi
        // API lokal ngrok dipakai sebagai cadangan.
        match ngrok::public_url_from_api(ngrok::API_ADDR) {
            Ok(found) => Ok(found),
            Err(_) => Ok(None),
        }
    }

    pub fn set_ngrok_token(&mut self, token: &str) -> Result<()> {
        ngrok::save_token(&self.layout, token)?;
        Ok(())
    }

    /// Status proses saja, tanpa menyusun ulang spec, tanpa memeriksa hak
    /// Administrator. Dipakai penyegaran ringan tiap beberapa detik.
    pub fn service_statuses(&mut self) -> Vec<crate::process::ServiceStatus> {
        let mut statuses = self.manager.statuses();
        self.isi_port_aktif(&mut statuses);
        self.isi_terpasang(&mut statuses);
        statuses
    }

    /// Apakah layanan ini punya program yang bisa dinyalakan.
    ///
    /// Dihitung dari disk, bukan dari teks `detail`: teks itu bebas berubah
    /// ("ngrok is not installed (path is missing)") dan tidak boleh dipakai
    /// sebagai penanda keadaan. Layanan yang tidak dikenal (Procfile) dianggap
    /// terpasang karena tidak ada folder komponen yang bisa diperiksa.
    fn layanan_terpasang(&self, id: &str) -> bool {
        let (komponen, program) = match id {
            "apache" => ("apache", "bin/httpd.exe"),
            "nginx" => ("nginx", "nginx.exe"),
            "mysql" => ("mariadb", "bin/mysqld.exe"),
            "ngrok" => ("ngrok", "ngrok.exe"),
            id if id == crate::postgres::ID => {
                let Some(base) = self.active_dir(crate::postgres::ID) else {
                    return false;
                };
                return crate::postgres::exe_server(&base).is_file();
            }
            id if id == "php" || id.starts_with("php-") => ("php", "php-cgi.exe"),
            _ => return true,
        };
        self.component_exe(komponen, program).is_some()
    }

    /// Nama tampilan layanan yang selalu punya baris walau programnya tidak ada.
    fn nama_layanan(id: &str) -> &'static str {
        match id {
            "apache" => "Apache",
            "nginx" => "Nginx",
            "ngrok" => "ngrok",
            _ => "Service",
        }
    }

    /// Mengisi keadaan terpasang, lalu menambahkan baris untuk layanan yang
    /// harus tetap terlihat walau programnya belum ada: web server yang sedang
    /// dipilih dan ngrok.
    ///
    /// Tanpa baris, layanan yang belum terpasang tidak terlihat sama sekali dan
    /// pengguna tidak punya jalan untuk tahu apa yang kurang. Baris itu membawa
    /// `installed: false` beserta kalimat apa yang harus dipasang, dan UI
    /// menampilkan tombol pemasangan - bukan sakelar yang pasti gagal.
    fn isi_terpasang(&self, services: &mut Vec<crate::process::ServiceStatus>) {
        for status in services.iter_mut() {
            status.installed = self.layanan_terpasang(&status.id);
        }
        let web = if self.state.settings.web_server == "nginx" {
            "nginx"
        } else {
            "apache"
        };
        for id in [web, "ngrok"] {
            if services.iter().any(|status| status.id == id) {
                continue;
            }
            let display = Self::nama_layanan(id).to_string();
            let terpasang = self.layanan_terpasang(id);
            // Dua sebab berbeda, dua kalimat berbeda: programnya tidak ada,
            // atau programnya ada tetapi belum ada yang bisa dinyalakannya
            // (ngrok tanpa token tidak pernah dibuatkan spec).
            let detail = if terpasang {
                if id == "ngrok" {
                    "ngrok has no token yet, so the tunnel cannot start. Save one with Set token."
                        .to_string()
                } else {
                    format!("{display} is installed, but no service could be prepared for it")
                }
            } else {
                let ekor = if id == "ngrok" {
                    ", so the tunnel cannot start yet"
                } else {
                    ", so the web server cannot start yet"
                };
                self.catatan_komponen_mati(id, &display, ekor)
            };
            services.push(crate::process::ServiceStatus {
                id: id.to_string(),
                display: display.clone(),
                running: false,
                pid: None,
                ports: Vec::new(),
                uptime_secs: None,
                detail,
                installed: terpasang,
                port_aktif: None,
            });
        }
    }

    /// Mengisi port yang benar-benar dipakai tiap service.
    ///
    /// Sumbernya konfigurasi yang dibaca service itu, bukan nilai pengaturan:
    /// httpd.conf atau nginx.conf untuk web server, my.ini untuk MariaDB, dan
    /// argumen `-b` untuk PHP FastCGI karena php.ini tidak memuat port. Service
    /// tanpa berkas konfigurasi (ngrok, Procfile) dibiarkan `None`. Kegagalan
    /// membaca dibiarkan kosong beserta sebabnya, tidak diganti angka
    /// pengaturan.
    fn isi_port_aktif(&self, services: &mut [crate::process::ServiceStatus]) {
        for status in services.iter_mut() {
            status.port_aktif = match status.id.as_str() {
                "apache" | "nginx" => Some(crate::port_aktif::baca_http(&self.layout, &status.id)),
                "mysql" => Some(crate::port_aktif::baca_mysql(&self.layout)),
                // PostgreSQL membaca postgresql.conf lewat pembacanya sendiri,
                // tetapi melaporkan tipe yang sama (port_aktif::PortTerbaca)
                // supaya UI tidak punya dua cara membaca keadaan yang sama.
                id if id == crate::postgres::ID => {
                    Some(crate::port_aktif::baca_postgres(&self.layout))
                }
                id if id == "php" || id.starts_with("php-") => self
                    .manager
                    .spec(id)
                    .map(|spec| crate::port_aktif::baca_fastcgi_argumen(&spec.args, &spec.program)),
                _ => None,
            };
        }
    }

    /// Satu situs seperti yang dilihat UI, termasuk port yang benar-benar
    /// didengarkan vhost-nya.
    ///
    /// Alamat situs memakai port dari berkas vhost kalau port itu terbaca:
    /// tautan yang menunjuk port pengaturan akan mati kalau berkasnya berbeda.
    fn view_situs(&self, site: &vhost::Site) -> SiteView {
        let settings = &self.state.settings;
        let mut view = SiteView::from_site(site, settings);
        let port = crate::port_aktif::baca_situs(&self.layout, &settings.web_server, &site.name);
        if let Some(aktif) = port_situs_terpakai(&port, view.tls) {
            view.url = vhost::site_url_with_port(&site.name, &settings.tld, view.tls, aktif);
        }
        view.port_php = if site.php {
            Some(crate::port_aktif::baca_situs_php(
                &self.layout,
                &settings.web_server,
                &site.name,
            ))
        } else {
            None
        };
        view.port = Some(port);
        view.php_masalah = self.php_masalah_situs(site);
        view.tls_masalah = self.tls_masalah_situs(site);
        view
    }

    /// B-23: satu kalimat tentang blok hosts Larasan yang penutupnya hilang.
    ///
    /// Berkasnya tidak disentuh di sini: pembersihan hanya terjadi lewat
    /// tindakan eksplisit pengguna (Sync sites), dan itulah yang disebut di
    /// kalimat ini.
    fn catatan_hosts_tanpa_penutup(&self) -> Vec<String> {
        let path = &self.hosts_path;
        let isi = match std::fs::read_to_string(path) {
            Ok(isi) => isi,
            Err(_) => return Vec::new(),
        };
        let identitas = crate::hosts::identitas(&self.layout.data());
        let sisa = crate::hosts::sisa_tanpa_penutup(&isi, &identitas);
        if sisa.is_empty() {
            return Vec::new();
        }
        let daftar = sisa.join(", ");
        vec![format!(
            "the hosts file has {} line(s) left from an earlier Larasan block that has no closing marker: {daftar}. Larasan left the file untouched. Press Sync sites to rewrite the block.",
            sisa.len()
        )]
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let mut notes = self.rebuild_specs();
        // Catatan saat memuat berkas ikut tampil di banner: cadangan yang
        // dipakai karena state.json rusak, atau TLD yang dijatuhkan ke "test".
        // Catatan TETAP terlihat, bukan sekali-baca: kebanyakan catatan ini
        // keadaan yang masih berlaku (folder bernama tidak sah, backup yang
        // tidak dipangkas, sandi yang tidak cocok), dan keadaan seperti itu
        // harus tetap tampil sampai pemakainya memperbaiki. Supaya panel tidak
        // membengkak: baris yang sama persis dibuang, dan hanya yang terbaru
        // yang ditampilkan.
        let mut unik: Vec<String> = Vec::new();
        for baris in self.state.load_notes.iter() {
            if !unik.contains(baris) {
                unik.push(baris.clone());
            }
        }
        notes.extend(unik);
        // Batas berlaku untuk SELURUH catatan yang ditampilkan, termasuk yang
        // lahir dari pemeriksaan saat itu: yang tertua terdorong keluar.
        if notes.len() > BATAS_CATATAN {
            notes.drain(..notes.len() - BATAS_CATATAN);
        }
        // State juga tidak boleh tumbuh tanpa batas dalam sesi panjang.
        if self.state.load_notes.len() > BATAS_CATATAN {
            let sisa = self.state.load_notes.len() - BATAS_CATATAN;
            self.state.load_notes.drain(..sisa);
        }
        // B-23: blok Larasan lama yang penutupnya tidak ada dibiarkan apa
        // adanya, tetapi pengguna diberi tahu baris mana yang tertinggal dan
        // tindakan mana yang memperbaikinya.
        notes.extend(self.catatan_hosts_tanpa_penutup());
        let sites = self.sites().unwrap_or_default();
        let mut services = self.manager.statuses();
        self.isi_port_aktif(&mut services);
        Snapshot {
            root: self.layout.root().to_path_buf(),
            services,
            sites,
            components: self.components(),
            settings: self.state.settings.clone(),
            elevated: self.elevated,
            hosts_path: self.hosts_path.clone(),
            notes,
            databases: self.database_akses(),
            backup_terakhir_detik: self
                .state
                .backup_terakhir_per_mesin
                .get(backup::ENGINE)
                .copied()
                .or(self.state.backup_terakhir_detik),
            backup_gagal_terakhir: self
                .state
                .backup_gagal_per_mesin
                .get(backup::ENGINE)
                .cloned()
                .or_else(|| self.state.backup_gagal_terakhir.clone()),
            backup_terakhir_per_mesin: self.state.backup_terakhir_per_mesin.clone(),
            backup_gagal_per_mesin: self.state.backup_gagal_per_mesin.clone(),
            www_path: self.layout.www(),
            peringatan_lokasi: self.peringatan_lokasi(),
            migrasi_gagal: self.migrasi_gagal.clone(),
            peringatan_onedrive: self.peringatan_onedrive(),
            hosts_hanya_baca: crate::hosts::hanya_baca(&self.hosts_path),
            folder_data_lama: Some(self.layout.root().join("data")),
            folder_data_baru: self.layout.home().map(|home| home.join("data")),
        }
    }

    /// Koneksi database yang dikenal panel: MariaDB selalu, PostgreSQL kalau
    /// terpasang.
    fn database_akses(&self) -> Vec<dbinit::Access> {
        let mut daftar = vec![dbinit::access(&self.layout, self.state.settings.mysql_port)];
        if self.active_dir(crate::postgres::ID).is_some() {
            let port = crate::port_aktif::baca_postgres(&self.layout)
                .utama()
                .unwrap_or(crate::postgres::DEFAULT_PORT);
            daftar.push(crate::postgres::akses(&self.layout, port));
        }
        daftar
    }

    /// Apakah folder proyek masih di folder pemasangan padahal tujuannya sudah
    /// ada. Menghasilkan pesan yang sama kuatnya dengan kegagalan data, karena
    /// akibatnya sama: situs pengguna hilang kalau Larasan dicopot.
    fn proyek_tertinggal(&self, catatan: &[String]) -> Option<String> {
        // Hanya berlaku kalau folder proyek yang dipakai bukan folder lama itu
        // sendiri: pada mode portabel keduanya sama, dan tidak ada yang perlu
        // dipindah.
        let lama = self.layout.root().join("www");
        if self.layout.www() == lama {
            return None;
        }
        // P1-2: hanya berkas atau folder yang benar-benar berisi yang dihitung.
        // Folder kosong sisa penggabungan tidak boleh memicu layar kegagalan.
        let berisi = std::fs::read_dir(&lama)
            .map(|isi| {
                isi.flatten()
                    .any(|item| !crate::paths::folder_kosong(&item.path()))
            })
            .unwrap_or(false);
        if !berisi {
            return None;
        }
        // Jalan keluar "Keep using the old folder for now" menulis penanda di
        // folder DATA lama, sedangkan layar ini soal folder SITUS. Keduanya
        // diperiksa supaya pilihan pengguna benar-benar mematikan layarnya.
        if lama.join("dipakai-sementara").is_file()
            || self.layout.data().join("dipakai-sementara").is_file()
        {
            return None;
        }
        let sebab = catatan
            .iter()
            .filter(|baris| baris.contains("projects") && baris.contains("left in"))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let sebab = if sebab.is_empty() {
            "the sites folder is still in the program folder and could not be moved".to_string()
        } else {
            sebab
        };
        Some(format!(
            "Larasan could not move your sites folder to {}. It is still in {}, so every site in it will be lost if Larasan is uninstalled. Cause: {sebab}",
            self.layout.www().display(),
            lama.display()
        ))
    }

    /// Apakah data lama masih di folder aplikasi padahal data baru tidak ada.
    /// Kalau ya, aplikasi sedang berjalan dengan pengaturan bawaan dan
    /// pengguna harus tahu, bukan dibiarkan menebak.
    fn hitung_migrasi_gagal(&self, catatan: &[String]) -> Option<String> {
        let home = self.layout.home()?;
        // Proyek bisa tertinggal walau data dan sertifikat sudah pindah. Dulu
        // satu-satunya tanda adalah satu baris banner, dan pengguna membacanya
        // sebagai hal sepele padahal uninstaller menghapus folder pemasangan
        // beserta situs di dalamnya. Keadaannya sekarang memakai layar
        // kegagalan yang sama dengan data.
        if let Some(pesan) = self.proyek_tertinggal(catatan) {
            return Some(pesan);
        }
        let lama = self.layout.root().join("data");
        if !lama.is_dir() {
            return None;
        }
        if self.layout.state_file().is_file() {
            return None;
        }
        // Pengguna sudah memilih sadar untuk memakai pengaturan bawaan.
        if self.layout.data().join("bawaan-disetujui").is_file() {
            return None;
        }
        // Pengguna memilih memakai folder lama untuk sementara: berkasnya memang
        // masih di sana, jadi tidak ada yang hilang, dan pemindahan bisa
        // dilakukan kapan saja.
        if lama.join("dipakai-sementara").is_file() {
            return None;
        }
        let sebab = catatan
            .iter()
            .filter(|baris| baris.contains("could not be moved") || baris.contains("left in"))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let sebab = if sebab.is_empty() {
            "the old data folder is still in the program folder and could not be moved".to_string()
        } else {
            sebab
        };
        Some(format!(
            "Larasan could not move your old data to {}. It is still in {}, so Larasan is running with default settings instead of yours. Cause: {sebab}",
            home.display(),
            lama.display()
        ))
    }

    /// Memakai folder data lama untuk sementara, tanpa memindahkan apa pun.
    /// Ditandai di folder lama itu sendiri, supaya layar tidak muncul lagi dan
    /// pemindahan tetap bisa dilakukan nanti.
    pub fn pakai_folder_lama(&mut self) -> Result<String> {
        let lama = self.layout.root().join("data");
        if !lama.is_dir() {
            return Err(Error::config(format!(
                "{} does not exist, so there is nothing to keep using",
                lama.display()
            )));
        }
        let marker = lama.join("dipakai-sementara");
        crate::paths::write_atomic(
            &marker,
            b"Larasan memakai folder data lama untuk sementara. Pemindahan bisa dilakukan kapan saja.
",
        )?;
        self.migrasi_gagal = None;
        Ok(format!(
            "Larasan keeps using {} for now. Nothing was moved, and you can move it later.",
            lama.display()
        ))
    }

    /// Mencoba migrasi sekali lagi, dipanggil dari tombol Try again.
    pub fn migrasi_ulang(&mut self) -> Vec<String> {
        let catatan = self.layout.migrasi_sekali();
        for baris in &catatan {
            crate::cleanup::catat(&self.layout, baris);
        }
        self.migrasi_gagal = self.hitung_migrasi_gagal(&catatan);
        catatan
    }

    /// Pengguna memilih sadar memakai pengaturan bawaan. Data lama tetap ada di
    /// lokasi yang disebut layar, dan pilihan ini dicatat supaya layar tidak
    /// muncul lagi setiap aplikasi dibuka.
    pub fn setujui_pengaturan_bawaan(&mut self) -> Result<()> {
        let path = self.layout.data().join("bawaan-disetujui");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
        }
        crate::paths::write_atomic(
            &path,
            b"Larasan memakai pengaturan bawaan; data lama tidak dipakai.
",
        )?;
        self.migrasi_gagal = None;
        Ok(())
    }

    /// Menulis ulang blok hosts sekarang, dipakai tombol Try again saat berkas
    /// hosts sempat dipegang salinan Larasan lain.
    pub fn tulis_hosts_ulang(&mut self) -> Result<SyncReport> {
        self.sync_sites()
    }

    /// Membuang atribut hanya-baca pada berkas hosts lalu menulis ulang blok.
    /// Hanya berjalan kalau pengguna menekan tombolnya: ini perubahan pada
    /// berkas sistem milik pengguna.
    pub fn bersihkan_hanya_baca_hosts(&mut self) -> Result<String> {
        if !self.hosts_path.is_file() {
            return Err(Error::config(format!(
                "the hosts file {} does not exist, so it has no read-only attribute to clear",
                self.hosts_path.display()
            )));
        }
        crate::hosts::bersihkan_hanya_baca(&self.hosts_path)?;
        self.sync_sites()?;
        Ok(format!(
            "The read-only attribute on {} was cleared and the hosts file was written.",
            self.hosts_path.display()
        ))
    }

    /// Ukuran data lama yang akan dipindah, supaya pengguna bisa diberi tahu
    /// berapa besar yang akan disalin sebelum memilih folder.
    pub fn ukuran_data_lama(&self) -> u64 {
        crate::paths::ukuran_folder(&self.layout.root().join("data"))
    }

    /// Menyimpan pilihan folder data. Pemindahan sebenarnya terjadi saat
    /// aplikasi dibuka berikutnya, supaya tidak ada data yang disalin sambil
    /// aplikasi masih memakainya.
    pub fn pilih_folder_data(&mut self, folder: &str) -> Result<String> {
        let path = PathBuf::from(folder.trim());
        if path.as_os_str().is_empty() {
            return Err(Error::config("the folder path is empty".to_string()));
        }
        if !path.is_absolute() {
            return Err(Error::config(format!(
                "the data folder must be an absolute path; got {}",
                path.display()
            )));
        }
        std::fs::create_dir_all(&path).map_err(|err| Error::io(&path, err))?;
        let pointer = crate::paths::penunjuk_path()
            .ok_or_else(|| Error::config("the data folder pointer has no location".to_string()))?;
        crate::paths::tulis_penunjuk(&pointer, &path, self.layout.projects())?;
        let ukuran = self.ukuran_data_lama();
        Ok(format!(
            "Larasan will move {} of data to {} the next time it starts. Close and open Larasan to finish the move.",
            format_ukuran(ukuran),
            path.display()
        ))
    }

    /// Menyimpan pilihan folder proyek.
    pub fn pilih_folder_proyek(&mut self, folder: &str) -> Result<String> {
        let path = PathBuf::from(folder.trim());
        if !path.is_absolute() {
            return Err(Error::config(format!(
                "the projects folder must be an absolute path; got {}",
                path.display()
            )));
        }
        let pointer = crate::paths::penunjuk_path()
            .ok_or_else(|| Error::config("the data folder pointer has no location".to_string()))?;
        let home = self
            .layout
            .home()
            .ok_or_else(|| Error::config("portable mode has no data folder pointer".to_string()))?
            .to_path_buf();
        crate::paths::tulis_penunjuk(&pointer, &home, Some(&path))?;
        Ok(format!(
            "Projects will be stored in {} the next time Larasan starts. Close and open Larasan to finish.",
            path.display()
        ))
    }

    /// Peringatan OneDrive: muncul terus sampai pengguna memilih tetap di
    /// Documents. Tidak memblokir apa pun dan tidak memindahkan apa pun.
    pub fn peringatan_onedrive(&self) -> Option<String> {
        if !self.layout.proyek_di_onedrive() {
            return None;
        }
        if self.layout.data().join("onedrive-disetujui").is_file() {
            return None;
        }
        Some(format!(
            "Your projects are stored in {}, inside OneDrive. Everything there is uploaded to the cloud, including .env files with database passwords. Larasan does not move anything by itself: keep Documents, or choose another folder for projects.",
            self.layout.www().display()
        ))
    }

    pub fn setujui_onedrive(&mut self) -> Result<()> {
        let path = self.layout.data().join("onedrive-disetujui");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
        }
        crate::paths::write_atomic(
            &path,
            b"Projects stay in OneDrive by the user's choice.
",
        )
    }

    pub fn migrasi_gagal(&self) -> Option<&str> {
        self.migrasi_gagal.as_deref()
    }

    /// Peringatan yang harus tampil TERUS, bukan sekali di banner: proyek yang
    /// masih berada di folder pemasangan akan hilang saat aplikasi dicopot.
    pub fn peringatan_lokasi(&self) -> Option<String> {
        if self.layout.proyek_di_folder_aplikasi() {
            return Some(format!(
                "Your projects are stored in {}, inside the Larasan program folder. Uninstalling Larasan removes the program files and leaves that folder behind, without the app that used it. Move the www folder somewhere else, for example Documents, so your projects stay usable.",
                self.layout.www().display()
            ));
        }
        None
    }

    pub fn hosts_block_preview(&self) -> Result<String> {
        let sites = self.sites()?;
        let discovery = vhost::discover_sites(&self.layout.www())?;
        let mut models = Vec::new();
        for site in discovery.sites {
            let stored = self.state.site_state(&site.name);
            let mut site = site;
            site.paused = stored.paused;
            site.tls = stored.tls;
            models.push(site);
        }
        let _ = sites;
        let entries = vhost::hosts_entries(&models, &self.state.settings);
        Ok(hosts::render_block(&entries))
    }

    /// N-05: keadaan port dikembalikan apa adanya, bukan hanya "bebas atau
    /// tidak". Port yang butuh Administrator berbeda dari port yang dipakai
    /// program lain, dan pesan yang benar butuh perbedaan itu.
    pub fn port_report(&self) -> Vec<(u16, crate::ports::PortState)> {
        let settings = &self.state.settings;
        [
            settings.http_port,
            settings.https_port,
            settings.mysql_port,
            settings.php_fastcgi_port,
        ]
        .into_iter()
        .map(|port| (port, crate::ports::state(port)))
        .collect()
    }
}

#[cfg(test)]
impl Larasan {
    /// Daftar spesifikasi proses, untuk tes yang memeriksa versi PHP mana yang
    /// dinyalakan tanpa menjalankan proses sungguhan.
    fn specs_uji(&self) -> Vec<crate::process::ServiceSpec> {
        self.manager.specs()
    }

    /// Status proses, untuk tes isolasi antar versi.
    fn statuses_uji(&mut self) -> Vec<crate::process::ServiceStatus> {
        self.manager.statuses()
    }
}

/// Hasil pemulihan dengan pengaturan bawaan.
pub struct PemulihanBawaan {
    pub engine: Larasan,
    /// Berkas pengaturan yang dipindahkan, kalau memang ada.
    pub dikarantina: Option<std::path::PathBuf>,
    /// Catatan untuk pengguna tentang apa yang terjadi pada berkasnya.
    pub catatan: Vec<String>,
}

/// Kegagalan pemulihan, beserta berkas yang sudah dipindahkan kalau
/// pemindahan terjadi sebelum kegagalan.
pub struct GagalPemulihan {
    pub galat: Error,
    pub dikarantina: Option<std::path::PathBuf>,
}

/// Membuka Larasan dengan pengaturan bawaan, dan memindahkan berkas pengaturan
/// hanya setelah terbukti engine tidak bisa dibuka.
///
/// Dulu berkasnya dipindah lebih dulu, baru engine dibuka. Pengguna yang
/// masalahnya bukan berkas pengaturan - izin folder data, misalnya - kehilangan
/// pengaturannya tanpa sebab. Sekarang percobaan pertama memakai berkas apa
/// adanya: kalau ternyata bisa dibuka, tidak ada yang dipindah dan pengguna
/// kembali ke pengaturannya sendiri.
pub fn buka_dengan_pengaturan_bawaan(
    layout: Layout,
) -> std::result::Result<PemulihanBawaan, GagalPemulihan> {
    if let Ok(engine) = Larasan::open(layout.clone()) {
        return Ok(PemulihanBawaan {
            engine,
            dikarantina: None,
            catatan: vec![
                "Larasan opened with the settings that were already there, so the settings file was left where it is"
                    .to_string(),
            ],
        });
    }
    let pindah =
        crate::state::State::quarantine(&layout.state_file()).map_err(|err| GagalPemulihan {
            galat: err,
            dikarantina: None,
        })?;
    let engine = Larasan::open(layout).map_err(|err| GagalPemulihan {
        galat: err,
        dikarantina: pindah.clone(),
    })?;
    Ok(PemulihanBawaan {
        engine,
        dikarantina: pindah,
        catatan: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P4: state lama yang belum menyimpan niat autostart tidak boleh dianggap
    /// mati. Saat dibuka, keadaan sebenarnya dibaca dari sistem lalu disimpan,
    /// dan niat pengguna yang sudah tercatat dipakai apa adanya.
    #[test]
    fn rekonsiliasi_autostart_mengisi_state_lama_dari_keadaan_sebenarnya() {
        let folder = tempfile::tempdir().expect("tempdir");
        let layout = crate::paths::Layout::new(folder.path());
        layout.ensure().expect("layout");
        // Berkas state versi lama: tidak memuat medan autostart_app.
        let lama = r#"{"settings":{"tld":"test","http_port":80,"https_port":443,"mysql_port":3306,"php_fastcgi_port":9000,"web_server":"apache","hosts_path":null,"backup_keep":7,"autostart_on_launch":false}}"#;
        std::fs::write(layout.state_file(), lama).expect("tulis state lama");

        let engine = Larasan::open(layout.clone()).expect("buka engine");
        let sebenarnya = crate::autostart::enabled();
        assert_eq!(
            engine.settings().autostart_app,
            Some(sebenarnya),
            "state lama harus diisi dari keadaan sebenarnya, bukan dianggap mati"
        );
        // Dan hasilnya benar-benar tersimpan, bukan hanya ada di memori.
        let tersimpan = crate::state::State::load(&layout.state_file()).expect("baca state");
        assert_eq!(tersimpan.settings.autostart_app, Some(sebenarnya));

        // State baru dengan niat tercatat: niat pengguna yang menang.
        let mut state = tersimpan;
        state.settings.autostart_app = Some(false);
        state.save(&layout.state_file()).expect("simpan state");
        let engine = Larasan::open(layout.clone()).expect("buka ulang");
        assert_eq!(engine.settings().autostart_app, Some(false));
    }

    use crate::state::State;

    fn engine_di(dir: &std::path::Path) -> Larasan {
        // Tes ini tidak menguji penjaga folder aman; ACL folder temp runner
        // bukan urusannya. Jalan keluar resmi aplikasi dipakai supaya hasilnya
        // tidak bergantung pada mesin.
        crate::testutil::loloskan_penjaga();
        let layout = Layout::new(dir);
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.join("hosts-uji"));
        state.save(&layout.state_file()).expect("simpan state");
        Larasan::open(layout).expect("buka engine")
    }

    /// Layanan yang programnya belum ada tetap punya baris, dengan
    /// `installed: false`. Tanpa baris, pengguna tidak punya jalan untuk tahu
    /// apa yang kurang: dulu nginx dan ngrok hilang sama sekali dari daftar.
    #[test]
    fn layanan_tidak_terpasang_tetap_punya_baris() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());

        let statuses = engine.service_statuses();
        let ngrok = statuses
            .iter()
            .find(|status| status.id == "ngrok")
            .expect("ngrok harus punya baris walau belum terpasang");
        assert!(
            !ngrok.installed,
            "folder kosong berarti ngrok belum terpasang"
        );
        assert!(
            ngrok.detail.contains("not installed"),
            "keterangannya menyebut apa yang kurang: {}",
            ngrok.detail
        );

        let web = engine.settings().web_server.clone();
        let baris_web = statuses
            .iter()
            .find(|status| status.id == web)
            .expect("web server yang dipilih harus punya baris");
        assert!(!baris_web.installed);
        assert_eq!(
            statuses
                .iter()
                .filter(|status| status.id == "ngrok")
                .count(),
            1,
            "baris tidak boleh dobel"
        );
    }

    /// Komponen yang programnya ada di disk dilaporkan terpasang, dan barisnya
    /// tidak diganti baris "not installed".
    #[test]
    fn layanan_terpasang_dilaporkan_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let folder = engine.layout.component_version_dir("ngrok", "3.0.0");
        std::fs::create_dir_all(&folder).expect("folder versi");
        std::fs::write(folder.join("ngrok.exe"), b"stub").expect("program");

        let statuses = engine.service_statuses();
        let ngrok = statuses
            .iter()
            .find(|status| status.id == "ngrok")
            .expect("baris ngrok");
        assert!(
            ngrok.installed,
            "program ada berarti terpasang: {} (folder {}, ada {}, versi {:?})",
            ngrok.detail,
            folder.display(),
            folder.join("ngrok.exe").exists(),
            crate::version::installed_versions(&engine.layout, "ngrok")
        );
    }

    /// Pemulihan dengan pengaturan bawaan tidak memindahkan berkas yang
    /// ternyata masih bisa dibuka.
    ///
    /// Pengguna yang masalahnya izin folder data dulu kehilangan pengaturannya
    /// karena berkasnya dipindah lebih dulu, sebelum ada yang membuktikan
    /// engine memang tidak bisa dibuka.
    #[test]
    fn buka_dengan_bawaan_tidak_memindahkan_berkas_yang_masih_terbaca() {
        crate::testutil::loloskan_penjaga();
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.path().join("hosts-uji"));
        state.settings.http_port = 8088;
        state.save(&layout.state_file()).expect("simpan state");

        let hasil = crate::engine::buka_dengan_pengaturan_bawaan(layout.clone())
            .unwrap_or_else(|gagal| panic!("harus terbuka: {}", gagal.galat));

        assert!(
            hasil.dikarantina.is_none(),
            "berkas yang masih terbaca tidak boleh dipindah: {:?}",
            hasil.dikarantina
        );
        assert_eq!(
            hasil.engine.settings().http_port,
            8088,
            "pengaturan pengguna harus tetap dipakai"
        );
        assert!(
            layout.state_file().is_file(),
            "berkas pengaturan harus tetap di tempatnya"
        );
        assert!(
            hasil
                .catatan
                .iter()
                .any(|catatan| catatan.contains("left where it is")),
            "pengguna harus diberi tahu berkasnya tidak dipindah: {:?}",
            hasil.catatan
        );
    }

    /// Berkas pengaturan yang benar-benar tidak terbaca baru dipindahkan
    /// sesudah engine terbukti tidak bisa dibuka.
    #[test]
    fn buka_dengan_bawaan_memindahkan_berkas_rusak_setelah_terbukti_gagal() {
        crate::testutil::loloskan_penjaga();
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        std::fs::write(layout.state_file(), "{ ini bukan json").expect("state rusak");

        let hasil = crate::engine::buka_dengan_pengaturan_bawaan(layout.clone())
            .unwrap_or_else(|gagal| panic!("harus terbuka dengan bawaan: {}", gagal.galat));

        let pindah = hasil
            .dikarantina
            .clone()
            .expect("berkas rusak harus dipindahkan");
        assert!(
            pindah.is_file(),
            "berkas lama tidak dihapus, hanya diganti nama"
        );
        // Berkas di tempat lama boleh ada lagi, tetapi bukan berkas rusak itu:
        // engine menulis state baru dengan pengaturan bawaan.
        let isi_baru = std::fs::read_to_string(layout.state_file()).unwrap_or_default();
        assert!(
            !isi_baru.contains("ini bukan json"),
            "berkas rusak tidak boleh tertinggal di tempatnya: {isi_baru}"
        );
        assert!(
            isi_baru.contains("\"schema_version\""),
            "state baru harus berkas state yang sah: {isi_baru}"
        );
        assert_eq!(
            hasil.engine.settings().http_port,
            80,
            "engine harus memakai pengaturan bawaan"
        );
    }

    #[test]
    fn ganti_port_dengan_apache_terpasang_menyimpan_state_dan_konfigurasi() {
        // N-15: penanda yang diperiksa harus sama dengan yang ditulis vhost.
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let version_dir = engine.layout().component_version_dir("apache", "2.4.72");
        std::fs::create_dir_all(version_dir.join("bin")).expect("bin");
        std::fs::create_dir_all(version_dir.join("conf")).expect("conf");
        // Paket Apache tanpa folder modules ditolak sebelum httpd dijalankan,
        // jadi folder versi tiruan harus punya folder itu seperti paket asli.
        std::fs::create_dir_all(version_dir.join("modules")).expect("modules");
        std::fs::write(version_dir.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            version_dir.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\n",
        )
        .expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72".to_string()];
            component.active = Some("2.4.72".to_string());
        }

        let mut settings = engine.settings();
        settings.http_port = 8080;
        settings.https_port = 8443;
        engine
            .apply_settings(settings)
            .expect("simpan pengaturan harus berhasil");

        let conf = std::fs::read_to_string(engine.layout().etc().join("apache").join("httpd.conf"))
            .expect("httpd.conf");
        assert!(
            conf.contains("Listen 127.0.0.1:8080"),
            "httpd.conf harus memuat port baru, isinya: {conf}"
        );
        let saved = crate::state::State::load(&engine.layout().state_file()).expect("state");
        assert_eq!(
            saved.settings.http_port, 8080,
            "state harus menyimpan port baru"
        );
    }

    /// Port HTTPS yang berubah sendirian harus sampai ke httpd.conf.
    ///
    /// Dulu berkas hanya ditulis ulang kalau penanda port HTTP hilang, jadi
    /// mengganti port HTTPS saja meninggalkan `Listen 127.0.0.1:443` di
    /// httpd.conf sementara vhost situs sudah menunjuk port baru. Blok
    /// `<VirtualHost *:8443>` lalu tidak pernah dilayani: semua situs HTTPS
    /// mati diam-diam sesudah pengguna mengganti port HTTPS di Preferences.
    #[test]
    fn ganti_port_https_saja_menulis_ulang_httpd_conf() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let version_dir = engine.layout().component_version_dir("apache", "2.4.72");
        std::fs::create_dir_all(version_dir.join("bin")).expect("bin");
        std::fs::create_dir_all(version_dir.join("conf")).expect("conf");
        std::fs::create_dir_all(version_dir.join("modules")).expect("modules");
        std::fs::write(version_dir.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            version_dir.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\n",
        )
        .expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72".to_string()];
            component.active = Some("2.4.72".to_string());
        }
        // Konfigurasi dengan port bawaan, seperti sesudah pemasangan.
        engine.ensure_apache_conf().expect("conf awal");

        let mut settings = engine.settings();
        settings.https_port = 8443;
        engine
            .apply_settings(settings)
            .expect("simpan pengaturan harus berhasil");

        let conf = std::fs::read_to_string(engine.layout().etc().join("apache").join("httpd.conf"))
            .expect("httpd.conf");
        assert!(
            conf.contains("Listen 127.0.0.1:8443"),
            "port HTTPS baru harus tertulis di httpd.conf, isinya: {conf}"
        );
        assert!(
            !conf.contains("Listen 127.0.0.1:443"),
            "port HTTPS lama tidak boleh tertinggal, isinya: {conf}"
        );
        assert!(
            conf.contains("Listen 127.0.0.1:80"),
            "port HTTP yang tidak berubah harus tetap, isinya: {conf}"
        );
    }

    /// Arsip zip kecil untuk uji paket bawaan: beberapa berkas di dalamnya.
    fn arsip_uji(
        folder: &std::path::Path,
        nama: &str,
        isi: &[(&str, &[u8])],
    ) -> std::path::PathBuf {
        use std::io::Write;
        let path = folder.join(nama);
        let berkas = std::fs::File::create(&path).expect("berkas zip");
        let mut zip = zip::ZipWriter::new(berkas);
        let opsi: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (nama_berkas, isi_berkas) in isi {
            zip.start_file(*nama_berkas, opsi).expect("entri zip");
            zip.write_all(isi_berkas).expect("tulis entri");
        }
        zip.finish().expect("selesai zip");
        path
    }

    /// Manifest komponen bawaan dari daftar (id, versi, nama arsip, sha256).
    ///
    /// Sejak PostgreSQL ikut dibundel, manifest bawaan wajib memuat empat
    /// komponen (apache, php, mariadb, postgres); manifest uji di bawah juga
    /// empat supaya aturan itu benar-benar diuji, bukan dilewati.
    fn manifest_uji(entri: &[(&str, &str, &str, &str)]) -> crate::bundled::Manifest {
        let komponen: Vec<String> = entri
            .iter()
            .map(|(id, versi, arsip, sha)| {
                format!(
                    r#"{{"id":"{id}","display":"{id}","vendor":"uji","version":"{versi}","archive":"{arsip}","url":"https://contoh.invalid/{arsip}","sha256":"{sha}","downloaded_at":"2026-12-19","strip_prefix":null,"license":"uji","license_file":"uji.txt","source_url":"https://contoh.invalid/"}}"#
                )
            })
            .collect();
        crate::bundled::muat(&format!(r#"{{"komponen":[{}]}}"#, komponen.join(",")))
            .expect("manifest uji")
    }

    /// Empat arsip uji beserta hash-nya, seperti paket yang ikut installer.
    fn arsip_bawaan(vendor: &std::path::Path) -> Vec<(&'static str, &'static str, String, String)> {
        let apache = arsip_uji(
            vendor,
            "httpd-2.4.72-261209-Win64-VS18.zip",
            &[("bin/httpd.exe", b"stub httpd")],
        );
        let php = arsip_uji(
            vendor,
            "php-8.4.29-nts-Win32-vs17-x64.zip",
            &[
                ("php-cgi.exe", b"stub php-cgi"),
                ("php.ini-development", b"ini"),
            ],
        );
        let mariadb = arsip_uji(
            vendor,
            "mariadb-11.4.9-winx64.zip",
            &[("bin/mysqld.exe", b"stub mysqld")],
        );
        let postgres = arsip_uji(
            vendor,
            "postgresql-17.7-1-windows-x64-binaries.zip",
            &[
                ("pgsql/bin/postgres.exe", b"stub postgres"),
                ("pgsql/bin/initdb.exe", b"stub initdb"),
            ],
        );
        [
            ("apache", "2.4.72-261209", apache),
            ("php", "8.4.29", php),
            ("mariadb", "11.4.9", mariadb),
            ("postgres", "17.7", postgres),
        ]
        .iter()
        .map(|(id, versi, path)| {
            let nama = path
                .file_name()
                .expect("nama")
                .to_string_lossy()
                .to_string();
            let sha = crate::checksum::sha256_file(path).expect("hash");
            (*id, *versi, nama, sha)
        })
        .collect()
    }

    /// Paket bawaan dipasang dari berkas lokal dan didaftarkan di state, tanpa
    /// menyentuh jaringan.
    #[test]
    fn paket_bawaan_dipasang_dari_berkas_lokal_dan_didaftarkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vendor = dir.path().join("vendor");
        std::fs::create_dir_all(&vendor).expect("folder vendor");
        let arsip = arsip_bawaan(&vendor);
        let daftar: Vec<(&str, &str, &str, &str)> = arsip
            .iter()
            .map(|(id, versi, nama, sha)| (*id, *versi, nama.as_str(), sha.as_str()))
            .collect();
        let manifest = manifest_uji(&daftar);

        let laporan = engine.pasang_bawaan_menurut(&manifest, &vendor);
        assert_eq!(
            laporan.terpasang.len(),
            4,
            "keempat komponen (apache, php, mariadb, postgres) harus terpasang: {laporan:?}"
        );
        assert!(laporan.gagal.is_empty(), "galat: {:?}", laporan.gagal);
        assert!(laporan.tidak_ada.is_empty(), "{:?}", laporan.tidak_ada);
        let program = engine
            .layout()
            .component_version_dir("php", "8.4.29")
            .join("php-cgi.exe");
        assert!(program.is_file(), "php-cgi.exe harus terpasang");
        let tersimpan = crate::state::State::load(&engine.layout().state_file()).expect("state");
        let php = tersimpan.components.get("php").expect("komponen php");
        assert_eq!(php.versions, vec!["8.4.29".to_string()]);
        assert_eq!(php.active.as_deref(), Some("8.4.29"));
        let sha_php = arsip
            .iter()
            .find(|(id, _, _, _)| *id == "php")
            .map(|(_, _, _, sha)| sha.clone())
            .expect("sha php");
        assert_eq!(
            php.checksums.get("8.4.29").map(String::as_str),
            Some(sha_php.as_str()),
            "checksum arsip harus tercatat di state"
        );
    }

    /// Setup memasang komponen dari paket bawaan kalau arsipnya ikut
    /// installer, dan hanya memakai unduhan kalau arsipnya tidak ada.
    ///
    /// Yang diuji: komponen yang arsipnya ada dipasang tanpa jaringan dan
    /// dilaporkan versinya; komponen yang arsipnya tidak ada menghasilkan
    /// `None` supaya pemanggil lanjut ke unduhan; arsip yang rusak dilaporkan
    /// sebagai galat, bukan dilewati diam-diam.
    #[test]
    fn komponen_bawaan_dipasang_dari_folder_aplikasi() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vendor = dir.path().join("vendor");
        std::fs::create_dir_all(&vendor).expect("folder vendor");
        let arsip = arsip_bawaan(&vendor);
        let daftar: Vec<(&str, &str, &str, &str)> = arsip
            .iter()
            .map(|(id, versi, nama, sha)| (*id, *versi, nama.as_str(), sha.as_str()))
            .collect();
        let manifest = manifest_uji(&daftar);

        let terpasang = engine
            .pasang_komponen_bawaan_menurut(&manifest, &vendor, "php")
            .expect("komponen bawaan harus terpasang");
        assert_eq!(
            terpasang.as_deref(),
            Some("8.4.29"),
            "versi yang dilaporkan harus versi entri manifest"
        );
        assert!(
            engine
                .layout()
                .component_version_dir("php", "8.4.29")
                .join("php-cgi.exe")
                .is_file(),
            "programnya harus benar-benar terpasang"
        );

        // Komponen yang arsipnya tidak ikut installer: pemanggil lanjut ke
        // unduhan, bukan galat.
        let arsip_postgres = arsip
            .iter()
            .find(|(id, _, _, _)| *id == "postgres")
            .map(|(_, _, nama, _)| nama.clone())
            .expect("arsip postgres di fixture");
        std::fs::remove_file(vendor.join(&arsip_postgres)).expect("hapus arsip postgres");
        let tanpa = engine.pasang_komponen_bawaan_menurut(&manifest, &vendor, "postgres");
        assert_eq!(
            tanpa.expect("arsip yang tidak ada bukan galat"),
            None,
            "tanpa arsip, hasilnya None supaya unduhan biasa dipakai"
        );
        // Komponen yang tidak ada di manifest juga None, bukan galat.
        assert_eq!(
            engine
                .pasang_komponen_bawaan_menurut(&manifest, &vendor, "node")
                .expect("komponen asing bukan galat"),
            None
        );
    }

    /// Arsip bawaan yang rusak dilaporkan sebagai galat, bukan diganti
    /// unduhan diam-diam.
    #[test]
    fn komponen_bawaan_yang_rusak_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vendor = dir.path().join("vendor");
        std::fs::create_dir_all(&vendor).expect("folder vendor");
        let arsip = arsip_bawaan(&vendor);
        let salah = "0".repeat(64);
        let daftar: Vec<(&str, &str, &str, &str)> = arsip
            .iter()
            .map(|(id, versi, nama, sha)| {
                (
                    *id,
                    *versi,
                    nama.as_str(),
                    if *id == "php" {
                        salah.as_str()
                    } else {
                        sha.as_str()
                    },
                )
            })
            .collect();
        let manifest = manifest_uji(&daftar);
        let pesan = engine
            .pasang_komponen_bawaan_menurut(&manifest, &vendor, "php")
            .expect_err("arsip dengan hash salah harus dilaporkan")
            .to_string();
        assert!(
            pesan.contains("could not be installed"),
            "pesan harus menyebut paket bawaan yang gagal: {pesan}"
        );
    }

    /// Arsip yang hash-nya tidak cocok dengan manifest tidak dipasang, dan
    /// aplikasi tetap bisa dipakai: yang dikembalikan laporan, bukan panik.
    #[test]
    fn paket_bawaan_dengan_hash_salah_tidak_dipasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vendor = dir.path().join("vendor");
        std::fs::create_dir_all(&vendor).expect("folder vendor");
        let arsip = arsip_bawaan(&vendor);
        let salah = "0".repeat(64);
        let daftar: Vec<(&str, &str, &str, &str)> = arsip
            .iter()
            .map(|(id, versi, nama, sha)| {
                (
                    *id,
                    *versi,
                    nama.as_str(),
                    if *id == "php" {
                        salah.as_str()
                    } else {
                        sha.as_str()
                    },
                )
            })
            .collect();
        let manifest = manifest_uji(&daftar);

        let laporan = engine.pasang_bawaan_menurut(&manifest, &vendor);
        assert_eq!(laporan.terpasang.len(), 3, "laporan: {laporan:?}");
        assert_eq!(laporan.gagal.len(), 1, "laporan: {laporan:?}");
        assert!(
            laporan.gagal[0].to_lowercase().contains("checksum"),
            "galat harus menyebut checksum: {:?}",
            laporan.gagal
        );
        assert!(
            !engine
                .layout()
                .component_version_dir("php", "8.4.29")
                .exists(),
            "folder versi tidak boleh dibuat dari arsip yang hash-nya salah"
        );
        let tersimpan = crate::state::State::load(&engine.layout().state_file()).expect("state");
        assert!(
            !tersimpan.components.contains_key("php"),
            "komponen yang gagal tidak boleh terdaftar"
        );
    }

    /// Arsip yang tidak ikut installer dilaporkan beserta jalurnya.
    #[test]
    fn paket_bawaan_yang_tidak_ada_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vendor = dir.path().join("vendor");
        std::fs::create_dir_all(&vendor).expect("folder vendor");
        let arsip = arsip_bawaan(&vendor);
        std::fs::remove_file(vendor.join("php-8.4.29-nts-Win32-vs17-x64.zip")).expect("hapus php");
        let daftar: Vec<(&str, &str, &str, &str)> = arsip
            .iter()
            .map(|(id, versi, nama, sha)| (*id, *versi, nama.as_str(), sha.as_str()))
            .collect();
        let manifest = manifest_uji(&daftar);

        let laporan = engine.pasang_bawaan_menurut(&manifest, &vendor);
        assert_eq!(laporan.terpasang.len(), 3, "laporan: {laporan:?}");
        assert_eq!(laporan.tidak_ada.len(), 1, "laporan: {laporan:?}");
        assert!(
            laporan.tidak_ada[0].contains("php-8.4.29-nts-Win32-vs17-x64.zip"),
            "jalur yang dicoba harus disebut: {:?}",
            laporan.tidak_ada
        );
        assert!(laporan.gagal.is_empty(), "galat: {:?}", laporan.gagal);
    }

    /// Port Apache dibaca dari httpd.conf yang dipakai, bukan dari pengaturan.
    /// Berkasnya sengaja berbeda dari pengaturan: pengguna bisa menyuntingnya
    /// sendiri, dan Larasan tidak boleh mengaku port pengaturan sebagai
    /// keadaan.
    #[test]
    fn port_apache_dibaca_dari_httpd_conf_bukan_dari_pengaturan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        siapkan_apache(
            &engine,
            "2.4.72",
            "ServerRoot \"C:/Apache24\"\nListen 80\n",
            &[],
        );
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72".to_string()];
            component.active = Some("2.4.72".to_string());
        }
        let mut settings = engine.settings();
        settings.http_port = 8080;
        settings.https_port = 8443;
        engine
            .apply_settings(settings)
            .expect("pengaturan tersimpan");

        // Konfigurasi yang benar-benar dipakai berbeda dari pengaturan.
        let conf = engine.layout().etc().join("apache").join("httpd.conf");
        std::fs::write(&conf, "Listen 127.0.0.1:80\nListen 127.0.0.1:8443\n").expect("tulis");

        let statuses = engine.service_statuses();
        let apache = statuses
            .iter()
            .find(|status| status.id == "apache")
            .expect("apache punya status");
        let port = apache.port_aktif.clone().expect("apache punya port_aktif");
        assert_eq!(
            port.ports,
            vec![80, 8443],
            "port harus dari httpd.conf, bukan 8080 dari pengaturan"
        );
        assert!(port.galat.is_none(), "galat: {:?}", port.galat);
        assert!(
            port.berkas[0].ends_with("httpd.conf"),
            "berkas sumber harus dilaporkan: {:?}",
            port.berkas
        );
    }

    /// Konfigurasi yang tidak terbaca menghasilkan "unknown", bukan angka
    /// pengaturan. Uji ini merah kalau pembacaan jatuh kembali ke pengaturan.
    #[test]
    fn port_apache_tidak_terbaca_jadi_unknown_bukan_angka_pengaturan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        siapkan_apache(
            &engine,
            "2.4.72",
            "ServerRoot \"C:/Apache24\"\nListen 80\n",
            &[],
        );
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72".to_string()];
            component.active = Some("2.4.72".to_string());
        }
        let mut settings = engine.settings();
        settings.http_port = 8080;
        engine
            .apply_settings(settings)
            .expect("pengaturan tersimpan");
        let conf = engine.layout().etc().join("apache").join("httpd.conf");
        std::fs::remove_file(&conf).expect("hapus konfigurasi");

        let statuses = engine.service_statuses();
        let apache = statuses
            .iter()
            .find(|status| status.id == "apache")
            .expect("apache punya status");
        let port = apache.port_aktif.clone().expect("apache punya port_aktif");
        assert!(
            port.ports.is_empty(),
            "port tidak terbaca, jadi tidak boleh ada angka: {:?}",
            port.ports
        );
        assert_eq!(port.utama(), None);
        let galat = port.galat.clone().unwrap_or_default();
        assert!(
            galat.contains("httpd.conf"),
            "galat harus menyebut berkas yang dicoba: {galat}"
        );
        assert!(
            port.berkas
                .iter()
                .any(|berkas| berkas.ends_with("httpd.conf")),
            "berkas yang dicoba harus dilaporkan: {:?}",
            port.berkas
        );
    }

    /// Port situs dan port FastCGI-nya dibaca dari berkas vhost situs itu.
    #[test]
    fn port_situs_dan_fastcgi_dibaca_dari_berkas_vhost() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        let www = engine.layout().www();
        std::fs::create_dir_all(www.join("blog")).expect("folder situs");
        std::fs::write(www.join("blog").join("index.php"), "<?php echo 1;").expect("index");
        let vhosts = engine.layout().vhost_dir();
        std::fs::create_dir_all(&vhosts).expect("folder vhost");
        std::fs::write(
            vhosts.join("apache-blog.conf"),
            "<VirtualHost *:8080>\n    ServerName blog.test\n    <FilesMatch \"\\.php$\">\n        SetHandler \"proxy:fcgi://127.0.0.1:9001\"\n    </FilesMatch>\n</VirtualHost>\n",
        )
        .expect("vhost");

        let sites = engine.sites().expect("daftar situs");
        let blog = sites
            .iter()
            .find(|site| site.name == "blog")
            .expect("situs blog");
        let port = blog.port.clone().expect("situs punya port");
        assert_eq!(port.ports, vec![8080]);
        assert!(
            port.berkas[0].ends_with("apache-blog.conf"),
            "berkas vhost harus disebut: {:?}",
            port.berkas
        );
        let php = blog.port_php.clone().expect("situs PHP punya port FastCGI");
        assert_eq!(php.ports, vec![9001]);
        assert!(
            blog.url.ends_with(":8080"),
            "alamat situs harus memakai port vhost, bukan port pengaturan: {}",
            blog.url
        );
    }

    /// Port MariaDB dibaca dari my.ini yang dipakai `--defaults-file`.
    #[test]
    fn port_mysql_dibaca_dari_my_ini_bukan_dari_pengaturan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let bin = engine.layout().component_version_dir("mariadb", "11.4.4");
        std::fs::create_dir_all(bin.join("bin")).expect("bin");
        std::fs::write(bin.join("bin").join("mysqld.exe"), "stub").expect("exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.4".to_string()];
            component.active = Some("11.4.4".to_string());
        }
        engine.rebuild_specs();
        let my_ini = engine.layout().etc().join("mysql").join("my.ini");
        std::fs::create_dir_all(my_ini.parent().expect("folder")).expect("folder my.ini");
        std::fs::write(&my_ini, "[mysqld]\nport=3307\n").expect("my.ini");

        let statuses = engine.service_statuses();
        let mysql = statuses
            .iter()
            .find(|status| status.id == "mysql")
            .expect("mysql punya status");
        let port = mysql.port_aktif.clone().expect("mysql punya port_aktif");
        assert_eq!(
            port.ports,
            vec![3307],
            "port harus dari my.ini, bukan 3306 dari pengaturan"
        );
    }

    /// Port FastCGI PHP dibaca dari perintah yang dipakai menyalakannya.
    ///
    /// Versi yang port-nya sudah tersimpan memakai port itu walau pengaturan
    /// sudah diubah, jadi angka di pengaturan bukan keadaan.
    #[test]
    fn port_fastcgi_php_dibaca_dari_perintah_yang_dipakai() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi_dir = engine.layout().component_version_dir("php", "8.3.14");
        std::fs::create_dir_all(&versi_dir).expect("folder versi");
        std::fs::write(versi_dir.join("php-cgi.exe"), "stub").expect("exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("php".to_string())
                .or_default();
            component.versions = vec!["8.3.14".to_string()];
            component.active = Some("8.3.14".to_string());
        }
        // Port versi ini sudah tersimpan dari sesi sebelumnya.
        engine.state_mut().set_php_fpm_port("8.3.14", 9000);
        let mut settings = engine.settings();
        settings.php_fastcgi_port = 9100;
        engine
            .apply_settings(settings)
            .expect("pengaturan tersimpan");
        let www = engine.layout().www();
        std::fs::create_dir_all(www.join("blog")).expect("folder situs");
        std::fs::write(www.join("blog").join("index.php"), "<?php echo 1;").expect("index");
        engine.rebuild_specs();

        let statuses = engine.service_statuses();
        let php = statuses
            .iter()
            .find(|status| status.id == "php")
            .expect("php punya status");
        let port = php.port_aktif.clone().expect("php punya port_aktif");
        assert_eq!(
            port.ports,
            vec![9000],
            "port harus dari argumen -b yang dipakai, bukan 9100 dari pengaturan"
        );
        assert!(
            port.berkas[0].contains("-b"),
            "sumbernya harus disebut sebagai perintah -b: {:?}",
            port.berkas
        );
    }

    /// Menyiapkan folder versi Apache tiruan: bin/httpd.exe, conf/httpd.conf,
    /// dan folder modules berisi modul yang disebut.
    fn siapkan_apache(
        engine: &Larasan,
        versi: &str,
        conf: &str,
        modul: &[&str],
    ) -> std::path::PathBuf {
        let dir = engine.layout().component_version_dir("apache", versi);
        std::fs::create_dir_all(dir.join("bin")).expect("bin");
        std::fs::create_dir_all(dir.join("conf")).expect("conf");
        std::fs::create_dir_all(dir.join("modules")).expect("modules");
        std::fs::write(dir.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(dir.join("conf").join("httpd.conf"), conf).expect("conf");
        for nama in modul {
            std::fs::write(dir.join("modules").join(nama), "stub").expect("modul");
        }
        dir
    }

    // Bug yang dilaporkan pengguna: httpd berhenti dengan "Cannot load
    // modules/mod_access_compat.so into server: The specified module could not
    // be found" karena etc/apache/httpd.conf masih menunjuk folder versi
    // Apache lama. Konfigurasi harus ditulis ulang untuk folder versi aktif.
    #[test]
    fn httpd_conf_dibuat_ulang_saat_folder_apache_berganti() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let conf = "ServerRoot \"C:/Apache24\"\nListen 80\nLoadModule access_compat_module modules/mod_access_compat.so\n";
        siapkan_apache(&engine, "2.4.72-261209", conf, &["mod_access_compat.so"]);
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        engine.ensure_apache_conf().expect("conf lama");
        let target = engine.layout().etc().join("apache").join("httpd.conf");
        let lama = std::fs::read_to_string(&target).expect("httpd.conf");
        assert!(
            lama.contains("2.4.72-261209"),
            "conf harus menunjuk folder versi pertama, isinya: {lama}"
        );

        siapkan_apache(&engine, "2.4.73-261231", conf, &["mod_access_compat.so"]);
        engine.state_mut().set_active("apache", "2.4.73-261231");
        engine.ensure_apache_conf().expect("conf baru");
        let baru = std::fs::read_to_string(&target).expect("httpd.conf");
        assert!(
            baru.contains("2.4.73-261231"),
            "conf harus menunjuk folder versi aktif yang baru, isinya: {baru}"
        );
        assert!(
            !baru.contains("2.4.72-261209"),
            "conf tidak boleh menyisakan folder versi lama, isinya: {baru}"
        );
    }

    // Modul yang tidak ada di paket tidak boleh membuat Apache berhenti di
    // baris pertama: ia dinonaktifkan dengan alasan di berkasnya.
    #[test]
    fn modul_apache_yang_tidak_ada_tidak_dipasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let conf = "ServerRoot \"C:/Apache24\"\nListen 80\nLoadModule authz_core_module modules/mod_authz_core.so\nLoadModule access_compat_module modules/mod_access_compat.so\n";
        siapkan_apache(&engine, "2.4.72-261209", conf, &["mod_authz_core.so"]);
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        engine.ensure_apache_conf().expect("conf");
        let isi = std::fs::read_to_string(engine.layout().etc().join("apache").join("httpd.conf"))
            .expect("httpd.conf");
        assert!(
            isi.contains("\nLoadModule authz_core_module modules/mod_authz_core.so"),
            "modul yang ada harus tetap dimuat, isinya: {isi}"
        );
        assert!(
            isi.contains("#LoadModule access_compat_module modules/mod_access_compat.so"),
            "modul yang tidak ada harus dinonaktifkan, isinya: {isi}"
        );
        assert!(
            isi.contains("not loaded"),
            "alasan modul tidak dimuat harus terbaca, isinya: {isi}"
        );
    }

    // Konfigurasi lama yang tidak memuat modul wajib (karena pola komentar
    // lama) harus dibuat ulang, bukan dipakai terus.
    #[test]
    fn httpd_conf_lama_tanpa_modul_wajib_dibuat_ulang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let conf = "ServerRoot \"C:/Apache24\"\nListen 80\nLoadModule access_compat_module modules/mod_access_compat.so\n# LoadModule rewrite_module modules/mod_rewrite.so\n# LoadModule ssl_module modules/mod_ssl.so\n";
        let versi = siapkan_apache(
            &engine,
            "2.4.72-261209",
            conf,
            &["mod_access_compat.so", "mod_rewrite.so", "mod_ssl.so"],
        );
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        // Conf lama yang menunjuk folder yang benar tetapi modul wajibnya
        // masih dikomentari, seperti hasil Larasan versi sebelumnya.
        let target = engine.layout().etc().join("apache").join("httpd.conf");
        std::fs::create_dir_all(target.parent().expect("folder")).expect("folder");
        let lama = conf.replace(
            "ServerRoot \"C:/Apache24\"",
            &format!("ServerRoot \"{}\"", engine.layout().config_path(&versi)),
        );
        std::fs::write(&target, &lama).expect("conf lama");

        engine.ensure_apache_conf().expect("conf baru");
        let baru = std::fs::read_to_string(&target).expect("httpd.conf");
        assert!(
            baru.contains("\nLoadModule rewrite_module modules/mod_rewrite.so"),
            "mod_rewrite harus dinyalakan, isinya: {baru}"
        );
        assert!(
            baru.contains("\nLoadModule ssl_module modules/mod_ssl.so"),
            "mod_ssl harus dinyalakan, isinya: {baru}"
        );
    }

    /// Fetcher tiruan: menulis payload apa adanya, seperti unduhan yang sudah
    /// diverifikasi checksum-nya.
    struct FetcherUji {
        payload: Vec<u8>,
    }

    impl crate::download::Fetcher for FetcherUji {
        fn fetch(&self, _url: &str, dest: &std::path::Path) -> crate::error::Result<()> {
            std::fs::write(dest, &self.payload).map_err(|e| crate::error::Error::io(dest, e))
        }
        fn fetch_text(&self, _url: &str) -> crate::error::Result<String> {
            Ok(String::new())
        }
    }

    fn zip_uji(entri: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let opsi = zip::write::SimpleFileOptions::default();
            for (nama, isi) in entri {
                writer.start_file(*nama, opsi).expect("start_file");
                writer.write_all(isi.as_bytes()).expect("tulis");
            }
            writer.finish().expect("finish");
        }
        buffer.into_inner()
    }

    fn komponen_apache(payload: &[u8], dir: &std::path::Path) -> crate::catalog::Component {
        let berkas = dir.join("arsip-uji.zip");
        std::fs::write(&berkas, payload).expect("arsip");
        let checksum = crate::checksum::sha256_file(&berkas).expect("hash");
        let template = crate::catalog::find_template("apache").expect("templat apache");
        crate::catalog::resolve(&template, "2.4.72-261209", Some(&checksum)).expect("komponen")
    }

    /// Inti keluhan pengguna: folder Apache yang tidak lengkap harus dipulihkan
    /// oleh pemasangan ulang, dan data pengguna tidak boleh tersentuh.
    #[test]
    fn perbaikan_apache_memulihkan_folder_yang_tidak_lengkap() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        // Folder yang ada tetapi modulnya tidak lengkap.
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("conf").join("httpd.conf"), conf_apache_lengkap()).expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        // Data pengguna yang tidak boleh tersentuh.
        let situs = engine.layout().www().join("laravel-app");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("index.php"), "<?php echo 1;").expect("index");
        let hosts = dir.path().join("hosts-uji");
        std::fs::write(&hosts, "127.0.0.1 laravel-app.test\n").expect("hosts");
        // Konfigurasi PHP pengguna dan data MariaDB: keduanya di luar folder
        // versi Apache dan tidak boleh tersentuh repair.
        let php_ini = engine.layout().etc().join("php").join("php.ini");
        std::fs::create_dir_all(php_ini.parent().expect("folder php")).expect("folder php");
        std::fs::write(&php_ini, "memory_limit = 512M\n").expect("php.ini");
        let datadir = engine.layout().data().join("mariadb");
        std::fs::create_dir_all(&datadir).expect("datadir");
        std::fs::write(datadir.join("ibdata1"), "data").expect("ibdata1");

        assert!(
            matches!(engine.periksa_apache(), ApacheSiap::PerluPerbaikan { .. }),
            "paket tidak lengkap harus terdeteksi sebelum start"
        );

        let payload = zip_uji(&[
            ("Apache24/bin/httpd.exe", "stub"),
            ("Apache24/conf/httpd.conf", &conf_apache_lengkap()),
            ("Apache24/modules/mod_ssl.so", "stub"),
            ("Apache24/modules/mod_rewrite.so", "stub"),
            ("Apache24/modules/mod_proxy.so", "stub"),
            ("Apache24/modules/mod_proxy_fcgi.so", "stub"),
            ("Apache24/modules/mod_headers.so", "stub"),
            ("Apache24/modules/mod_socache_shmcb.so", "stub"),
        ]);
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let catatan = engine
            .perbaiki_apache_dengan(&component, &prepared)
            .expect("perbaikan harus berhasil");
        let catatan = catatan.expect("harus ada catatan pemasangan ulang");
        assert!(
            catatan.contains("reinstalled") && catatan.contains("2.4.72-261209"),
            "catatan harus menyebut pemasangan ulang dan versinya, isinya: {catatan}"
        );
        assert!(
            matches!(engine.periksa_apache(), ApacheSiap::Siap),
            "sesudah perbaikan paket harus lengkap"
        );
        assert!(versi.join("modules").join("mod_ssl.so").is_file());
        // Data pengguna utuh.
        assert!(
            situs.join("index.php").is_file(),
            "folder situs tidak boleh hilang"
        );
        assert_eq!(
            std::fs::read_to_string(&hosts).expect("hosts"),
            "127.0.0.1 laravel-app.test\n",
            "hosts tidak boleh berubah"
        );
        assert_eq!(
            std::fs::read_to_string(&php_ini).expect("php.ini"),
            "memory_limit = 512M\n",
            "php.ini pengguna tidak boleh berubah"
        );
        assert!(
            datadir.join("ibdata1").is_file(),
            "data MariaDB tidak boleh hilang"
        );
        assert!(
            engine
                .checksum_tersimpan("apache", "2.4.72-261209")
                .is_some(),
            "checksum versi yang dipasang harus dicatat untuk perbaikan berikutnya"
        );
    }

    /// Paket sumber yang sendiri tidak lengkap: satu percobaan, lalu galat yang
    /// menyebut berkas modul yang hilang.
    #[test]
    fn perbaikan_paket_yang_tetap_tidak_lengkap_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("conf").join("httpd.conf"), conf_apache_lengkap()).expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        // Paket unduhan juga tidak punya mod_ssl.so.
        let payload = zip_uji(&[
            ("Apache24/bin/httpd.exe", "stub"),
            ("Apache24/conf/httpd.conf", &conf_apache_lengkap()),
            ("Apache24/modules/mod_rewrite.so", "stub"),
            ("Apache24/modules/mod_proxy.so", "stub"),
            ("Apache24/modules/mod_proxy_fcgi.so", "stub"),
            ("Apache24/modules/mod_headers.so", "stub"),
            ("Apache24/modules/mod_socache_shmcb.so", "stub"),
        ]);
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let err = engine
            .perbaiki_apache_dengan(&component, &prepared)
            .expect_err("harus gagal");
        let pesan = format!("{err}");
        assert!(
            pesan.contains("mod_ssl.so"),
            "galat harus menyebut berkas modul yang hilang, isinya: {pesan}"
        );
        assert!(
            pesan.contains("ServerRoot") && pesan.contains("Module files found"),
            "galat harus menyebut ServerRoot dan jumlah berkas modul, isinya: {pesan}"
        );
    }

    /// Conf Apache yang memuat semua modul wajib, seperti conf vendor asli.
    /// Conf minimal (hanya satu LoadModule) bukan paket yang lengkap: httpd
    /// berhenti pada modul wajib pertama yang tidak dimuat.
    fn conf_apache_lengkap() -> String {
        let mut conf = String::from("ServerRoot \"C:/Apache24\"\nListen 80\n");
        for (nama, berkas) in MODUL_WAJIB {
            conf.push_str(&format!("LoadModule {nama} modules/{berkas}\n"));
        }
        conf
    }

    /// Menyiapkan folder versi Apache lama yang masih bisa dipakai, untuk tes
    /// repair: bin/httpd.exe, conf, modules, dan satu berkas penanda yang hanya
    /// ada di folder lama.
    fn apache_lama(dir: &std::path::Path, engine: &mut Larasan) -> std::path::PathBuf {
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub lama").expect("exe");
        std::fs::write(versi.join("conf").join("httpd.conf"), conf_apache_lengkap()).expect("conf");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        std::fs::write(versi.join("penanda-lama.txt"), "isi lama").expect("penanda");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let _ = dir;
        versi
    }

    /// Folder sementara repair tidak boleh tertinggal di folder komponen.
    fn sisa_folder_sementara(versi: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(versi.parent().expect("folder induk"))
            .expect("folder induk")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|nama| nama.starts_with('.'))
            .collect()
    }

    fn payload_apache_lengkap() -> Vec<u8> {
        zip_uji(&[
            ("Apache24/bin/httpd.exe", "stub baru"),
            ("Apache24/conf/httpd.conf", &conf_apache_lengkap()),
            ("Apache24/modules/mod_ssl.so", "stub"),
            ("Apache24/modules/mod_rewrite.so", "stub"),
            ("Apache24/modules/mod_proxy.so", "stub"),
            ("Apache24/modules/mod_proxy_fcgi.so", "stub"),
            ("Apache24/modules/mod_headers.so", "stub"),
            ("Apache24/modules/mod_socache_shmcb.so", "stub"),
        ])
    }

    /// Pemasangan yang gagal di tengah tidak boleh menghapus folder versi lama.
    /// Sebelum ini folder lama dihapus lebih dulu, jadi kegagalan unduhan atau
    /// ekstraksi meninggalkan pengguna tanpa Apache sama sekali.
    #[test]
    fn perbaikan_yang_gagal_di_tengah_tidak_menghapus_folder_lama() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = apache_lama(dir.path(), &mut engine);
        let template = crate::catalog::find_template("apache").expect("templat");
        let component =
            crate::catalog::resolve(&template, "2.4.72-261209", Some("00")).expect("komponen");
        // Arsip hilang: ekstraksi gagal sebelum ada satu berkas pun dipindahkan.
        let prepared = crate::download::Prepared {
            path: dir.path().join("arsip-yang-tidak-ada.zip"),
            file_name: "arsip-yang-tidak-ada.zip".to_string(),
            checksum: "00".to_string(),
            url: String::new(),
        };
        engine
            .repair_prepared(&component, &prepared)
            .expect_err("pemasangan harus gagal");
        assert!(
            versi.join("bin").join("httpd.exe").is_file(),
            "bin/httpd.exe versi lama harus tetap ada sesudah pemasangan gagal"
        );
        assert_eq!(
            std::fs::read_to_string(versi.join("penanda-lama.txt")).expect("penanda"),
            "isi lama",
            "isi folder lama tidak boleh berubah"
        );
        assert!(
            sisa_folder_sementara(&versi).is_empty(),
            "folder sementara harus dibersihkan, sisa: {:?}",
            sisa_folder_sementara(&versi)
        );
    }

    /// Hasil pasang yang tidak lengkap tidak boleh ditukar dengan folder lama.
    #[test]
    fn perbaikan_yang_hasilnya_tidak_lengkap_tidak_menukar_folder_lama() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = apache_lama(dir.path(), &mut engine);
        // Paket tanpa bin/httpd.exe: ekstrak berhasil, tapi Apache tidak akan
        // pernah menyala dari folder itu.
        let payload = zip_uji(&[
            ("Apache24/modules/mod_ssl.so", "stub"),
            ("Apache24/modules/mod_rewrite.so", "stub"),
        ]);
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let err = engine
            .repair_prepared(&component, &prepared)
            .expect_err("harus gagal");
        let pesan = format!("{err}");
        assert!(
            pesan.contains("bin/httpd.exe"),
            "galat harus menyebut berkas yang hilang, isinya: {pesan}"
        );
        assert!(
            pesan.contains("previous installation is unchanged"),
            "galat harus mengatakan folder lama tidak disentuh, isinya: {pesan}"
        );
        assert!(
            versi.join("bin").join("httpd.exe").is_file()
                && versi.join("penanda-lama.txt").is_file(),
            "folder lama harus tetap utuh"
        );
        assert!(
            sisa_folder_sementara(&versi).is_empty(),
            "folder sementara harus dibersihkan, sisa: {:?}",
            sisa_folder_sementara(&versi)
        );
    }

    /// Hasil pasang yang lengkap benar-benar menggantikan folder lama.
    #[test]
    fn perbaikan_yang_berhasil_menukar_folder_lama() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = apache_lama(dir.path(), &mut engine);
        let payload = payload_apache_lengkap();
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let laporan = engine
            .repair_prepared(&component, &prepared)
            .expect("perbaikan harus berhasil");
        assert!(laporan.dihapus, "folder lama ada, jadi harus ditukar");
        assert_eq!(laporan.folder, versi, "laporan harus menunjuk folder versi");
        assert!(
            !versi.join("penanda-lama.txt").exists(),
            "berkas folder lama tidak boleh tertinggal"
        );
        assert_eq!(
            std::fs::read_to_string(versi.join("bin").join("httpd.exe")).expect("exe"),
            "stub baru",
            "isi folder harus dari paket baru"
        );
        assert!(versi.join("modules").join("mod_socache_shmcb.so").is_file());
        assert!(
            sisa_folder_sementara(&versi).is_empty(),
            "folder sementara dan cadangan harus dibersihkan, sisa: {:?}",
            sisa_folder_sementara(&versi)
        );
    }

    /// Folder modules yang hilang seluruhnya adalah paket tidak lengkap, bukan
    /// keadaan mustahil diperbaiki: repair membuat folder itu lagi.
    #[test]
    fn paket_tanpa_folder_modules_masih_bisa_diperbaiki() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("conf").join("httpd.conf"), conf_apache_lengkap()).expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        assert!(
            matches!(engine.periksa_apache(), ApacheSiap::PerluPerbaikan { .. }),
            "folder modules yang hilang harus terbaca sebagai perlu perbaikan, bukan buntu"
        );
        let payload = payload_apache_lengkap();
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let catatan = engine
            .perbaiki_apache_dengan(&component, &prepared)
            .expect("perbaikan harus berhasil")
            .expect("harus ada catatan pemasangan ulang");
        assert!(
            catatan.contains("reinstalled"),
            "catatan harus menyebut pemasangan ulang, isinya: {catatan}"
        );
        assert!(
            versi.join("modules").join("mod_ssl.so").is_file(),
            "folder modules harus kembali"
        );
        assert!(matches!(engine.periksa_apache(), ApacheSiap::Siap));
    }

    /// Aplikasi bisa berhenti tepat di antara dua rename penukaran: folder
    /// versi sudah pindah ke cadangan, folder baru belum masuk. Repair
    /// berikutnya harus memulihkan cadangan itu lebih dulu, bukan menghapusnya.
    #[test]
    fn cadangan_sisa_penukaran_dipulihkan_sebelum_repair() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        let induk = versi.parent().expect("induk").to_path_buf();
        // Keadaan terputus: folder versi tidak ada, satu-satunya salinan ada di
        // cadangan.
        let cadangan = induk.join(".lama-apache-2.4.72-261209");
        std::fs::create_dir_all(cadangan.join("bin")).expect("bin cadangan");
        std::fs::write(cadangan.join("bin").join("httpd.exe"), "stub cadangan").expect("exe");
        std::fs::write(cadangan.join("penanda-cadangan.txt"), "isi cadangan").expect("penanda");
        assert!(
            !versi.exists(),
            "folder versi harus hilang dalam keadaan ini"
        );
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let payload = payload_apache_lengkap();
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let laporan = engine
            .repair_prepared(&component, &prepared)
            .expect("perbaikan harus berhasil");
        assert!(
            laporan.dipulihkan,
            "laporan harus menyebut folder versi dipulihkan dari cadangan"
        );
        assert!(versi.join("bin").join("httpd.exe").is_file());
        assert!(
            !cadangan.exists(),
            "cadangan tidak boleh tertinggal setelah dipulihkan dan ditukar"
        );
        assert_eq!(
            std::fs::read_to_string(versi.join("bin").join("httpd.exe")).expect("exe"),
            "stub baru",
            "isi folder harus dari paket baru"
        );
    }

    /// Kalau pemasangan sesudah pemulihan gagal, salinan yang dipulihkan dari
    /// cadangan tetap ada: cadangan itu satu-satunya instalasi yang tersisa.
    #[test]
    fn cadangan_yang_dipulihkan_tetap_ada_kalau_pemasangan_gagal() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        let induk = versi.parent().expect("induk").to_path_buf();
        let cadangan = induk.join(".lama-apache-2.4.72-261209");
        std::fs::create_dir_all(cadangan.join("bin")).expect("bin cadangan");
        std::fs::write(cadangan.join("bin").join("httpd.exe"), "stub cadangan").expect("exe");
        std::fs::write(cadangan.join("penanda-cadangan.txt"), "isi cadangan").expect("penanda");
        let template = crate::catalog::find_template("apache").expect("templat");
        let component =
            crate::catalog::resolve(&template, "2.4.72-261209", Some("00")).expect("komponen");
        let prepared = crate::download::Prepared {
            path: dir.path().join("arsip-yang-tidak-ada.zip"),
            file_name: "arsip-yang-tidak-ada.zip".to_string(),
            checksum: "00".to_string(),
            url: String::new(),
        };
        engine
            .repair_prepared(&component, &prepared)
            .expect_err("pemasangan harus gagal");
        assert!(
            versi.join("penanda-cadangan.txt").is_file(),
            "isi yang dipulihkan dari cadangan harus tetap ada sesudah pemasangan gagal"
        );
        assert_eq!(
            std::fs::read_to_string(versi.join("bin").join("httpd.exe")).expect("exe"),
            "stub cadangan"
        );
    }

    /// Catatan repair untuk conf yang hilang harus menyebut sebabnya, bukan
    /// "0 missing before the repair".
    #[test]
    fn catatan_repair_conf_hilang_menyebut_sebabnya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let payload = payload_apache_lengkap();
        let component = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &component,
            engine.layout(),
            &FetcherUji { payload },
        )
        .expect("siapkan unduhan");
        let catatan = engine
            .perbaiki_apache_dengan(&component, &prepared)
            .expect("perbaikan harus berhasil")
            .expect("harus ada catatan");
        assert!(
            catatan.contains("conf/httpd.conf is missing"),
            "catatan harus menyebut conf yang hilang, isinya: {catatan}"
        );
        assert!(
            !catatan.contains("0 missing before the repair"),
            "catatan tidak boleh berbunyi 0 missing, isinya: {catatan}"
        );
    }

    /// Sidik jari isi folder: jalur relatif dan ukuran setiap berkas, terurut.
    /// Dipakai untuk membuktikan repair tidak menyentuh data pengguna.
    type SidikJari = Vec<(String, u64)>;

    /// Jalur relatif untuk sidik jari, selalu dengan pemisah "/".
    fn sidik_relatif(relatif: &std::path::Path) -> String {
        relatif.to_string_lossy().replace('\\', "/")
    }

    fn sidik_jari(dir: &std::path::Path) -> SidikJari {
        fn jalan(dir: &std::path::Path, akar: &std::path::Path, hasil: &mut Vec<(String, u64)>) {
            let Ok(isi) = std::fs::read_dir(dir) else {
                return;
            };
            let mut jalur: Vec<std::path::PathBuf> = isi.flatten().map(|e| e.path()).collect();
            jalur.sort();
            for satu in jalur {
                if satu.is_dir() {
                    jalan(&satu, akar, hasil);
                } else if let Ok(meta) = satu.metadata() {
                    // Pemisah jalur diseragamkan jadi "/": di Windows
                    // `to_string_lossy` memberi "unduhan\\arsip.zip", dan
                    // perbandingan dengan "unduhan/" di uji ini jadi meleset
                    // hanya karena sistem operasinya berbeda. Sidik jari yang
                    // bergantung pada pemisah jalur membuat uji hijau di Linux
                    // dan merah di Windows untuk keadaan yang sama.
                    let relatif = sidik_relatif(satu.strip_prefix(akar).unwrap_or(&satu));
                    hasil.push((relatif, meta.len()));
                }
            }
        }
        let mut hasil = Vec::new();
        jalan(dir, dir, &mut hasil);
        hasil
    }

    /// Sidik jari folder data harus memakai pemisah "/" di semua sistem.
    ///
    /// Uji repair membandingkan sidik jari sebelum dan sesudah; kalau
    /// pemisahnya mengikuti sistem operasi, filter "unduhan/" tidak cocok di
    /// Windows dan uji yang sama jadi merah di sana walau tidak ada yang
    /// berubah pada data pengguna.
    #[test]
    fn sidik_jari_memakai_pemisah_jalur_yang_sama_di_semua_sistem() {
        let dir = crate::testutil::tempdir_aman();
        let data = dir.path().join("data");
        std::fs::create_dir_all(data.join("unduhan")).expect("folder");
        std::fs::write(data.join("unduhan").join("arsip.zip"), "isi").expect("berkas");
        std::fs::write(data.join("mysql.frm"), "tabel").expect("berkas");
        let sidik = sidik_jari(&data);
        let jalur: Vec<&String> = sidik.iter().map(|(jalur, _)| jalur).collect();
        assert!(
            jalur.iter().all(|satu| !satu.contains('\\')),
            "sidik jari tidak boleh memuat pemisah jalur Windows: {jalur:?}"
        );
        assert!(
            jalur.contains(&&"unduhan/arsip.zip".to_string()),
            "jalur relatif harus bentuk yang sama di semua sistem: {jalur:?}"
        );
        // Bentuk Windows dinormalkan juga, supaya perilakunya bisa diuji di Linux.
        assert_eq!(
            sidik_relatif(std::path::Path::new("unduhan\\arsip.zip")),
            "unduhan/arsip.zip"
        );
    }

    /// Layanan PostgreSQL muncul di blok Services dengan port dari
    /// postgresql.conf, bukan angka di pengaturan.
    /// Menyiapkan klaster PostgreSQL tiruan: penanda klaster siap, pg_hba
    /// lama (trust), dan tanpa berkas kata sandi. Ini keadaan klaster yang
    /// dibuat versi sebelum perbaikan F2.
    fn klaster_postgres_lama(engine: &mut Larasan) -> std::path::PathBuf {
        let data = crate::postgres::datadir(engine.layout());
        std::fs::create_dir_all(&data).expect("datadir");
        std::fs::write(data.join("PG_VERSION"), "17\n").expect("penanda");
        std::fs::write(
            crate::postgres::hba_path(&data),
            "host all all 127.0.0.1/32 trust\n",
        )
        .expect("hba lama");
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        data
    }

    /// Butir 1: kalau server gagal dinyalakan, pg_hba.conf TIDAK boleh
    /// ditinggal berisi aturan trust di disk. Uji ini merah kalau pemulihan
    /// itu hilang.
    #[test]
    fn start_gagal_mengembalikan_pg_hba_ke_aturan_larasan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        // psql ada (pemeriksaan awal lolos), tetapi program server tidak ada
        // sehingga start pasti gagal.
        std::fs::write(
            versi.join("bin").join(crate::platform::exe_name("psql")),
            "stub",
        )
        .expect("psql");
        engine.rebuild_specs();

        let hasil = engine.pastikan_postgres_berkata_sandi();
        assert!(hasil.is_err(), "start yang gagal harus dilaporkan");
        let hba = std::fs::read_to_string(crate::postgres::hba_path(&data)).expect("hba");
        assert!(
            !hba.contains("trust"),
            "pg_hba.conf tidak boleh ditinggal berisi trust:\n{hba}"
        );
        assert!(
            crate::postgres::hba_sesuai(&hba),
            "pg_hba.conf harus kembali ke aturan Larasan:\n{hba}"
        );
    }

    /// Butir 2: kalau ALTER ROLE gagal, server yang baru dinyalakan sudah
    /// membaca pg_hba sementara (trust) saat menyala. Menutup berkasnya saja
    /// tidak menutup sambungannya, jadi server itu HARUS berhenti. Uji ini
    /// memakai proses sungguhan dan membuktikan prosesnya hilang, bukan hanya
    /// bahwa galatnya dikembalikan.
    #[cfg(unix)]
    #[test]
    fn alter_role_gagal_menghentikan_server_yang_baru_dinyalakan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        // Server tiruan yang benar-benar berjalan, dan menulis pid-nya supaya
        // uji bisa membuktikan prosesnya berhenti.
        let server = versi
            .join("bin")
            .join(crate::platform::exe_name("postgres"));
        // Jalur pid absolut: proses dijalankan dengan folder kerja lain, jadi
        // "$0.pid" bisa mendarat di tempat yang tidak dibaca uji ini.
        let pid_berkas = dir.path().join("server.pid");
        std::fs::write(
            &server,
            format!(
                "#!/bin/sh\necho $$ > \"{}\"\nexec sleep 60\n",
                pid_berkas.display()
            ),
        )
        .expect("server");
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).expect("izin");
        // psql tiruan yang menolak: ALTER ROLE dianggap gagal.
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        std::fs::write(
            &psql,
            "#!/bin/sh\necho 'FATAL: password authentication failed' >&2\nexit 1\n",
        )
        .expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");
        engine.rebuild_specs();

        let hasil = engine.pastikan_postgres_berkata_sandi();
        assert!(
            hasil.is_err(),
            "ALTER ROLE yang gagal harus dilaporkan sebagai galat"
        );

        // Server benar-benar menyala sebelum galat dilaporkan.
        let pid_teks = std::fs::read_to_string(&pid_berkas).unwrap_or_default();
        let pid: u32 = pid_teks
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("server tiruan harus menulis pid, isinya {pid_teks:?}"));
        assert!(
            !engine
                .manager
                .status(crate::postgres::ID)
                .map(|status| status.running)
                .unwrap_or(false),
            "manager harus melaporkan server sudah berhenti"
        );
        // Bukti proses, bukan hanya status: `kill -0` berhasil berarti proses
        // masih hidup dan masih menerima sambungan tanpa sandi.
        let hidup = std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        assert!(
            !hidup,
            "proses server (pid {pid}) harus benar-benar berhenti, bukan hanya dilupakan"
        );

        let hba = std::fs::read_to_string(crate::postgres::hba_path(&data)).expect("hba");
        assert!(
            crate::postgres::hba_sesuai(&hba),
            "pg_hba.conf harus kembali ke aturan Larasan:\n{hba}"
        );
        assert!(
            !crate::postgres::superuser_password_path(engine.layout()).is_file(),
            "sandi baru yang tidak sempat dipakai harus dibuang"
        );
    }

    /// Menyiapkan server tiruan yang benar-benar berjalan dan psql tiruan.
    /// Mengembalikan jalur berkas pid server.
    #[cfg(unix)]
    fn server_postgres_tiruan(
        engine: &mut Larasan,
        isi_psql: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        let server = versi
            .join("bin")
            .join(crate::platform::exe_name("postgres"));
        let pid_berkas = engine.layout().root().join("server.pid");
        std::fs::write(
            &server,
            format!(
                "#!/bin/sh\necho $$ > \"{}\"\nexec sleep 60\n",
                pid_berkas.display()
            ),
        )
        .expect("server");
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        std::fs::write(&psql, isi_psql).expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");
        engine.rebuild_specs();
        (server, pid_berkas)
    }

    /// Server PostgreSQL tiruan yang BENAR-BENAR membuka port.
    ///
    /// Diperlukan begitu postgresql.conf memuat port: manager menunggu port itu
    /// siap sebelum melaporkan layanan menyala, dan server yang tidak
    /// mendengarkan membuat uji menunggu satu menit lalu gagal. Penolongnya
    /// dipakai ulang oleh uji PostgreSQL lain yang butuh layanan benar-benar
    /// siap.
    #[cfg(unix)]
    fn server_postgres_tiruan_port(
        engine: &mut Larasan,
        isi_psql: &str,
        port: u16,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        let server = versi
            .join("bin")
            .join(crate::platform::exe_name("postgres"));
        let pid_berkas = engine.layout().root().join("server-port.pid");
        let skrip = format!(
            "#!/bin/sh\necho $$ > \"{pid}\"\nexec python3 -c \"import socket,time\ns=socket.socket()\ns.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)\ns.bind(('127.0.0.1',{port}))\ns.listen(5)\ntime.sleep(120)\"\n",
            pid = pid_berkas.display(),
            port = port
        );
        std::fs::write(&server, skrip).expect("server");
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        std::fs::write(&psql, isi_psql).expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");
        engine.rebuild_specs();
        (server, pid_berkas)
    }

    /// Proses server yang ditulis server tiruan masih hidup?
    #[cfg(unix)]
    fn server_masih_hidup(pid_berkas: &std::path::Path) -> bool {
        let pid_teks = std::fs::read_to_string(pid_berkas).unwrap_or_default();
        let pid: u32 = match pid_teks.trim().parse() {
            Ok(pid) => pid,
            Err(_) => return false,
        };
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    /// Jalan keluar ketiga: berkas sandi tidak bisa ditulis (folder secrets
    /// read-only). Dulu `?` di sini keluar dengan pg_hba masih trust di disk
    /// dan server masih menyala. Sekarang penjaga membersihkan keduanya.
    #[cfg(unix)]
    #[test]
    fn sandi_gagal_disimpan_mengembalikan_pg_hba_dan_menghentikan_server() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        let (_server, pid) = server_postgres_tiruan(&mut engine, "#!/bin/sh\nexit 0\n");
        // Folder sandi read-only: generate_password lolos, penulisan gagal.
        let sandi_path = crate::postgres::superuser_password_path(engine.layout());
        let folder = sandi_path.parent().expect("folder secrets").to_path_buf();
        std::fs::create_dir_all(&folder).expect("folder secrets");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555))
            .expect("read-only");

        let hasil = engine.pastikan_postgres_berkata_sandi();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755))
            .expect("izin kembali");

        assert!(
            hasil.is_err(),
            "penulisan sandi yang gagal harus dilaporkan"
        );
        let hba = std::fs::read_to_string(crate::postgres::hba_path(&data)).expect("hba");
        assert!(
            crate::postgres::hba_sesuai(&hba),
            "pg_hba.conf harus kembali ke aturan Larasan:\n{hba}"
        );
        assert!(
            !server_masih_hidup(&pid),
            "server yang dinyalakan jalur ini harus berhenti"
        );
    }

    /// Jalan keluar keempat: psql tidak bisa dijalankan sama sekali.
    #[cfg(unix)]
    #[test]
    fn psql_tidak_bisa_dijalankan_mengembalikan_pg_hba() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        let (_server, pid) = server_postgres_tiruan(&mut engine, "#!/bin/sh\nexit 0\n");
        let psql = engine
            .layout()
            .component_version_dir("postgres", "17.7")
            .join("bin")
            .join(crate::platform::exe_name("psql"));
        // Ada, tetapi tidak bisa dieksekusi: `command.output()` gagal.
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o644)).expect("izin");

        let hasil = engine.pastikan_postgres_berkata_sandi();
        assert!(
            hasil.is_err(),
            "psql yang tidak bisa dijalankan harus dilaporkan"
        );
        let hba = std::fs::read_to_string(crate::postgres::hba_path(&data)).expect("hba");
        assert!(
            crate::postgres::hba_sesuai(&hba),
            "pg_hba.conf harus kembali ke aturan Larasan:\n{hba}"
        );
        assert!(
            !server_masih_hidup(&pid),
            "server yang dinyalakan jalur ini harus berhenti"
        );
        assert!(
            !crate::postgres::superuser_password_path(engine.layout()).is_file(),
            "sandi baru yang tidak dipakai server harus dibuang"
        );
    }

    /// Jalan keluar kelima: pemulihan pg_hba sendiri gagal. Kegagalan itu
    /// tidak boleh ditelan - galatnya harus menyebut trust mungkin tertinggal.
    #[cfg(unix)]
    #[test]
    fn pg_hba_yang_tidak_bisa_dipulihkan_dilaporkan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        // psql tiruan membuat folder data read-only lalu menolak: penulisan
        // pg_hba sesudahnya pasti gagal.
        let (_server, _pid) = server_postgres_tiruan(
            &mut engine,
            &format!(
                "#!/bin/sh\nchmod 0555 \"{}\"\necho 'FATAL: password authentication failed' >&2\nexit 1\n",
                data.display()
            ),
        );

        let hasil = engine.pastikan_postgres_berkata_sandi();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755))
            .expect("izin kembali");

        let pesan = hasil.expect_err("galat harus dilaporkan").to_string();
        assert!(
            pesan.contains("password authentication failed"),
            "sebab aslinya harus tetap ada: {pesan}"
        );
        assert!(
            pesan.contains("could not be restored to Larasan's rules"),
            "kegagalan memulihkan pg_hba harus disebut, bukan ditelan: {pesan}"
        );
    }

    /// Aturan pemilik di pg_hba.conf diganti, dan penggantiannya dicatat di
    /// tempat penggantian itu benar-benar terjadi - bukan sebelum loop mulai.
    #[cfg(unix)]
    #[test]
    fn catatan_menyebut_aturan_pg_hba_yang_diganti_setelah_penggantian() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        std::fs::write(
            crate::postgres::hba_path(&data),
            format!(
                "{}host all all 192.168.1.0/24 scram-sha-256\n",
                crate::postgres::isi_pg_hba()
            ),
        )
        .expect("hba");
        // psql tiruan yang menerima ALTER ROLE dan SELECT 1.
        let (_server, _pid) = server_postgres_tiruan(&mut engine, "#!/bin/sh\nexit 0\n");

        engine
            .pastikan_postgres_berkata_sandi()
            .expect("penyetelan harus berhasil");
        let catatan = engine.state.load_notes.join(" | ");
        assert!(
            catatan.contains("1 line(s) in pg_hba.conf"),
            "penggantian harus dicatat: {catatan}"
        );
        assert!(
            catatan.contains("192.168.1.0/24"),
            "baris yang diganti harus ikut disebut: {catatan}"
        );
    }

    /// Catatan penggantian TIDAK boleh muncul kalau penyetelan tidak pernah
    /// sampai ke penggantian (mis. klaster belum siap). Uji ini merah kalau
    /// catatannya kembali disusun sebelum loop berjalan.
    #[test]
    fn catatan_penggantian_tidak_muncul_tanpa_penggantian() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Tanpa klaster siap: fungsi keluar lebih dulu.
        let data = crate::postgres::datadir(engine.layout());
        std::fs::create_dir_all(&data).expect("datadir");
        std::fs::write(
            crate::postgres::hba_path(&data),
            "host all all 10.0.0.0/8 trust\n",
        )
        .expect("hba");

        assert!(engine.pastikan_postgres_berkata_sandi().is_ok());
        assert!(
            !engine.state.load_notes.join(" ").contains("pg_hba.conf"),
            "tidak ada penggantian, jadi tidak boleh ada catatan: {:?}",
            engine.state.load_notes
        );
    }

    /// Butir 7: klaster benar, pg_hba benar, berkas sandi ada tetapi isinya
    /// ditolak server. Keadaannya harus dilaporkan RUSAK dengan sebab dan jalan
    /// keluarnya, bukan sebagai "refused the sample database".
    #[cfg(unix)]
    #[test]
    fn sandi_ditolak_di_jalur_sambungan_dilaporkan_rusak() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        klaster_postgres_lama(&mut engine);
        // pg_hba sudah benar dan berkas sandi ada: tidak ada yang perlu
        // disetel saat start, jadi satu-satunya jalan yang menyentuh server
        // adalah sambungan biasa.
        std::fs::write(
            crate::postgres::hba_path(&crate::postgres::datadir(engine.layout())),
            crate::postgres::isi_pg_hba(),
        )
        .expect("hba");
        let sandi_path = crate::postgres::superuser_password_path(engine.layout());
        std::fs::create_dir_all(sandi_path.parent().expect("folder")).expect("folder");
        std::fs::write(&sandi_path, "sandi-lama").expect("sandi");
        // Port bebas dipilih sendiri: port tetap bisa dipakai proses lain di
        // mesin uji, dan uji yang gagal karena port sibuk bukan uji tentang
        // sandi.
        let port = (5600u16..5700)
            .find(|port| crate::ports::is_free(*port))
            .expect("port bebas untuk uji");
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, format!("port = {port}\n")).expect("conf");
        // psql menolak autentikasi, seperti server dengan sandi berbeda.
        let (_server, _pid) = server_postgres_tiruan_port(
            &mut engine,
            "#!/bin/sh\necho 'psql: error: FATAL:  password authentication failed for user \"postgres\"' >&2\nexit 2\n",
            port,
        );
        engine
            .manager
            .start(crate::postgres::ID)
            .expect("server harus menyala dan mendengarkan port");

        let pesan = engine
            .buat_database_postgres()
            .expect_err("harus dilaporkan sebagai rusak")
            .to_string();
        assert!(
            pesan.contains("rejects the superuser password"),
            "pesan harus menyebut sandi ditolak: {pesan}"
        );
        assert!(
            pesan.contains("Repair"),
            "pesan harus menyebut jalan keluarnya: {pesan}"
        );
        assert!(
            !pesan.contains("refused the sample database"),
            "kalimat lama tidak boleh dipakai untuk keadaan ini: {pesan}"
        );
    }

    /// Tanpa pg_dump, tombol backup PostgreSQL tidak diam dan tidak berpura-pura
    /// berhasil: galatnya menyebut program yang tidak ditemukan, dan itulah yang
    /// ditampilkan UI apa adanya.
    #[test]
    fn backup_postgres_tanpa_pg_dump_memberi_galat_yang_jelas() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Komponen PostgreSQL terpasang menurut state, tetapi folder bin-nya
        // tidak berisi pg_dump.
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, "port = 5432\n").expect("conf");
        engine.rebuild_specs();

        let pesan = engine
            .backup_now("postgres", "larasan")
            .expect_err("tanpa pg_dump harus gagal")
            .to_string();
        assert!(
            pesan.contains("program dump not found"),
            "pesan harus menyebut program yang tidak ada: {pesan}"
        );
        assert!(
            pesan.contains("pg_dump"),
            "pesan harus menyebut pg_dump: {pesan}"
        );
    }

    /// Backup PostgreSQL memakai pg_dump dari komponen yang terpasang, dengan
    /// bentuk yang sama seperti backup MySQL: penjaga kerja tunggal, berkas
    /// sementara, dan port dari konfigurasi.
    #[test]
    fn dump_postgres_memakai_pg_dump_dan_port_konfigurasi() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, "#port = 5432\nport = 5437\n").expect("conf");
        engine.rebuild_specs();

        let command = engine
            .dump_command("postgres", "larasan")
            .expect("perintah");
        assert!(
            command
                .program
                .ends_with(crate::platform::exe_name("pg_dump")),
            "programnya pg_dump: {}",
            command.program.display()
        );
        assert!(
            command.args.iter().any(|arg| arg == "5437"),
            "port harus dari postgresql.conf: {:?}",
            command.args
        );
        assert!(
            command.dest.to_string_lossy().contains("postgres-larasan"),
            "berkas backup menyebut mesinnya: {}",
            command.dest.display()
        );

        // Penjaga kerja tunggal berlaku juga untuk PostgreSQL.
        engine.mulai_sibuk("restore").expect("penanda");
        assert!(
            engine.backup_now("postgres", "larasan").is_err(),
            "backup tidak boleh jalan saat restore berjalan"
        );
        engine.selesai_sibuk();
    }

    /// Log situs yang besar diputar, dan pemutarannya disebut di catatan
    /// startup. Uji ini merah kalau pemutarannya hilang.
    #[test]
    fn log_situs_besar_diputar_dan_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine
            .state_mut()
            .sites
            .insert("blog".to_string(), crate::state::SiteState::default());
        std::fs::create_dir_all(engine.layout().logs()).expect("folder logs");
        let log = engine.layout().logs().join("blog-access.log");
        std::fs::write(&log, vec![b'x'; (BATAS_LOG_SITUS + 1) as usize]).expect("log besar");

        let catatan = engine.putar_log_situs();
        assert!(
            catatan.iter().any(|baris| baris.contains("blog")
                && baris.contains("access log")
                && baris.contains("rotated")),
            "pemutaran harus dilaporkan: {catatan:?}"
        );
        assert!(
            !log.exists(),
            "berkas aktif harus dipindahkan ke .1, bukan dibiarkan"
        );
        assert_eq!(
            std::fs::metadata(engine.layout().logs().join("blog-access.log.1"))
                .expect("salinan")
                .len(),
            BATAS_LOG_SITUS + 1,
            "isi log lama harus utuh"
        );
    }

    /// Situs yang tidak pernah diatur (folder biasa di www, tanpa entri di
    /// state) tetap harus diputar lognya. Dulu hanya nama di state yang
    /// diputar, jadi kasus paling umum - folder ditaruh di www tanpa diatur -
    /// tidak pernah diputar sama sekali.
    #[test]
    fn log_situs_tanpa_pengaturan_tetap_diputar() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("toko")).expect("folder situs");
        std::fs::create_dir_all(engine.layout().logs()).expect("folder logs");
        let log = engine.layout().logs().join("toko-access.log");
        std::fs::write(&log, vec![b'x'; (BATAS_LOG_SITUS + 1) as usize]).expect("log besar");
        assert!(
            engine.state.sites.is_empty(),
            "situs ini tidak boleh punya pengaturan"
        );

        let catatan = engine.putar_log_situs();
        assert!(
            catatan.iter().any(|baris| baris.contains("toko")),
            "pemutaran harus dilaporkan: {catatan:?}"
        );
        assert!(
            !log.exists(),
            "log situs tanpa pengaturan harus diputar, bukan dibiarkan"
        );
        assert!(
            engine.layout().logs().join("toko-access.log.1").exists(),
            "salinan .1 harus ada"
        );
    }

    /// Migrasi: state lama menyimpan satu jadwal. Nilai itu milik MariaDB,
    /// jadi jadwalnya tidak boleh mundur setelah pembaruan.
    #[test]
    fn migrasi_jadwal_lama_menjadi_milik_mariadb() {
        let dir = crate::testutil::tempdir_aman();
        let mut state = crate::state::State {
            backup_terakhir_detik: Some(1_700_000_000),
            backup_terakhir_coba_detik: Some(1_700_000_500),
            backup_gagal_terakhir: Some("psql tidak ada".to_string()),
            ..Default::default()
        };
        state.settings.backup_interval_hours = 6;

        state.sanitize();

        assert_eq!(
            state.backup_terakhir_per_mesin.get("mysql").copied(),
            Some(1_700_000_000),
            "jadwal lama harus jadi milik MariaDB"
        );
        assert_eq!(
            state.backup_coba_per_mesin.get("mysql").copied(),
            Some(1_700_000_500)
        );
        assert_eq!(
            state
                .backup_gagal_per_mesin
                .get("mysql")
                .map(String::as_str),
            Some("psql tidak ada")
        );
        assert!(
            !state.backup_terakhir_per_mesin.contains_key("postgres"),
            "PostgreSQL belum pernah jalan, jadi belum punya waktu"
        );
        // Bukti jadwalnya tidak mundur: percobaan 1 jam lalu dengan interval 6
        // jam berarti belum waktunya, bukan langsung jalan lagi.
        assert!(
            !crate::backup::perlu_otomatis(
                1_700_000_500 + 60 * 60,
                state.backup_coba_per_mesin.get("mysql").copied(),
                state.settings.backup_interval_hours,
            ),
            "migrasi tidak boleh membuat jadwal MariaDB mundur"
        );
        let _ = dir;
    }

    /// Backup otomatis mencakup PostgreSQL, bukan hanya MariaDB.
    #[cfg(unix)]
    #[test]
    fn backup_otomatis_mencakup_postgres() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine.state_mut().settings.backup_interval_hours = 6;
        // MariaDB: mysqldump tiruan.
        let maria = engine.layout().component_version_dir("mariadb", "10.11.9");
        std::fs::create_dir_all(maria.join("bin")).expect("bin");
        let mysqldump = maria
            .join("bin")
            .join(crate::platform::exe_name("mysqldump"));
        std::fs::write(
            &mysqldump,
            "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --result-file=*) printf '%s' \"$a\" | cut -d= -f2- > \"$(dirname \"$0\")/tujuan.txt\" ;; esac; done\nprintf '%s\\n' 'CREATE TABLE x();' > \"$(cat \"$(dirname \"$0\")/tujuan.txt\")\"\n",
        )
        .expect("mysqldump");
        std::fs::set_permissions(&mysqldump, std::fs::Permissions::from_mode(0o755)).expect("izin");
        // PostgreSQL: pg_dump tiruan yang menulis penanda selesai.
        let pg = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(pg.join("bin")).expect("bin");
        let pgdump = pg.join("bin").join(crate::platform::exe_name("pg_dump"));
        std::fs::write(
            &pgdump,
            "#!/bin/sh\ntujuan=\"\"\nfor a in \"$@\"; do case \"$a\" in --file=*) tujuan=$(printf '%s' \"$a\" | cut -d= -f2-) ;; esac; done\nprintf '%s\\n' '-- PostgreSQL database dump complete' > \"$tujuan\"\n",
        )
        .expect("pg_dump");
        std::fs::set_permissions(&pgdump, std::fs::Permissions::from_mode(0o755)).expect("izin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["10.11.9".to_string()];
            component.active = Some("10.11.9".to_string());
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        engine.rebuild_specs();

        let hasil = engine.backup_otomatis().expect("putaran harus jalan");
        assert!(hasil.is_some(), "harus ada backup yang dibuat");
        let terakhir = engine.state.backup_terakhir_per_mesin.clone();
        assert!(
            terakhir.contains_key("mysql"),
            "MariaDB harus ikut dijadwalkan: {terakhir:?}"
        );
        assert!(
            terakhir.contains_key("postgres"),
            "PostgreSQL harus ikut dijadwalkan: {terakhir:?}"
        );
    }

    /// Satu mesin gagal tidak menghalangi mesin lain.
    #[cfg(unix)]
    #[test]
    fn satu_mesin_gagal_tidak_menghalangi_yang_lain() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine.state_mut().settings.backup_interval_hours = 6;
        // MariaDB terpasang tetapi mysqldump tidak ada: mesin ini gagal, dan
        // ia yang PERTAMA di jalur database_akses.
        let maria = engine.layout().component_version_dir("mariadb", "10.11.9");
        std::fs::create_dir_all(maria.join("bin")).expect("bin");
        // PostgreSQL: pg_dump tiruan yang menulis penanda selesai.
        let pg = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(pg.join("bin")).expect("bin");
        let pgdump = pg.join("bin").join(crate::platform::exe_name("pg_dump"));
        std::fs::write(
            &pgdump,
            "#!/bin/sh\ntujuan=\"\"\nfor a in \"$@\"; do case \"$a\" in --file=*) tujuan=$(printf '%s' \"$a\" | cut -d= -f2-) ;; esac; done\nprintf '%s\\n' '-- PostgreSQL database dump complete' > \"$tujuan\"\n",
        )
        .expect("pg_dump");
        std::fs::set_permissions(&pgdump, std::fs::Permissions::from_mode(0o755)).expect("izin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["10.11.9".to_string()];
            component.active = Some("10.11.9".to_string());
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        engine.rebuild_specs();

        let _ = engine.backup_otomatis();
        assert!(
            engine.state.backup_gagal_per_mesin.contains_key("mysql"),
            "kegagalan MariaDB harus dicatat per mesin: {:?}",
            engine.state.backup_gagal_per_mesin
        );
        assert!(
            engine
                .state
                .backup_terakhir_per_mesin
                .contains_key("postgres"),
            "PostgreSQL harus tetap berjalan walau MariaDB gagal lebih dulu"
        );
    }

    /// Catatan tetap terlihat di snapshot berikutnya, tidak berulang, dan
    /// dibatasi jumlahnya.
    #[test]
    fn catatan_tetap_tampil_tanpa_duplikat() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine
            .state_mut()
            .load_notes
            .push("state.json rusak, cadangan dipakai".to_string());
        for _ in 0..3 {
            engine
                .state_mut()
                .load_notes
                .push("baris yang sama".to_string());
        }
        for nomor in 0..5 {
            engine
                .state_mut()
                .load_notes
                .push(format!("catatan nomor {nomor}"));
        }

        let pertama = engine.snapshot().notes;
        let kedua = engine.snapshot().notes;
        assert!(
            pertama
                .iter()
                .any(|baris| baris.contains("state.json rusak")),
            "catatan keadaan harus tampil: {pertama:?}"
        );
        assert!(
            kedua.iter().any(|baris| baris.contains("state.json rusak")),
            "catatan keadaan harus TETAP tampil di snapshot berikutnya: {kedua:?}"
        );
        let mut unik = kedua.clone();
        unik.sort();
        unik.dedup();
        assert_eq!(
            unik.len(),
            kedua.len(),
            "catatan kembar harus dibuang: {kedua:?}"
        );
        assert_eq!(
            kedua
                .iter()
                .filter(|baris| baris.contains("baris yang sama"))
                .count(),
            1,
            "baris kembar hanya boleh muncul sekali: {kedua:?}"
        );
    }

    /// Sesi panjang tidak menumpuk catatan tanpa batas: yang terbaru
    /// dipertahankan, yang tertua terdorong keluar.
    #[test]
    fn catatan_dibatasi_dua_puluh_terbaru() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nomor in 0..30 {
            engine
                .state_mut()
                .load_notes
                .push(format!("catatan nomor {nomor}"));
        }

        let catatan = engine.snapshot().notes;
        assert!(
            catatan.len() <= 20,
            "catatan harus dibatasi 20 baris, dapat {}",
            catatan.len()
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("catatan nomor 29")),
            "yang terbaru harus ikut tampil: {catatan:?}"
        );
        assert!(
            !catatan
                .iter()
                .any(|baris| baris.contains("catatan nomor 0")),
            "yang paling lama boleh terdorong keluar: {catatan:?}"
        );
        assert!(
            engine.state.load_notes.len() <= 20,
            "state juga tidak boleh tumbuh tanpa batas: {}",
            engine.state.load_notes.len()
        );
    }

    /// Folder yang namanya tidak sah dijelaskan, bukan diabaikan diam-diam.
    #[test]
    fn folder_tidak_sah_dijelaskan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("Blog_Ku")).expect("folder");
        let catatan = engine.putar_log_situs();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("Blog_Ku") && baris.contains("not valid site names")),
            "folder yang dilewati harus disebut beserta sebabnya: {catatan:?}"
        );
        assert!(
            engine.state.sites.is_empty(),
            "perilakunya tidak berubah: tidak ada situs yang dibuat"
        );
    }

    /// Rotasi backup melaporkan berapa berkas yang dihapus, bukan membuang
    /// hasilnya diam-diam.
    #[cfg(unix)]
    #[test]
    fn rotasi_backup_melaporkan_berapa_berkas_dihapus() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().backups()).expect("folder backup");
        for detik in 0..10u64 {
            std::fs::write(
                engine
                    .layout()
                    .backups()
                    .join(format!("mysql-toko-17000000{detik:02}.sql")),
                "CREATE TABLE x();\n",
            )
            .expect("backup lama");
        }
        engine.state_mut().settings.backup_keep = 7;
        // mysqldump tiruan: menulis dump ke --result-file.
        let versi = engine.layout().component_version_dir("mariadb", "10.11.9");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        let dump = versi
            .join("bin")
            .join(crate::platform::exe_name("mysqldump"));
        std::fs::write(
            &dump,
            "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --result-file=*) printf '%s' \"$a\" | cut -d= -f2- > \"$(dirname \"$0\")/tujuan.txt\" ;; esac; done\ntujuan=$(cat \"$(dirname \"$0\")/tujuan.txt\")\nprintf '%s\\n' 'CREATE TABLE x();' > \"$tujuan\"\n",
        )
        .expect("mysqldump");
        std::fs::set_permissions(&dump, std::fs::Permissions::from_mode(0o755)).expect("izin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["10.11.9".to_string()];
            component.active = Some("10.11.9".to_string());
        }
        engine.rebuild_specs();

        engine
            .backup_now(backup::ENGINE, "toko")
            .expect("backup harus berhasil");
        let catatan = engine.state.load_notes.join("\n");
        assert!(
            catatan.contains("4 old backup file(s) were removed by rotation"),
            "rotasi harus melaporkan jumlah yang dihapus: {catatan}"
        );
        assert!(
            catatan.contains("the 7 newest are kept"),
            "kebijakan yang berlaku disebut: {catatan}"
        );
    }

    /// Kalau rotasi gagal, itu juga dicatat: pengguna tidak boleh mengira
    /// folder backup sudah dipangkas.
    #[test]
    fn rotasi_backup_yang_gagal_dicatat() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().backups()).expect("folder backup");
        std::fs::write(backup::manifest_path(&engine.layout().backups()), "{rusak")
            .expect("manifest rusak");

        engine.catat_rotasi_backup(backup::ENGINE);
        let catatan = engine.state.load_notes.join("\n");
        assert!(
            catatan.contains("old backups were not rotated"),
            "kegagalan rotasi harus tercatat: {catatan}"
        );
    }

    /// Log kecil tidak disentuh, dan situs tanpa log tidak menghasilkan catatan.
    #[test]
    fn log_kecil_tidak_diputar() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine
            .state_mut()
            .sites
            .insert("blog".to_string(), crate::state::SiteState::default());
        std::fs::create_dir_all(engine.layout().logs()).expect("folder logs");
        let log = engine.layout().logs().join("blog-access.log");
        std::fs::write(&log, b"kecil").expect("log kecil");

        assert!(
            engine.putar_log_situs().is_empty(),
            "tidak ada yang diputar"
        );
        assert!(log.exists());
    }

    /// Catatan penggantian pg_hba TIDAK disusun oleh catatan startup: ia
    /// hanya lahir di tempat penggantian benar-benar terjadi. Uji ini merah
    /// kalau catatannya kembali disusun lebih dulu, karena catatan itu bisa
    /// muncul padahal penggantiannya belum pernah berjalan.
    #[test]
    fn catatan_start_tidak_menyusun_penggantian_pg_hba() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        std::fs::write(
            crate::postgres::hba_path(&data),
            format!(
                "{}host all all 10.1.2.0/24 scram-sha-256\n",
                crate::postgres::isi_pg_hba()
            ),
        )
        .expect("hba");

        let catatan = engine.catatan_postgres_start();
        assert!(
            !catatan.iter().any(|baris| baris.contains("pg_hba.conf")),
            "catatan startup tidak boleh mengumumkan penggantian yang belum terjadi: {catatan:?}"
        );
    }

    /// Butir 3: kalau penyetelan gagal dan server yang tadinya menyala ikut
    /// berhenti, pesannya harus mengatakan itu. Uji ini merah kalau pesannya
    /// dibiarkan berbunyi seolah database masih jalan.
    #[cfg(unix)]
    #[test]
    fn pesan_menyebut_postgres_dihentikan_saat_penyetelan_gagal() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        klaster_postgres_lama(&mut engine);
        let (_server, _pid) = server_postgres_tiruan(
            &mut engine,
            "#!/bin/sh\necho 'FATAL: password authentication failed' >&2\nexit 1\n",
        );
        // Server sudah menyala sebelum penyetelan: keadaan yang membuat
        // penghentian itu berarti bagi pengguna.
        engine
            .manager
            .start(crate::postgres::ID)
            .expect("server harus menyala");
        assert!(
            engine
                .manager
                .status(crate::postgres::ID)
                .map(|status| status.running)
                .unwrap_or(false),
            "server harus benar-benar berjalan sebelum uji ini berarti"
        );

        let pesan = engine
            .pastikan_postgres_berkata_sandi()
            .expect_err("harus gagal")
            .to_string();
        assert!(
            pesan.contains("PostgreSQL is stopped now"),
            "pesan harus menyebut PostgreSQL berhenti: {pesan}"
        );
        assert!(
            !engine
                .manager
                .status(crate::postgres::ID)
                .map(|status| status.running)
                .unwrap_or(false),
            "server harus benar-benar berhenti"
        );
    }

    /// Butir 1: berkas sandi 0 byte berarti BELUM punya sandi. Dulu is_file()
    /// membuat klaster seperti itu dianggap selesai, dan setiap sambungan
    /// gagal autentikasi.
    #[cfg(unix)]
    #[test]
    fn berkas_sandi_kosong_memicu_penyetelan_sandi() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        klaster_postgres_lama(&mut engine);
        // pg_hba sudah benar, tetapi berkas sandi ada dan kosong.
        let sandi_path = crate::postgres::superuser_password_path(engine.layout());
        std::fs::create_dir_all(sandi_path.parent().expect("folder")).expect("folder");
        std::fs::write(&sandi_path, "").expect("berkas kosong");
        std::fs::write(
            crate::postgres::hba_path(&crate::postgres::datadir(engine.layout())),
            crate::postgres::isi_pg_hba(),
        )
        .expect("hba");
        let (_server, _pid) = server_postgres_tiruan(&mut engine, "#!/bin/sh\nexit 0\n");

        engine
            .pastikan_postgres_berkata_sandi()
            .expect("harus menyetel sandi");
        let isi = std::fs::read_to_string(&sandi_path).expect("berkas sandi");
        assert!(
            !isi.trim().is_empty(),
            "berkas sandi 0 byte harus diisi sandi baru, bukan dianggap selesai"
        );
    }

    /// Butir 2: sandi tersimpan yang ditolak server harus diperbaiki. Server
    /// menerima ALTER ROLE tetapi menolak SELECT 1 pada percobaan pertama;
    /// percobaan kedua memakai sandi baru dan berhasil.
    #[cfg(unix)]
    #[test]
    fn sandi_tersimpan_yang_ditolak_diganti_dengan_yang_baru() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        klaster_postgres_lama(&mut engine);
        // pg_hba masih trust (klaster lama), jadi penyetelan sandi memang
        // perlu dijalankan; sandi tersimpan ada, tetapi server menolaknya.
        let sandi_path = crate::postgres::superuser_password_path(engine.layout());
        std::fs::create_dir_all(sandi_path.parent().expect("folder")).expect("folder");
        std::fs::write(&sandi_path, "sandi-lama-yang-ditolak").expect("sandi lama");
        // psql tiruan: SELECT 1 pertama ditolak, sesudahnya diterima.
        let (_server, _pid) = server_postgres_tiruan(
            &mut engine,
            "#!/bin/sh\ncase \"$*\" in\n  *\"SELECT 1\"*)\n    n=$(cat \"$0.n\" 2>/dev/null || echo 0)\n    echo $((n+1)) > \"$0.n\"\n    if [ \"$n\" = \"0\" ]; then echo 'FATAL: password authentication failed' >&2; exit 1; fi\n    ;;\nesac\nexit 0\n",
        );

        engine
            .pastikan_postgres_berkata_sandi()
            .expect("percobaan kedua harus berhasil");
        let sesudah = std::fs::read_to_string(&sandi_path).expect("sandi");
        assert_ne!(
            sesudah.trim(),
            "sandi-lama-yang-ditolak",
            "sandi yang ditolak server harus diganti, bukan disimpan"
        );
        assert!(!sesudah.trim().is_empty());
    }

    /// Berkas yang sudah berisi aturan Larasan tidak menghasilkan catatan.
    #[test]
    fn catatan_start_tidak_menyebut_apa_pun_saat_aturan_sudah_benar() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        std::fs::write(
            crate::postgres::hba_path(&data),
            crate::postgres::isi_pg_hba(),
        )
        .expect("hba");

        assert!(
            engine.catatan_postgres_start().is_empty(),
            "tidak ada yang perlu dilaporkan"
        );
    }

    /// Proses yang memakai data folder kita tetapi tidak terbukti sisa Larasan
    /// TIDAK boleh dibunuh, dan keadaannya harus dilaporkan.
    #[cfg(unix)]
    #[test]
    fn server_yatim_yang_tidak_terbukti_dibiarkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        // Program lain (sleep), bukan biner postgres Larasan.
        let mut anak = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("proses uji");
        std::fs::write(
            data.join("postmaster.pid"),
            format!(
                "{}\n{}\n0\n5432\n/tmp\n127.0.0.1\n0\nready\n",
                anak.id(),
                data.display()
            ),
        )
        .expect("postmaster.pid");

        let catatan = engine.catatan_postgres_start();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("not provably a leftover Larasan server")),
            "keadaannya harus dilaporkan: {catatan:?}"
        );
        let masih_hidup = anak
            .try_wait()
            .map(|status| status.is_none())
            .unwrap_or(false);
        assert!(
            masih_hidup,
            "proses yang tidak terbukti tidak boleh dibunuh"
        );
        let _ = anak.kill();
        let _ = anak.wait();
    }

    /// Jendela crash: pg_hba yang masih memuat penanda trust sementara milik
    /// Larasan dipulihkan saat start, sebelum apa pun menyentuh klaster.
    #[test]
    fn sisa_jendela_trust_dipulihkan_saat_start() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let data = klaster_postgres_lama(&mut engine);
        let hba = crate::postgres::hba_path(&data);
        std::fs::write(&hba, crate::postgres::isi_pg_hba_sementara()).expect("hba sementara");
        assert!(crate::postgres::hba_sementara_tertinggal(
            &std::fs::read_to_string(&hba).expect("baca")
        ));

        engine
            .pulihkan_pg_hba_sementara_tertinggal()
            .expect("pemulihan harus berhasil");
        let sesudah = std::fs::read_to_string(&hba).expect("baca");
        assert!(
            crate::postgres::hba_sesuai(&sesudah),
            "pg_hba harus kembali ke aturan Larasan:\n{sesudah}"
        );
        assert!(
            !sesudah.contains("trust"),
            "tidak boleh ada trust:\n{sesudah}"
        );
    }

    /// Catatan lama dipindahkan untuk SEMUA situs saat Start all, bukan hanya
    /// untuk situs yang panelnya dibuka. Uji ini merah kalau migrasi kembali
    /// hanya berjalan saat catatan dibaca.
    #[test]
    fn catatan_lama_semua_situs_dipindahkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("folder situs");
            std::fs::write(
                root.join(crate::sitefiles::NAMA_CATATAN_LAMA),
                format!("catatan {nama}"),
            )
            .expect("catatan lama");
            engine
                .state_mut()
                .sites
                .insert(nama.to_string(), crate::state::SiteState::default());
        }
        // Situs tanpa catatan lama tidak boleh membuat fungsi ini galat.
        engine
            .state_mut()
            .sites
            .insert("kosong".to_string(), crate::state::SiteState::default());

        let dipindah = engine.pindahkan_catatan_lama_semua_situs();
        assert_eq!(dipindah, 2, "dua situs punya catatan lama");
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            assert!(
                !root.join(crate::sitefiles::NAMA_CATATAN_LAMA).exists(),
                "berkas catatan lama tidak boleh tertinggal di folder situs {nama}"
            );
            assert_eq!(
                std::fs::read_to_string(crate::sitefiles::path_catatan(engine.layout(), nama))
                    .expect("catatan baru"),
                format!("catatan {nama}")
            );
        }
    }

    #[test]
    fn layanan_postgres_memakai_port_dari_postgresql_conf() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::write(
            versi
                .join("bin")
                .join(crate::platform::exe_name("postgres")),
            "stub",
        )
        .expect("program");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        // Konfigurasi ditulis lebih dulu: spec dibangun dari berkas itu, dan
        // angka di dalamnya yang menjadi port layanan.
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, "#port = 5432\nport = 5433\n").expect("conf");
        engine.rebuild_specs();

        let statuses = engine.service_statuses();
        let postgres = statuses
            .iter()
            .find(|status| status.id == "postgres")
            .expect("postgres harus muncul di blok Services");
        assert_eq!(postgres.ports, vec![5433], "port dari postgresql.conf");
        let port = postgres.port_aktif.clone().expect("port_aktif");
        assert_eq!(port.ports, vec![5433]);
        assert!(port.berkas[0].ends_with("postgresql.conf"));
    }

    /// Konfigurasi yang tidak terbaca membuat portnya "unknown" beserta berkas
    /// yang dicoba, bukan angka karangan.
    #[test]
    fn postgres_tanpa_konfigurasi_menampilkan_port_unknown() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::write(
            versi
                .join("bin")
                .join(crate::platform::exe_name("postgres")),
            "stub",
        )
        .expect("program");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        engine.rebuild_specs();

        let statuses = engine.service_statuses();
        let postgres = statuses
            .iter()
            .find(|status| status.id == "postgres")
            .expect("postgres harus muncul");
        assert!(postgres.ports.is_empty(), "tidak boleh ada port karangan");
        let port = postgres.port_aktif.clone().expect("port_aktif");
        assert_eq!(port.utama(), None);
        assert!(
            port.berkas
                .iter()
                .any(|berkas| berkas.ends_with("postgresql.conf")),
            "berkas yang dicoba harus dilaporkan: {:?}",
            port.berkas
        );
        assert!(port.galat.is_some());
    }

    /// Panel Database menyebut PostgreSQL hanya kalau benar-benar terpasang,
    /// dengan port dari konfigurasinya.
    #[test]
    fn panel_database_menyebut_postgres_dengan_port_konfigurasinya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        assert!(
            !engine
                .snapshot()
                .databases
                .iter()
                .any(|akses| akses.engine == "postgres"),
            "PostgreSQL yang tidak terpasang tidak boleh muncul di panel"
        );
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::write(
            versi
                .join("bin")
                .join(crate::platform::exe_name("postgres")),
            "stub",
        )
        .expect("program");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, "port = 5434\n").expect("conf");

        let databases = engine.snapshot().databases;
        let postgres = databases
            .iter()
            .find(|akses| akses.engine == "postgres")
            .expect("PostgreSQL terpasang harus muncul di panel Database");
        assert_eq!(postgres.port, 5434, "port dari postgresql.conf");
        assert_eq!(postgres.database, "larasan");
        assert_eq!(postgres.user, "larasan");
        assert!(!postgres.ready, "belum dibuat, jadi belum siap");
    }

    /// Membuat database contoh menolak dengan kalimat jelas kalau PostgreSQL
    /// belum terpasang atau belum menyala.
    #[test]
    fn database_contoh_menolak_dengan_alasan_yang_jelas() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let pesan = engine
            .buat_database_postgres()
            .expect_err("tanpa PostgreSQL harus gagal")
            .to_string();
        assert!(pesan.contains("not installed"), "{pesan}");

        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::write(
            versi
                .join("bin")
                .join(crate::platform::exe_name("postgres")),
            "stub",
        )
        .expect("program");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        let conf = crate::postgres::conf_path(engine.layout());
        std::fs::create_dir_all(conf.parent().expect("folder")).expect("folder");
        std::fs::write(&conf, "port = 5434\n").expect("conf");
        let pesan = engine
            .buat_database_postgres()
            .expect_err("PostgreSQL yang berhenti harus menolak")
            .to_string();
        assert!(pesan.contains("Start PostgreSQL first"), "{pesan}");
    }

    /// Pembersihan sisa PostgreSQL versi lama tidak boleh menyentuh data
    /// PostgreSQL yang baru.
    #[test]
    fn pembersihan_sisa_lama_tidak_menghapus_data_postgres_baru() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let data = crate::postgres::datadir(&layout);
        std::fs::create_dir_all(&data).expect("datadir");
        std::fs::write(data.join("PG_VERSION"), "17\n").expect("penanda");
        assert_ne!(
            data,
            layout.data().join("postgres"),
            "data directory baru tidak boleh memakai folder yang dibersihkan"
        );

        crate::cleanup::bersihkan(&layout);

        assert!(
            data.join("PG_VERSION").is_file(),
            "pembersihan sisa lama menghapus data PostgreSQL baru"
        );
    }

    /// Menyiapkan data pengguna yang tidak boleh tersentuh repair: satu situs di
    /// www/, datadir MariaDB, folder backup, dan php.ini milik pengguna.
    fn siapkan_data_pengguna(engine: &Larasan) -> (SidikJari, SidikJari) {
        let www = engine.layout().www();
        let data = engine.layout().data();
        let situs = www.join("toko-online");
        std::fs::create_dir_all(situs.join("public")).expect("situs");
        std::fs::write(situs.join("index.php"), "<?php echo 'halo';").expect("index");
        std::fs::write(situs.join("public").join("app.js"), "console.log(1)").expect("js");
        let datadir = data.join("mysql");
        std::fs::create_dir_all(&datadir).expect("datadir");
        std::fs::write(datadir.join("ibdata1"), "data mysql").expect("ibdata1");
        std::fs::write(datadir.join("toko.frm"), "tabel").expect("frm");
        let backup = data.join("backups");
        std::fs::create_dir_all(&backup).expect("backups");
        std::fs::write(backup.join("mysql-2026-12-18.sql"), "-- dump").expect("dump");
        let php_ini = engine.layout().etc().join("php").join("php.ini");
        std::fs::create_dir_all(php_ini.parent().expect("folder php")).expect("folder php");
        std::fs::write(&php_ini, "memory_limit = 512M\nmax_execution_time = 120\n")
            .expect("php.ini");
        let data_tanpa_state: SidikJari = sidik_jari(&data)
            .into_iter()
            .filter(|(jalur, _)| !jalur.starts_with("state.json"))
            .collect();
        (sidik_jari(&www), data_tanpa_state)
    }

    fn pastikan_data_pengguna_utuh(
        engine: &Larasan,
        www_sebelum: &SidikJari,
        data_sebelum: &SidikJari,
        keadaan: &str,
        php_ini_boleh_disesuaikan: bool,
    ) {
        assert_eq!(
            &sidik_jari(&engine.layout().www()),
            www_sebelum,
            "folder www tidak boleh berubah ({keadaan})"
        );
        // state.json dan cadangannya memang ditulis aplikasi; yang tidak boleh
        // berubah adalah data pengguna di data/ (datadir, backup, secrets).
        // Arsip unduhan di unduhan/ juga bertambah, dan itu memang tujuannya:
        // cache itu yang membuat pemasangan ulang tidak mengunduh 35 MB lagi.
        let semua_sesudah = sidik_jari(&engine.layout().data());
        let data_sesudah: SidikJari = semua_sesudah
            .iter()
            .filter(|(jalur, _)| !jalur.starts_with("state.json"))
            .filter(|(jalur, _)| !jalur.starts_with("unduhan/"))
            .map(|(jalur, ukuran)| (jalur.clone(), *ukuran))
            .collect();
        assert_eq!(
            &data_sesudah, data_sebelum,
            "folder data tidak boleh berubah ({keadaan})"
        );
        // Selain state.json, satu-satunya yang boleh bertambah di data/ adalah
        // cache unduhan. Kalau repair menulis hal lain di sana, uji ini merah.
        let tambahan: Vec<&String> = semua_sesudah
            .iter()
            .filter(|(jalur, _)| !jalur.starts_with("state.json"))
            .filter(|(jalur, _)| !data_sebelum.iter().any(|(lama, _)| lama == jalur))
            .map(|(jalur, _)| jalur)
            .collect();
        assert!(
            tambahan.iter().all(|jalur| jalur.starts_with("unduhan/")),
            "hanya cache unduhan yang boleh bertambah di data/ ({keadaan}): {tambahan:?}"
        );
        let php_ini = std::fs::read_to_string(engine.layout().etc().join("php").join("php.ini"))
            .expect("php.ini");
        // Suntingan pengguna selalu bertahan. Hanya sesudah repair PHP,
        // extension_dir boleh ditambahkan/disesuaikan ke folder ext versi aktif;
        // itu satu-satunya baris yang boleh muncul atau berubah.
        assert!(
            php_ini.contains("memory_limit = 512M") && php_ini.contains("max_execution_time = 120"),
            "suntingan pengguna di php.ini harus bertahan ({keadaan}), isinya: {php_ini}"
        );
        if !php_ini_boleh_disesuaikan {
            assert_eq!(
                php_ini, "memory_limit = 512M\nmax_execution_time = 120\n",
                "php.ini pengguna tidak boleh berubah ({keadaan})"
            );
        } else {
            let tambahan: Vec<&str> = php_ini
                .lines()
                .filter(|baris| {
                    !baris.trim().is_empty()
                        && *baris != "memory_limit = 512M"
                        && *baris != "max_execution_time = 120"
                })
                .collect();
            // Sesudah repair PHP, yang boleh bertambah hanya penyesuaian
            // extension_dir dan ekstensi bawaan Larasan (A-1). Direktif lain
            // milik pengguna tidak boleh tersentuh.
            assert!(
                tambahan.iter().all(|baris| {
                    let trimmed = baris.trim_start();
                    trimmed.starts_with("extension_dir")
                        || trimmed.starts_with("extension=")
                        || trimmed.starts_with(PENANDA_EKSTENSI)
                }),
                "hanya extension_dir dan ekstensi bawaan yang boleh ditambahkan ({keadaan}), isinya: {tambahan:?}"
            );
        }
    }

    fn payload_php() -> Vec<u8> {
        zip_uji(&[
            ("php.exe", "stub php"),
            ("php.ini-development", "; template\nmemory_limit = 128M\n"),
            ("ext/php_openssl.dll", "stub"),
            ("ext/php_mbstring.dll", "stub"),
        ])
    }

    fn komponen_php(payload: &[u8], dir: &std::path::Path) -> crate::catalog::Component {
        let berkas = dir.join("php-uji.zip");
        std::fs::write(&berkas, payload).expect("arsip");
        let checksum = crate::checksum::sha256_file(&berkas).expect("hash");
        let template = crate::catalog::find_template("php").expect("templat php");
        crate::catalog::resolve(&template, "8.4.29", Some(&checksum)).expect("komponen php")
    }

    /// Repair Apache dan PHP tidak boleh menyentuh data pengguna: situs di www/,
    /// datadir MariaDB, backup, dan php.ini. Diuji untuk repair yang berhasil,
    /// dua repair berturut-turut, dan repair yang gagal di tengah.
    #[test]
    fn repair_tidak_menyentuh_folder_situs_dan_data() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let (www_sebelum, data_sebelum) = siapkan_data_pengguna(&engine);

        // Apache: folder versi lama yang tidak lengkap, lalu repair.
        let versi_apache = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi_apache.join("bin")).expect("bin");
        std::fs::create_dir_all(versi_apache.join("conf")).expect("conf");
        std::fs::create_dir_all(versi_apache.join("modules")).expect("modules");
        std::fs::write(versi_apache.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            versi_apache.join("conf").join("httpd.conf"),
            conf_apache_lengkap(),
        )
        .expect("conf");
        std::fs::write(versi_apache.join("modules").join("mod_ssl.so"), "stub").expect("so");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let payload = payload_apache_lengkap();
        let apache = komponen_apache(&payload, dir.path());
        let prepared = crate::download::prepare_component(
            &apache,
            engine.layout(),
            &FetcherUji {
                payload: payload.clone(),
            },
        )
        .expect("siapkan unduhan apache");
        engine
            .repair_prepared(&apache, &prepared)
            .expect("repair apache harus berhasil");
        pastikan_data_pengguna_utuh(&engine, &www_sebelum, &data_sebelum, "repair Apache", false);

        // Dua repair berturut-turut.
        let payload_lagi = payload_apache_lengkap();
        let prepared_lagi = crate::download::prepare_component(
            &apache,
            engine.layout(),
            &FetcherUji {
                payload: payload_lagi,
            },
        )
        .expect("siapkan unduhan kedua");
        engine
            .repair_prepared(&apache, &prepared_lagi)
            .expect("repair apache kedua harus berhasil");
        pastikan_data_pengguna_utuh(
            &engine,
            &www_sebelum,
            &data_sebelum,
            "repair Apache dua kali",
            false,
        );

        // PHP: repair dengan paket lengkap.
        let versi_php = engine.layout().component_version_dir("php", "8.4.29");
        std::fs::create_dir_all(versi_php.join("ext")).expect("ext php");
        std::fs::write(versi_php.join("php.exe"), "stub lama").expect("php exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("php".to_string())
                .or_default();
            component.versions = vec!["8.4.29".to_string()];
            component.active = Some("8.4.29".to_string());
        }
        let payload_php = payload_php();
        let php = komponen_php(&payload_php, dir.path());
        let prepared_php = crate::download::prepare_component(
            &php,
            engine.layout(),
            &FetcherUji {
                payload: payload_php,
            },
        )
        .expect("siapkan unduhan php");
        engine
            .repair_prepared(&php, &prepared_php)
            .expect("repair php harus berhasil");
        pastikan_data_pengguna_utuh(&engine, &www_sebelum, &data_sebelum, "repair PHP", true);
        // php.ini milik pengguna tetap dipakai, hanya extension_dir yang
        // menyesuaikan ke folder ext versi aktif.
        let php_ini = std::fs::read_to_string(engine.layout().etc().join("php").join("php.ini"))
            .expect("php.ini");
        assert!(
            php_ini.contains("memory_limit = 512M"),
            "suntingan pengguna di php.ini harus bertahan, isinya: {php_ini}"
        );

        // Repair yang gagal di tengah.
        let prepared_rusak = crate::download::Prepared {
            path: dir.path().join("tidak-ada.zip"),
            file_name: "tidak-ada.zip".to_string(),
            checksum: "00".to_string(),
            url: String::new(),
        };
        engine
            .repair_prepared(&php, &prepared_rusak)
            .expect_err("repair harus gagal");
        pastikan_data_pengguna_utuh(
            &engine,
            &www_sebelum,
            &data_sebelum,
            "repair PHP yang gagal",
            true,
        );
    }

    /// B-22: mengubah port MySQL menyunting my.ini di tempat. Komentar dan
    /// max_connections pengguna harus tetap ada, dan hanya satu direktif port
    /// yang aktif di tiap bagian.
    #[test]
    fn b22_port_mysql_baru_menyunting_my_ini_di_tempat() {
        let isi = "# suntingan saya, jangan dibuang\n[mysqld]\nbasedir=\"C:/larasan/bin/mariadb/11.4.4\"\ndatadir=\"C:/larasan/data/mysql\"\nport=3306\nmax_connections=500\n\n[client]\nport=3306\nhost=127.0.0.1\n";
        let baru = sesuaikan_port_mysql(isi, 3307).expect("my.ini dengan [mysqld]");
        assert!(baru.contains("# suntingan saya, jangan dibuang"), "{baru}");
        assert!(baru.contains("max_connections=500"), "{baru}");
        assert!(baru.contains("datadir=\"C:/larasan/data/mysql\""), "{baru}");
        assert!(baru.contains("port=3307"), "{baru}");
        assert!(!baru.contains("port=3306\n"), "{baru}");
        // Satu direktif port aktif di [mysqld] dan satu di [client].
        let aktif: Vec<&str> = baru
            .lines()
            .map(|baris| baris.trim())
            .filter(|baris| baris.starts_with("port="))
            .collect();
        assert_eq!(aktif, vec!["port=3307", "port=3307"], "isi: {baru}");
        // Jumlah baris tidak berubah: tidak ada baris yang hilang.
        assert_eq!(isi.lines().count(), baru.lines().count(), "{baru}");
    }

    /// Direktif port ganda: hanya satu yang aktif, sisanya dikomentari, bukan
    /// dihapus.
    #[test]
    fn b22_port_ganda_dikomentari_bukan_dihapus() {
        let isi = "[mysqld]\nport=3306\nport=3306\nmax_connections=200\n";
        let baru = sesuaikan_port_mysql(isi, 3310).expect("my.ini");
        assert!(baru.contains("port=3310"), "{baru}");
        assert!(baru.contains("# port=3306"), "{baru}");
        assert!(baru.contains("max_connections=200"), "{baru}");
        assert_eq!(
            baru.lines().filter(|b| b.trim() == "port=3310").count(),
            1,
            "{baru}"
        );
    }

    /// Berkas tanpa bagian [mysqld] bukan my.ini yang aman disunting: jangan
    /// ditulis ulang, cukup dilaporkan.
    #[test]
    fn b22_berkas_tanpa_bagian_mysqld_tidak_ditulis_ulang() {
        assert!(sesuaikan_port_mysql("[client]\nport=3306\n", 3307).is_none());
        assert!(sesuaikan_port_mysql("", 3307).is_none());
    }

    /// Penanda port yang dipakai pemeriksaan harus menerima spasi di sekitar
    /// "=", karena berkas hasil suntingan tangan boleh menulis "port = 3307".
    #[test]
    fn b22_penanda_port_menerima_spasi() {
        assert!(memakai_port("[mysqld]\nport=3307\n", 3307));
        assert!(memakai_port("[mysqld]\nport = 3307\n", 3307));
        assert!(!memakai_port("[mysqld]\nport=3306\n", 3307));
        assert!(!memakai_port("# port=3307\n", 3307));
    }

    /// Uji ujung ke ujung: port MySQL berubah, my.ini pengguna tetap utuh
    /// kecuali direktif port.
    #[test]
    fn b22_rewrite_configs_mempertahankan_isi_my_ini() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let my_ini = engine.layout().etc().join("mysql").join("my.ini");
        std::fs::create_dir_all(my_ini.parent().expect("folder")).expect("folder");
        let lama = "# catatan pengguna\n[mysqld]\ndatadir=\"C:/larasan/data/mysql\"\nport=3306\nmax_connections=500\n";
        std::fs::write(&my_ini, lama).expect("my.ini");
        let versi = engine.layout().component_version_dir("mariadb", "11.4.4");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::write(versi.join("bin").join("mysqld.exe"), "stub").expect("exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.4".to_string()];
            component.active = Some("11.4.4".to_string());
        }
        // Aturan: uji harus memanggil jalur yang benar-benar dijalankan
        // aplikasi. Port diubah lewat apply_settings, bukan dengan menulis
        // state atau memanggil rewrite_configs langsung.
        let mut settings = engine.settings().clone();
        settings.mysql_port = 3307;
        engine.apply_settings(settings).expect("ubah port");
        let baru = std::fs::read_to_string(&my_ini).expect("my.ini");
        assert!(baru.contains("# catatan pengguna"), "{baru}");
        assert!(baru.contains("max_connections=500"), "{baru}");
        assert!(baru.contains("port=3307"), "{baru}");
        assert!(!baru.contains("port=3306"), "{baru}");
    }

    /// Memasang versi MariaDB baru hanya menyesuaikan basedir di my.ini;
    /// suntingan pengguna bertahan kata per kata, dan datadir tidak disentuh.
    #[test]
    fn versi_mariadb_baru_hanya_mengubah_basedir() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let my_ini = engine.layout().etc().join("mysql").join("my.ini");
        std::fs::create_dir_all(my_ini.parent().expect("folder")).expect("folder");
        let lama = "# dibuat tangan\n[mysqld]\nbasedir=\"C:/larasan/bin/mariadb/11.4.4\"\ndatadir=\"C:/larasan/data/mysql\"\nport=3307\ninnodb_buffer_pool_size=256M\n";
        std::fs::write(&my_ini, lama).expect("my.ini");
        // Versi baru dipasang dan menjadi aktif.
        let versi_baru = engine.layout().component_version_dir("mariadb", "11.5.2");
        std::fs::create_dir_all(versi_baru.join("bin")).expect("bin");
        std::fs::write(versi_baru.join("bin").join("mariadbd.exe"), "stub").expect("exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.5.2".to_string()];
            component.active = Some("11.5.2".to_string());
        }
        engine.ensure_mysql_conf().expect("my.ini");
        let baru = std::fs::read_to_string(&my_ini).expect("my.ini");
        let baris_lama: Vec<&str> = lama.lines().collect();
        let baris_baru: Vec<&str> = baru.lines().collect();
        assert_eq!(
            baris_lama.len(),
            baris_baru.len(),
            "jumlah baris tidak boleh berubah, isinya: {baru}"
        );
        let berbeda: Vec<usize> = (0..baris_lama.len())
            .filter(|i| baris_lama[*i] != baris_baru[*i])
            .collect();
        assert_eq!(
            berbeda,
            vec![2],
            "hanya baris basedir yang boleh berubah, isinya: {baru}"
        );
        let base_baru = engine.layout().config_path(&versi_baru);
        assert!(
            baris_baru[2].contains(&base_baru),
            "basedir harus menunjuk folder versi baru, isinya: {}",
            baris_baru[2]
        );
        assert!(
            baru.contains("datadir=\"C:/larasan/data/mysql\""),
            "datadir tidak boleh disentuh, isinya: {baru}"
        );
        assert!(baru.contains("innodb_buffer_pool_size=256M"));
    }

    /// my.ini tanpa basedir tetap utuh seluruhnya: direktif tidak ditambahkan.
    #[test]
    fn my_ini_tanpa_basedir_tidak_diubah() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let my_ini = engine.layout().etc().join("mysql").join("my.ini");
        std::fs::create_dir_all(my_ini.parent().expect("folder")).expect("folder");
        let lama = "[mysqld]\ndatadir=\"C:/larasan/data/mysql\"\nport=3307\n";
        std::fs::write(&my_ini, lama).expect("my.ini");
        let versi_baru = engine.layout().component_version_dir("mariadb", "11.5.2");
        std::fs::create_dir_all(versi_baru.join("bin")).expect("bin");
        std::fs::write(versi_baru.join("bin").join("mariadbd.exe"), "stub").expect("exe");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.5.2".to_string()];
            component.active = Some("11.5.2".to_string());
        }
        engine.ensure_mysql_conf().expect("my.ini");
        assert_eq!(
            std::fs::read_to_string(&my_ini).expect("my.ini"),
            lama,
            "my.ini tanpa basedir harus tetap sama persis"
        );
    }

    /// Komponen yang memang tidak punya konfigurasi tidak dilaporkan sebagai
    /// kegagalan penyiapan konfigurasi.
    #[test]
    fn komponen_tanpa_konfigurasi_bukan_kegagalan() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        assert!(engine.siapkan_konfigurasi("ngrok").is_none());
        assert!(engine.siapkan_konfigurasi("mkcert").is_none());
        assert!(engine.siapkan_konfigurasi("composer").is_none());
        assert!(engine.siapkan_konfigurasi("phpmyadmin").is_none());
    }

    /// Conf terkelola yang dipakai ulang juga harus loopback. Dulu hanya
    /// berkas Include yang diperiksa, jadi satu baris suntingan tangan di
    /// httpd.conf membuat Apache mengikat semua antarmuka tanpa catatan.
    #[test]
    fn conf_terkelola_yang_dipakai_ulang_dipaksa_loopback() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        for (nama, berkas) in MODUL_WAJIB {
            std::fs::write(versi.join("modules").join(berkas), "stub").expect("so");
            let _ = nama;
        }
        std::fs::write(versi.join("conf").join("httpd.conf"), conf_apache_lengkap())
            .expect("conf vendor");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        // Conf terkelola dibuat dulu, lalu satu baris disunting tangan.
        let target = engine.ensure_apache_conf().expect("conf");
        let isi = std::fs::read_to_string(&target).expect("conf");
        let disunting = isi.replace("Listen 127.0.0.1:80", "Listen 0.0.0.0:80");
        assert_ne!(isi, disunting, "conf harus memuat Listen loopback");
        std::fs::write(&target, disunting).expect("suntingan");
        engine.ensure_apache_conf().expect("conf kedua");
        let sesudah = std::fs::read_to_string(&target).expect("conf");
        assert!(
            !sesudah.contains("0.0.0.0"),
            "Listen di conf terkelola harus dikembalikan ke loopback, isinya: {sesudah}"
        );
    }

    /// Include berbentuk folder harus ditelusuri, bukan dilewati diam-diam.
    #[test]
    fn include_berbentuk_folder_ditelusuri() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::create_dir_all(versi.join("conf").join("extra")).expect("extra");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\nInclude conf/extra\n",
        )
        .expect("conf");
        std::fs::write(
            versi.join("conf").join("extra").join("httpd-ssl.conf"),
            "Listen 443\nSSLEngine on\n",
        )
        .expect("ssl");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        engine.ensure_apache_conf().expect("conf");
        let ssl = std::fs::read_to_string(versi.join("conf").join("extra").join("httpd-ssl.conf"))
            .expect("ssl");
        assert!(
            ssl.contains("Listen 127.0.0.1:443"),
            "Include berbentuk folder harus ditelusuri, isinya: {ssl}"
        );
    }

    /// Crash di antara dua rename penukaran: saat aplikasi dibuka, folder versi
    /// yang tertinggal di `.lama-*` dikembalikan lebih dulu, jadi pengguna tidak
    /// melihat "has no bin/httpd.exe" padahal salinannya ada.
    #[test]
    fn cadangan_dipulihkan_saat_aplikasi_dibuka() {
        let dir = crate::testutil::tempdir_aman();
        {
            // Menyiapkan keadaan crash tanpa lewat engine: folder versi sudah
            // pindah ke cadangan, folder baru belum masuk.
            let layout = crate::paths::Layout::new(dir.path());
            layout.ensure().expect("folder");
            let mut state = crate::state::State::default();
            state.settings.hosts_path = Some(dir.path().join("hosts-uji"));
            state.set_active("apache", "2.4.72-261209");
            state.save(&layout.state_file()).expect("state");
            let versi = layout.component_version_dir("apache", "2.4.72-261209");
            let cadangan = versi
                .parent()
                .expect("induk")
                .join(".lama-apache-2.4.72-261209");
            std::fs::create_dir_all(cadangan.join("bin")).expect("bin");
            std::fs::create_dir_all(cadangan.join("modules")).expect("modules");
            std::fs::create_dir_all(cadangan.join("conf")).expect("conf");
            std::fs::write(cadangan.join("bin").join("httpd.exe"), "stub").expect("exe");
            std::fs::write(cadangan.join("modules").join("mod_ssl.so"), "stub").expect("so");
            std::fs::write(
                cadangan.join("conf").join("httpd.conf"),
                conf_apache_lengkap(),
            )
            .expect("conf");
            assert!(
                !versi.exists(),
                "folder versi harus hilang dalam keadaan ini"
            );
        }
        // Aplikasi dibuka seperti biasa.
        crate::testutil::loloskan_penjaga();
        let engine = Larasan::open(crate::paths::Layout::new(dir.path())).expect("buka engine");
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        assert!(
            versi.join("bin").join("httpd.exe").is_file(),
            "folder versi harus dipulihkan saat aplikasi dibuka"
        );
        assert!(
            !versi
                .parent()
                .expect("induk")
                .join(".lama-apache-2.4.72-261209")
                .exists(),
            "cadangan tidak boleh tertinggal sesudah dipulihkan"
        );
        let catatan = engine.state().load_notes.join(" ");
        assert!(
            catatan.contains("Restored the version folder of apache 2.4.72-261209"),
            "pemulihan harus dilaporkan ke pengguna, catatannya: {catatan}"
        );
        assert!(
            !matches!(
                engine.periksa_apache(),
                ApacheSiap::TidakBisaDiperbaiki { .. }
            ),
            "sesudah dipulihkan Apache tidak boleh terbaca sebagai tidak bisa diperbaiki"
        );
    }

    /// Folder sisa pembuatan situs yang terputus: tidak didaftar sebagai situs,
    /// tidak ditulis ke vhost atau hosts, dilaporkan ke pengguna, dan bisa
    /// dilanjutkan dengan nama yang sama.
    #[test]
    fn situs_setengah_jadi_tidak_didaftar_dan_bisa_dilanjutkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let sisa = engine.layout().www().join(".creating-toko");
        std::fs::create_dir_all(&sisa).expect("sisa");
        std::fs::write(sisa.join("index.php"), "<?php echo 1;").expect("index");

        // Catatan untuk pengguna menyebut folder dan dua jalan keluarnya.
        let catatan = engine
            .catatan_situs_setengah_jadi()
            .expect("harus ada catatan");
        assert!(
            catatan.contains("www/.creating-toko") && catatan.contains("not served"),
            "catatan harus menyebut folder dan bahwa situs tidak dilayani, isinya: {catatan}"
        );
        assert!(
            catatan.contains("Create the site again"),
            "catatan harus menawarkan melanjutkan, isinya: {catatan}"
        );

        // Tidak didaftar sebagai situs dan tidak ditulis ke vhost/hosts.
        engine.sync_sites().expect("sync");
        let vhosts = engine.layout().vhost_dir();
        let ada_toko = std::fs::read_dir(&vhosts)
            .map(|isi| {
                isi.flatten()
                    .any(|item| item.file_name().to_string_lossy().contains("toko"))
            })
            .unwrap_or(false);
        assert!(
            !ada_toko,
            "folder .creating-* tidak boleh menghasilkan vhost, isi: {:?}",
            std::fs::read_dir(&vhosts).map(|isi| isi
                .flatten()
                .map(|item| item.file_name().to_string_lossy().to_string())
                .collect::<Vec<_>>())
        );
        assert!(
            engine
                .snapshot()
                .sites
                .iter()
                .all(|situs| situs.name != "toko"),
            "folder .creating-* tidak boleh muncul sebagai situs"
        );

        // Dilanjutkan: membuat situs dengan nama yang sama membersihkan sisa dan
        // menghasilkan folder akhir hanya di akhir.
        let plan = engine
            .quick_app(
                crate::quicksite::QuickAppKind::Blank,
                "toko",
                None,
                &FetcherGagal::default(),
            )
            .expect("pembuatan situs harus berhasil");
        assert_eq!(plan.dir, engine.layout().www().join("toko"));
        assert!(!sisa.exists(), "sisa .creating-* harus dibersihkan");
        assert!(plan.dir.is_dir(), "folder situs akhir harus ada");
        assert!(engine.catatan_situs_setengah_jadi().is_none());
    }

    /// Fetcher yang selalu gagal dan menghitung panggilannya, untuk membuktikan
    /// pemulihan cadangan tidak butuh jaringan.
    #[derive(Default)]
    struct FetcherGagal {
        dipanggil: std::cell::Cell<usize>,
    }

    impl crate::download::Fetcher for FetcherGagal {
        fn fetch(&self, url: &str, dest: &std::path::Path) -> crate::error::Result<()> {
            self.dipanggil.set(self.dipanggil.get() + 1);
            Err(crate::error::Error::io(
                dest,
                std::io::Error::other(format!("offline: {url}")),
            ))
        }
        fn fetch_text(&self, url: &str) -> crate::error::Result<String> {
            self.dipanggil.set(self.dipanggil.get() + 1);
            Err(crate::error::Error::msg(format!("offline: {url}")))
        }
    }

    /// Pengguna yang offline: cadangan sisa penukaran dipulihkan tanpa satu pun
    /// permintaan jaringan, dan Apache kembali sehat tanpa mengunduh apa pun.
    #[test]
    fn cadangan_dipulihkan_tanpa_jaringan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi_nama = "2.4.72-261209";
        let versi = engine.layout().component_version_dir("apache", versi_nama);
        let induk = versi.parent().expect("induk").to_path_buf();
        let cadangan = induk.join(format!(".lama-apache-{versi_nama}"));
        std::fs::create_dir_all(cadangan.join("bin")).expect("bin");
        std::fs::create_dir_all(cadangan.join("conf")).expect("conf");
        std::fs::create_dir_all(cadangan.join("modules")).expect("modules");
        std::fs::write(cadangan.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            cadangan.join("conf").join("httpd.conf"),
            conf_apache_lengkap(),
        )
        .expect("conf");
        for (_, berkas) in MODUL_WAJIB {
            std::fs::write(cadangan.join("modules").join(berkas), "stub").expect("so");
        }
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec![versi_nama.to_string()];
            component.active = Some(versi_nama.to_string());
        }
        let fetcher = FetcherGagal::default();
        let catatan = engine
            .siapkan_apache(&fetcher)
            .expect("pemulihan lokal tidak boleh menuntut jaringan");
        assert_eq!(
            fetcher.dipanggil.get(),
            0,
            "tidak boleh ada satu pun permintaan jaringan"
        );
        let catatan = catatan.expect("harus ada catatan pemulihan");
        assert!(
            catatan.contains("restored from the backup"),
            "catatan harus menyebut pemulihan cadangan, isinya: {catatan}"
        );
        assert!(versi.join("bin").join("httpd.exe").is_file());
        assert!(!cadangan.exists(), "cadangan tidak boleh tertinggal");
        assert!(matches!(engine.periksa_apache(), ApacheSiap::Siap));
    }

    /// Include ke berkas di luar folder aplikasi ditolak dan dilaporkan, bukan
    /// ditulis ulang (dan bukan diganti ACL-nya).
    #[test]
    fn include_di_luar_folder_aplikasi_ditolak_dan_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        // Berkas di luar folder aplikasi: tempdir kedua, bukan folder aplikasi.
        let di_luar = crate::testutil::tempdir_aman();
        let luar = di_luar.path().join("luar.conf");
        std::fs::write(&luar, "Listen 443\n").expect("luar");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            format!(
                "ServerRoot \"C:/Apache24\"\nListen 80\nInclude \"{}\"\n",
                luar.display()
            ),
        )
        .expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let err = engine.ensure_apache_conf().expect_err("harus ditolak");
        let pesan = format!("{err}");
        assert!(
            pesan.contains("outside the Larasan folder") && pesan.contains("luar.conf"),
            "galat harus menyebut berkas di luar folder aplikasi, isinya: {pesan}"
        );
        assert_eq!(
            std::fs::read_to_string(&luar).expect("luar"),
            "Listen 443\n",
            "berkas di luar folder aplikasi tidak boleh diubah"
        );
    }

    /// Conf vendor yang hilang bukan "Apache tidak terpasang": repair
    /// mengembalikan berkas itu, jadi keadaannya harus terbaca sebagai perlu
    /// perbaikan.
    #[test]
    fn conf_vendor_yang_hilang_terbaca_sebagai_perlu_perbaikan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        match engine.periksa_apache() {
            ApacheSiap::PerluPerbaikan { .. } => {}
            lain => panic!("conf vendor yang hilang harus perlu perbaikan, bukan {lain:?}"),
        }
    }

    /// Conf vendor yang kosong tidak boleh dianggap siap: httpd berhenti pada
    /// baris pertama yang memuat modul, dan berkas modulnya ada sehingga
    /// pemeriksaan modul hilang tidak menangkapnya.
    #[test]
    fn conf_vendor_tanpa_loadmodule_terbaca_sebagai_perlu_perbaikan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        std::fs::write(versi.join("conf").join("httpd.conf"), "").expect("conf kosong");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        match engine.periksa_apache() {
            ApacheSiap::PerluPerbaikan { modul_hilang, .. } => {
                assert!(
                    modul_hilang
                        .iter()
                        .any(|item| item.contains("not loaded by httpd.conf")),
                    "galat harus menyebut modul wajib yang tidak dimuat, isinya: {modul_hilang:?}"
                );
            }
            lain => panic!("conf tanpa LoadModule harus perlu perbaikan, bukan {lain:?}"),
        }
    }

    /// Repair pada instalasi sehat tidak memasang ulang apa pun.
    #[test]
    fn repair_pada_apache_sehat_tidak_memasang_ulang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        let mut conf = String::from("ServerRoot \"C:/Apache24\"\nListen 80\n");
        for (nama, berkas) in MODUL_WAJIB {
            std::fs::write(versi.join("modules").join(berkas), "stub").expect("so");
            conf.push_str(&format!("LoadModule {nama} modules/{berkas}\n"));
        }
        std::fs::write(versi.join("conf").join("httpd.conf"), conf).expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        assert!(matches!(engine.periksa_apache(), ApacheSiap::Siap));
        let pesan = engine
            .apache_sudah_lengkap()
            .expect("Apache sehat harus punya pesan 'sudah lengkap'");
        assert!(
            pesan.contains("already complete") && pesan.contains("nothing was reinstalled"),
            "pesannya harus jelas bahwa tidak ada yang dipasang ulang, isinya: {pesan}"
        );
        // Folder tidak berubah: tidak ada pemasangan ulang yang terjadi.
        assert_eq!(
            std::fs::read_to_string(versi.join("bin").join("httpd.exe")).expect("exe"),
            "stub"
        );
        assert!(sisa_folder_sementara(&versi).is_empty());
    }

    /// Include bersarang ditelusuri setiap kali, bukan hanya kalau berkas
    /// induknya berubah: berkas induk yang sudah loopback tetap bisa memuat
    /// berkas anak yang baru disunting.
    #[test]
    fn include_bersarang_ditelusuri_walau_induknya_tidak_berubah() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::create_dir_all(versi.join("conf").join("extra")).expect("extra");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\nInclude conf/extra/httpd-ssl.conf\n",
        )
        .expect("conf");
        // Berkas induk sudah loopback: tidak ada yang perlu diubah di sini.
        std::fs::write(
            versi.join("conf").join("extra").join("httpd-ssl.conf"),
            "Listen 127.0.0.1:443\nInclude conf/extra/anak.conf\n",
        )
        .expect("ssl");
        std::fs::write(
            versi.join("conf").join("extra").join("anak.conf"),
            "listen 8443\n",
        )
        .expect("anak");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        engine.ensure_apache_conf().expect("conf");
        let anak = std::fs::read_to_string(versi.join("conf").join("extra").join("anak.conf"))
            .expect("anak");
        assert!(
            anak.contains("Listen 127.0.0.1:8443"),
            "Listen huruf kecil di berkas anak harus diubah ke loopback, isinya: {anak}"
        );
    }

    /// Berkas include yang tidak bisa ditulis ulang tidak boleh lolos: Start
    /// ditolak dengan pesan yang menyebut berkas dan barisnya.
    #[cfg(unix)]
    #[test]
    fn listen_yang_tidak_bisa_ditulis_menolak_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        let extra = versi.join("conf").join("extra");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::create_dir_all(&extra).expect("extra");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(versi.join("modules").join("mod_ssl.so"), "stub").expect("so");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\nInclude conf/extra/httpd-ssl.conf\n",
        )
        .expect("conf");
        std::fs::write(extra.join("httpd-ssl.conf"), "Listen 443\n").expect("ssl");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let semula = std::fs::metadata(&extra).expect("metadata").permissions();
        std::fs::set_permissions(&extra, std::fs::Permissions::from_mode(0o555))
            .expect("kunci folder");
        // Kalau lingkungan ini tetap mengizinkan tulis (mis. berjalan sebagai
        // root), pemeriksaan ini tidak bisa dibuktikan di sini.
        let bisa_tulis = std::fs::write(extra.join("coba-tulis"), "x").is_ok();
        let hasil = engine.ensure_apache_conf();
        let _ = std::fs::remove_file(extra.join("coba-tulis"));
        std::fs::set_permissions(&extra, semula).expect("buka folder");
        if bisa_tulis {
            eprintln!("dilewati: folder masih bisa ditulis di lingkungan ini");
            return;
        }
        let pesan = format!("{}", hasil.expect_err("harus menolak"));
        assert!(
            pesan.contains("httpd-ssl.conf:1") && pesan.contains("Listen 443"),
            "galat harus menyebut berkas dan barisnya, isinya: {pesan}"
        );
        assert!(
            pesan.contains("would listen outside this machine"),
            "galat harus menjelaskan akibatnya, isinya: {pesan}"
        );
    }

    /// Berkas include yang diaktifkan pengguna tidak boleh membuat Apache
    /// mendengarkan di luar loopback.
    #[test]
    fn listen_di_berkas_include_diubah_ke_loopback() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf").join("extra")).expect("extra");
        std::fs::create_dir_all(versi.join("modules")).expect("modules");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\nInclude conf/extra/httpd-ssl.conf\n",
        )
        .expect("conf");
        std::fs::write(
            versi.join("conf").join("extra").join("httpd-ssl.conf"),
            "Listen 443\n<VirtualHost *:443>\nSSLEngine on\n</VirtualHost>\n",
        )
        .expect("ssl conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        engine.ensure_apache_conf().expect("conf");
        let ssl = std::fs::read_to_string(versi.join("conf").join("extra").join("httpd-ssl.conf"))
            .expect("ssl conf");
        assert!(
            ssl.contains("Listen 127.0.0.1:443"),
            "Listen di berkas include harus loopback, isinya: {ssl}"
        );
        assert!(
            !ssl.lines().any(|l| l.trim() == "Listen 443"),
            "tidak boleh ada Listen tanpa alamat, isinya: {ssl}"
        );
        assert!(ssl.contains("SSLEngine on"), "isi lain tidak boleh berubah");
    }

    #[test]
    fn paket_apache_tanpa_folder_modules_dilaporkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let versi = engine
            .layout()
            .component_version_dir("apache", "2.4.72-261209");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        std::fs::create_dir_all(versi.join("conf")).expect("conf");
        std::fs::write(versi.join("bin").join("httpd.exe"), "stub").expect("exe");
        std::fs::write(
            versi.join("conf").join("httpd.conf"),
            "ServerRoot \"C:/Apache24\"\nListen 80\n",
        )
        .expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            component.versions = vec!["2.4.72-261209".to_string()];
            component.active = Some("2.4.72-261209".to_string());
        }
        let err = engine.ensure_apache_conf().expect_err("harus gagal");
        let pesan = format!("{err}");
        assert!(
            pesan.contains("modules"),
            "pesan harus menyebut folder modules, isinya: {pesan}"
        );
    }

    #[test]
    fn snapshot_memuat_service_dan_situs() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        let report = engine.sync_sites().expect("sync");
        assert_eq!(report.sites.len(), 1);
        assert_eq!(report.sites[0].url, "http://blog.test");

        let snapshot = engine.snapshot();
        // Path dibandingkan dalam bentuk kanonik: Windows bisa memberi awalan
        // `\\?\` dan nama panjang di satu sisi, nama pendek 8.3 di sisi lain.
        assert!(
            crate::testutil::sama_path(&snapshot.root, dir.path()),
            "root snapshot {:?} harus menunjuk {:?}",
            snapshot.root,
            dir.path()
        );
        assert!(snapshot
            .notes
            .iter()
            .any(|note| note.contains("not installed")));
        assert!(!snapshot.components.is_empty());
    }

    #[test]
    fn tema_dan_php_sistem_tersimpan_setelah_dibuka_ulang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Folder PHP sistem harus benar-benar berisi php.exe dan php-cgi.exe,
        // dan harus di luar folder Larasan; nilai yang tidak bisa dipakai
        // sekarang ditolak saat menyimpan.
        let luar = crate::testutil::tempdir_aman();
        let php_dir = luar.path().join("php83");
        std::fs::create_dir_all(&php_dir).expect("folder php");
        for program in ["php", "php-cgi"] {
            std::fs::write(php_dir.join(crate::platform::exe_name(program)), "stub").expect("exe");
        }

        let mut settings = engine.settings();
        settings.theme = "dark".to_string();
        settings.system_php_dir = Some(php_dir.clone());
        engine.apply_settings(settings).expect("apply");

        let reopened = Larasan::open(Layout::new(dir.path())).expect("reopen");
        assert_eq!(reopened.settings().theme, "dark");
        let tersimpan = reopened
            .settings()
            .system_php_dir
            .expect("folder PHP sistem harus tersimpan");
        assert!(
            crate::testutil::sama_path(&tersimpan, &php_dir),
            "path tersimpan {tersimpan:?} harus menunjuk {php_dir:?}"
        );

        // Folder yang tidak berisi php-cgi.exe ditolak, bukan disimpan.
        let mut buruk = reopened.settings();
        let kosong = luar.path().join("bukan-php");
        std::fs::create_dir_all(&kosong).expect("folder");
        buruk.system_php_dir = Some(kosong);
        let mut engine = Larasan::open(Layout::new(dir.path())).expect("buka lagi");
        assert!(engine.apply_settings(buruk).is_err());
    }

    #[test]
    fn ganti_berkas_hosts_membersihkan_blok_di_berkas_lama() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        engine.sync_sites().expect("sync");

        let lama = dir.path().join("hosts-uji");
        let isi = std::fs::read_to_string(&lama).expect("berkas hosts lama");
        assert!(
            isi.contains("# >>> larasan ("),
            "prasyarat: blok Larasan beridentitas ada di berkas hosts lama, isinya: {isi:?}"
        );

        let baru = dir.path().join("hosts-baru");
        let mut settings = engine.settings();
        settings.hosts_path = Some(baru.clone());
        engine.apply_settings(settings).expect("apply");

        // B-21: blok Larasan tidak boleh tertinggal di berkas hosts lama.
        let isi = std::fs::read_to_string(&lama).expect("berkas hosts lama");
        assert!(
            !isi.contains(crate::hosts::BEGIN),
            "blok Larasan harus dibersihkan dari berkas hosts lama, isinya: {isi:?}"
        );
        let isi = std::fs::read_to_string(&baru).expect("berkas hosts baru");
        assert!(
            isi.contains("blog.test"),
            "berkas hosts baru harus berisi situs, isinya: {isi:?}"
        );
    }

    #[test]
    fn galat_konfigurasi_nginx_tidak_disamarkan_jadi_tidak_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine.state_mut().settings.web_server = "nginx".to_string();
        // Paket nginx tanpa conf/mime.types: N-26 menolak menyiapkan
        // konfigurasi, dan pesannya harus sampai apa adanya (N-27).
        let vdir = engine.layout().component_version_dir("nginx", "1.29.0");
        std::fs::create_dir_all(vdir.join("conf")).expect("conf");
        std::fs::write(vdir.join("nginx.exe"), "stub").expect("exe");
        std::fs::write(vdir.join("conf").join("nginx.conf"), "http {}\n").expect("conf");
        {
            let component = engine
                .state_mut()
                .components
                .entry("nginx".to_string())
                .or_default();
            component.versions = vec!["1.29.0".to_string()];
            component.active = Some("1.29.0".to_string());
        }

        let snapshot = engine.snapshot();
        let gabungan = snapshot.notes.join(" | ");
        assert!(
            gabungan.contains("mime.types"),
            "pesan N-26 harus sampai: {gabungan}"
        );
        assert!(
            !gabungan.contains("nginx is not installed"),
            "galat konfigurasi tidak boleh disamarkan jadi 'not installed': {gabungan}"
        );
    }

    #[test]
    fn hosts_lama_dipertahankan_kalau_berkas_baru_gagal_ditulis() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        engine.sync_sites().expect("sync");
        let lama = dir.path().join("hosts-uji");
        let isi = std::fs::read_to_string(&lama).expect("berkas hosts lama");
        assert!(isi.contains("# >>> larasan ("), "prasyarat: {isi:?}");

        // Folder vhost dibuat sebagai berkas biasa, supaya penulisan vhost
        // gagal dan sync_sites tidak pernah menulis berkas hosts baru.
        let vhost = engine.layout().vhost_dir();
        std::fs::remove_dir_all(&vhost).expect("hapus folder vhost");
        std::fs::write(&vhost, "bukan folder").expect("berkas");

        let baru = dir.path().join("hosts-baru");
        let mut settings = engine.settings();
        settings.hosts_path = Some(baru);
        assert!(
            engine.apply_settings(settings).is_err(),
            "sync harus gagal karena folder vhost bukan folder"
        );

        let isi = std::fs::read_to_string(&lama).expect("berkas hosts lama");
        assert!(
            isi.contains("# >>> larasan ("),
            "blok lama tidak boleh hilang kalau penggantinya belum ditulis: {isi:?}"
        );
    }

    /// Nginx palsu: dua berkas di folder versi, cukup untuk menyusun spec dan
    /// menyalin berkas pendukung.
    fn nginx_palsu(engine: &mut Larasan, versi: &str, mime: &str) {
        let vdir = engine.layout().component_version_dir("nginx", versi);
        std::fs::create_dir_all(vdir.join("conf")).expect("conf");
        std::fs::write(vdir.join("nginx.exe"), "stub").expect("exe");
        std::fs::write(
            vdir.join("conf").join("nginx.conf"),
            "http { include mime.types; }\n",
        )
        .expect("nginx.conf");
        std::fs::write(vdir.join("conf").join("mime.types"), mime).expect("mime");
        std::fs::write(
            vdir.join("conf").join("fastcgi_params"),
            format!("versi {versi}\n"),
        )
        .expect("fastcgi_params");
        let component = engine
            .state_mut()
            .components
            .entry("nginx".to_string())
            .or_default();
        if !component.versions.iter().any(|item| item == versi) {
            component.versions.push(versi.to_string());
        }
        if component.active.is_none() {
            component.active = Some(versi.to_string());
        }
    }

    #[test]
    fn berkas_pendukung_nginx_mengikuti_versi_tanpa_menimpa_suntingan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine.state_mut().settings.web_server = "nginx".to_string();

        nginx_palsu(&mut engine, "1.27.0", "types { text/html html; }\n");
        let _ = engine.snapshot();
        let target = engine.layout().etc().join("nginx").join("mime.types");
        assert_eq!(
            std::fs::read_to_string(&target).expect("mime.types"),
            "types { text/html html; }\n"
        );
        assert!(
            engine.layout().data().join("nginx-support.json").exists(),
            "hash berkas pendukung harus dicatat"
        );

        // Versi baru membawa mime.types lain: berkas pendukung ikut berganti.
        nginx_palsu(
            &mut engine,
            "1.29.0",
            "types { text/html html; application/wasm wasm; }\n",
        );
        engine
            .switch_version("nginx", "1.29.0")
            .expect("ganti versi");
        let _ = engine.snapshot();
        let isi = std::fs::read_to_string(&target).expect("mime.types");
        assert!(
            isi.contains("application/wasm"),
            "berkas pendukung harus ikut versi baru, isinya: {isi:?}"
        );

        // Suntingan pengguna bertahan walau versi berikutnya dipasang.
        std::fs::write(&target, "types { suntingan pengguna; }\n").expect("sunting");
        nginx_palsu(
            &mut engine,
            "1.31.0",
            "types { text/html html; application/wasm wasm; image/avif avif; }\n",
        );
        engine
            .switch_version("nginx", "1.31.0")
            .expect("ganti versi");
        let _ = engine.snapshot();
        let isi = std::fs::read_to_string(&target).expect("mime.types");
        assert_eq!(
            isi, "types { suntingan pengguna; }\n",
            "suntingan pengguna tidak boleh ditimpa"
        );
    }

    #[test]
    fn ganti_port_menulis_ulang_konfigurasi_mysql() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());

        // MariaDB palsu supaya konfigurasinya bisa dibuat, plus my.ini lama
        // yang masih memakai port bawaan.
        let version_dir = engine.layout().component_version_dir("mariadb", "11.4.14");
        std::fs::create_dir_all(version_dir.join("bin")).expect("mkdir");
        std::fs::write(version_dir.join("bin").join("mysqld.exe"), b"stub").expect("tulis");
        let mut state = engine.state().clone();
        state.set_active("mariadb", "11.4.14");
        engine.restore_state(state).expect("state");

        let mysql_dir = engine.layout().etc().join("mysql");
        std::fs::create_dir_all(&mysql_dir).expect("mkdir");
        std::fs::write(mysql_dir.join("my.ini"), "[mysqld]\nport=3306\n").expect("tulis");

        let mut settings = engine.settings();
        settings.mysql_port = 3310;
        settings.http_port = 8080;
        engine.apply_settings(settings).expect("apply");

        let text = std::fs::read_to_string(mysql_dir.join("my.ini")).expect("baca");
        assert!(
            text.contains("port=3310"),
            "my.ini harus memakai port baru, isinya: {text}"
        );
        assert!(!text.contains("port=3306"));
    }

    #[test]
    fn port_nol_atau_kembar_ditolak_sebelum_disimpan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let before = engine.settings();

        let mut settings = engine.settings();
        settings.http_port = 0;
        assert!(engine.apply_settings(settings).is_err());
        assert_eq!(engine.settings().http_port, before.http_port);

        let mut settings = engine.settings();
        settings.mysql_port = settings.http_port;
        assert!(engine.apply_settings(settings).is_err());
        assert_eq!(engine.settings().mysql_port, before.mysql_port);
    }

    #[test]
    fn pengaturan_tidak_valid_ditolak() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let mut settings = engine.state().settings.clone();
        settings.tld = String::new();
        assert!(engine.apply_settings(settings.clone()).is_err());

        settings.tld = "test".to_string();
        settings.backup_keep = 0;
        assert!(engine.apply_settings(settings.clone()).is_err());

        settings.backup_keep = 3;
        settings.web_server = "lighttpd".to_string();
        assert!(engine.apply_settings(settings).is_err());
    }

    #[test]
    fn pengaturan_valid_tersimpan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let mut settings = engine.state().settings.clone();
        settings.tld = "lokal".to_string();
        settings.http_port = 8080;
        engine.apply_settings(settings).expect("simpan");

        let ulang = Larasan::open(Layout::new(dir.path())).expect("buka ulang");
        assert_eq!(ulang.state().settings.tld, "lokal");
        assert_eq!(ulang.state().settings.http_port, 8080);
    }

    #[test]
    fn situs_dijeda_hilang_dari_hosts() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let toko_root = engine.layout().www().join("toko");
        std::fs::create_dir_all(&toko_root).expect("mkdir");
        std::fs::write(toko_root.join("index.php"), "<?php").expect("index");
        engine.sync_sites().expect("sync");

        let hosts_path = engine.hosts_path().to_path_buf();
        let isi = std::fs::read_to_string(&hosts_path).expect("baca hosts");
        assert!(isi.contains("toko.test"));

        engine.set_site_paused("toko", true).expect("jeda");
        let isi = std::fs::read_to_string(&hosts_path).expect("baca hosts");
        assert!(!isi.contains("toko.test"));
    }

    fn tulis_php_ini(engine: &Larasan, isi: &[u8]) -> std::path::PathBuf {
        let path = engine.php_ini_path();
        std::fs::create_dir_all(path.parent().expect("folder")).expect("mkdir");
        std::fs::write(&path, isi).expect("tulis");
        path
    }

    #[test]
    fn php_ini_bukan_utf8_tidak_ditimpa() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        let path = tulis_php_ini(&engine, b"memory_limit = 128M\n\xff\xfe\n");
        let sebelum = std::fs::read(&path).expect("baca");

        let result = engine.set_php_directive("memory_limit", "256M");
        let pesan = result
            .expect_err("php.ini yang tidak terbaca sebagai UTF-8 harus ditolak")
            .to_string();
        assert!(
            pesan.contains("UTF-8"),
            "pesan harus menyebut UTF-8: {pesan}"
        );
        assert!(
            pesan.contains("will not be overwritten"),
            "pesan harus menjelaskan berkas tidak ditimpa: {pesan}"
        );
        assert_eq!(
            std::fs::read(&path).expect("baca"),
            sebelum,
            "php.ini tidak boleh berubah sedikit pun"
        );
    }

    #[test]
    fn set_php_directive_menulis_tanpa_berkas_sementara() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        let path = tulis_php_ini(&engine, b"memory_limit = 128M\n");

        engine
            .set_php_directive("memory_limit", "256M")
            .expect("set");
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert!(isi.contains("memory_limit = 256M"));

        let nama: Vec<String> = std::fs::read_dir(path.parent().expect("folder"))
            .expect("baca folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert_eq!(
            nama,
            vec!["php.ini".to_string()],
            "tidak boleh ada berkas sementara yang tertinggal"
        );
    }

    #[test]
    fn ensure_php_ini_menyalin_template_tanpa_berkas_sementara() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.path().join("hosts-uji"));
        state.set_active("php", "8.3.14");
        state.save(&layout.state_file()).expect("simpan state");
        let engine = Larasan::open(layout).expect("buka engine");

        let version_dir = engine.layout().component_version_dir("php", "8.3.14");
        std::fs::create_dir_all(&version_dir).expect("mkdir");
        std::fs::write(
            version_dir.join("php.ini-development"),
            b"; template resmi\nmemory_limit = 128M\n",
        )
        .expect("tulis template");

        let path = engine.ensure_php_ini().expect("salin template");
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert!(isi.contains("memory_limit = 128M"));

        // B-29: php.ini ada di etc/php, bukan di folder versi PHP, dan tidak
        // ada berkas sementara yang tertinggal di salah satunya.
        let mut nama: Vec<String> = std::fs::read_dir(&version_dir)
            .expect("baca folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        nama.sort();
        assert_eq!(
            nama,
            vec!["php.ini-development".to_string()],
            "folder versi PHP tidak boleh lagi menyimpan php.ini"
        );
        assert!(
            crate::testutil::sama_path(&path, &engine.layout().etc().join("php").join("php.ini")),
            "php.ini harus berada di etc/php: {}",
            path.display()
        );
        let sisa: Vec<String> = std::fs::read_dir(engine.layout().etc().join("php"))
            .expect("baca etc/php")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert_eq!(
            sisa,
            vec!["php.ini".to_string()],
            "tidak ada berkas sementara"
        );
    }
    #[cfg(unix)]
    #[test]
    fn init_mariadb_tidak_memberi_basedir_ke_mysql_install_db() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let vdir = engine.layout().component_version_dir("mariadb", "11.4.14");
        std::fs::create_dir_all(vdir.join("bin")).expect("bin");
        // Klien tiruan: mencatat argumennya ke berkas di sebelah dirinya.
        let installer = vdir.join("bin").join("mysql_install_db.exe");
        std::fs::write(
            &installer,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexit 0\n",
        )
        .expect("tulis installer");
        std::fs::set_permissions(&installer, std::fs::Permissions::from_mode(0o755))
            .expect("izin eksekusi");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.14".to_string()];
            component.active = Some("11.4.14".to_string());
        }

        // Sisa percobaan yang gagal: folder data ada tanpa tabel sistem.
        let data = engine.layout().data().join("mysql");
        std::fs::create_dir_all(&data).expect("datadir");
        std::fs::write(data.join("sisa.txt"), "x").expect("sisa");

        engine
            .ensure_database_initialised("mysql")
            .expect("init harus berhasil");

        let args = std::fs::read_to_string(installer.with_extension("exe.args")).expect("args");
        assert!(
            args.contains("--datadir="),
            "installer harus menerima datadir: {args}"
        );
        assert!(
            !args.contains("--basedir"),
            "mysql_install_db.exe tidak menerima --basedir: {args}"
        );
        assert!(
            data.join(".larasan-init-ok").is_file(),
            "penanda harus ditulis setelah init berhasil"
        );
        assert!(
            !data.join("sisa.txt").exists(),
            "sisa percobaan gagal harus dibersihkan sebelum init"
        );
    }

    #[test]
    fn datadir_mariadb_yang_sudah_punya_tabel_sistem_tidak_diinisialisasi_ulang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Komponen MariaDB harus terdaftar, kalau tidak init dilewati lebih
        // awal dan logika penanda tidak pernah dijalankan.
        let vdir = engine.layout().component_version_dir("mariadb", "11.4.14");
        std::fs::create_dir_all(vdir.join("bin")).expect("bin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.14".to_string()];
            component.active = Some("11.4.14".to_string());
        }
        let data = engine.layout().data().join("mysql");
        std::fs::create_dir_all(data.join("mysql")).expect("tabel sistem");
        engine
            .ensure_database_initialised("mysql")
            .expect("datadir siap bukan galat");
        assert!(
            data.join(".larasan-init-ok").is_file(),
            "datadir lama dianggap selesai dan penandanya ditulis"
        );
    }

    #[test]
    fn pemilihan_port_melewati_port_sibuk_dan_port_larasan() {
        // Aturannya diuji tanpa socket sungguhan: 8999 sibuk, 9000 dipakai
        // Larasan sendiri, 9001 bebas, jadi yang dipilih 9001.
        let bebas = |port: u16| port == 9001;
        assert_eq!(Larasan::pilih_port(8999, &[9000], bebas), Some(9001));
        // Port pertama sudah bebas: tidak ada yang dipindahkan.
        assert_eq!(Larasan::pilih_port(9001, &[], |_| true), Some(9001));
        // Semua kandidat sibuk: jatuh ke pilihan sistem, bukan None.
        assert!(Larasan::pilih_port(8000, &[], |_| false).is_some());
    }

    #[test]
    fn port_yang_dipakai_dipindahkan_dan_port_kosong_dibiarkan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Port yang benar-benar dipegang proses lain.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let sibuk = listener.local_addr().expect("alamat").port();
        // Port kosong untuk MySQL. Port yang baru dilepas bisa saja langsung
        // dipakai proses lain (Windows memakai rentang port dinamis), jadi
        // dicari sampai benar-benar bebas saat dipakai.
        let kosong = (0..10)
            .find_map(|_| {
                let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
                let port = probe.local_addr().ok()?.port();
                drop(probe);
                crate::ports::is_free(port).then_some(port)
            })
            .expect("port kosong");
        let mut settings = engine.settings();
        settings.http_port = sibuk;
        settings.mysql_port = kosong;
        engine.apply_settings(settings).expect("simpan pengaturan");

        let catatan = engine.choose_free_ports().expect("pilih port");
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains(&format!("{sibuk}"))),
            "port yang dipakai harus dilaporkan: {catatan:?}"
        );
        let sesudah = engine.settings();
        assert_ne!(sesudah.http_port, sibuk, "port sibuk harus dipindahkan");
        assert!(
            crate::ports::is_free(sesudah.http_port),
            "port baru harus bebas"
        );
        assert_eq!(
            sesudah.mysql_port, kosong,
            "port yang kosong tidak boleh diubah"
        );
        drop(listener);
    }

    #[test]
    fn versi_php_situs_ditolak_kalau_belum_terpasang_dan_diterima_kalau_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let blog_root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&blog_root).expect("mkdir");
        std::fs::write(blog_root.join("index.php"), "<?php").expect("index");

        // Situs yang tidak ada.
        let pesan = engine
            .set_site_php("tidak-ada", "8.3.14")
            .expect_err("situs tak dikenal harus ditolak")
            .to_string();
        assert!(pesan.contains("no site named tidak-ada"), "{pesan}");

        // Versi yang belum terpasang.
        let pesan = engine
            .set_site_php("blog", "8.3.14")
            .expect_err("versi yang belum terpasang harus ditolak")
            .to_string();
        assert!(pesan.contains("is not installed"), "{pesan}");
        assert!(
            pesan.contains("8.3.14"),
            "pesan harus menyebut versinya: {pesan}"
        );

        // Dua versi terpasang, 8.3.14 aktif. Situs boleh memakai 8.2.20:
        // beberapa PHP-FPM sekarang berjalan berdampingan.
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14", "8.1.0"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        engine
            .set_site_php("blog", "8.2.20")
            .expect("versi terpasang harus diterima");

        // Situs kedua tanpa versi sendiri memakai versi aktif, sehingga kedua
        // port teralokasi dan bisa dibandingkan. Folder situs harus memuat
        // penanda PHP (index.php); tanpa itu situsnya bukan situs PHP dan tidak
        // memakai versi mana pun.
        let toko_root = engine.layout().www().join("toko");
        std::fs::create_dir_all(&toko_root).expect("mkdir");
        std::fs::write(toko_root.join("index.php"), "<?php").expect("index");
        engine.sync_sites().expect("sync");

        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog harus ada");
        assert_eq!(blog.php_version.as_deref(), Some("8.2.20"));

        // Port per versi dialokasikan sekali dan disimpan.
        let port_aktif = engine
            .state
            .php_fpm_port("8.3.14")
            .expect("port versi aktif harus tercatat");
        let port_lain = engine
            .state
            .php_fpm_port("8.2.20")
            .expect("port versi situs harus tercatat");
        assert_ne!(
            port_aktif, port_lain,
            "dua versi tidak boleh memakai port yang sama"
        );
        // Kontrak baru: setiap versi punya port unik dan TETAP. Versi aktif
        // tidak lagi selalu memakai port dasar, karena memindah-mindahkan port
        // setiap kali versi aktif berganti membuat vhost situs yang dipin harus
        // ditulis ulang (dan sempat membuat dua versi berbagi satu port).
        assert!(
            port_aktif >= engine.settings().php_fastcgi_port,
            "port versi aktif harus di atas atau sama dengan port dasar"
        );

        // Spesifikasi proses: satu FPM untuk tiap versi yang dipakai, dan tidak
        // ada untuk versi terpasang yang tidak dipakai situs mana pun.
        engine.rebuild_specs();
        let id: Vec<String> = engine.specs_uji().into_iter().map(|spec| spec.id).collect();
        assert!(id.contains(&"php".to_string()), "versi aktif: {id:?}");
        assert!(
            id.contains(&"php-8.2.20".to_string()),
            "versi situs kedua: {id:?}"
        );
        assert!(
            !id.contains(&"php-8.1.0".to_string()),
            "versi terpasang yang tidak dipakai tidak boleh dinyalakan: {id:?}"
        );

        // Port di vhost situs mengikuti versinya, bukan satu port untuk semua.
        let vhost = std::fs::read_to_string(
            engine
                .layout()
                .etc()
                .join("apache")
                .join("sites")
                .join("blog.test.conf"),
        )
        .or_else(|_| {
            std::fs::read_to_string(
                engine
                    .layout()
                    .etc()
                    .join("apache")
                    .join("vhosts")
                    .join("blog.test.conf"),
            )
        })
        .unwrap_or_default();
        if !vhost.is_empty() {
            assert!(
                vhost.contains(&format!("127.0.0.1:{port_lain}")),
                "vhost situs harus memakai port versinya ({port_lain}): {vhost}"
            );
        }
    }

    #[test]
    fn phpmyadmin_jadi_situs_dan_menghormati_situs_pengguna() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        std::fs::write(
            engine.layout().www().join("blog").join("index.php"),
            "<?php",
        )
        .expect("index");

        // Belum terpasang: tidak ada situs phpmyadmin, dan membukanya ditolak
        // dengan pesan yang jelas.
        let pesan = engine
            .open_phpmyadmin()
            .expect_err("phpMyAdmin belum terpasang")
            .to_string();
        assert!(pesan.contains("not installed"), "{pesan}");
        assert!(
            !engine
                .sites()
                .expect("sites")
                .iter()
                .any(|situs| situs.name == "phpmyadmin"),
            "tanpa phpMyAdmin terpasang tidak boleh ada situs phpmyadmin"
        );

        // Terpasang: muncul sebagai situs dan vhost-nya ditulis.
        let folder = engine.layout().component_dir("phpmyadmin").join("5.2.1");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("index.php"), "<?php").expect("index");
        engine.sync_sites().expect("sync");
        let situs = engine.sites().expect("sites");
        let adm = situs
            .iter()
            .find(|situs| situs.name == "phpmyadmin")
            .expect("phpMyAdmin harus muncul sebagai situs");
        assert!(adm.php, "phpMyAdmin butuh PHP");
        let config =
            std::fs::read_to_string(folder.join(crate::phpmyadmin::CONFIG)).expect("config");
        assert!(
            config.contains(&format!("'port'] = '{}'", engine.settings().mysql_port)),
            "config harus memakai port MySQL saat ini: {config}"
        );

        // MariaDB belum menyala: membuka ditolak, bukan membuka halaman galat.
        let pesan = engine
            .open_phpmyadmin()
            .expect_err("MariaDB belum menyala")
            .to_string();
        assert!(pesan.contains("MariaDB is not running"), "{pesan}");

        // Situs pengguna bernama phpmyadmin: situs pengguna yang menang.
        let milik_pengguna = engine.layout().www().join("phpmyadmin");
        std::fs::create_dir_all(&milik_pengguna).expect("mkdir");
        std::fs::write(milik_pengguna.join("index.php"), "<?php").expect("index");
        engine.sync_sites().expect("sync");
        let situs = engine.sites().expect("sites");
        let adm = situs
            .iter()
            .find(|situs| situs.name == "phpmyadmin")
            .expect("situs pengguna tetap ada");
        assert!(
            crate::testutil::sama_path(&adm.root, &milik_pengguna),
            "situs pengguna tidak boleh tertimpa phpMyAdmin: {:?}",
            adm.root
        );
    }

    #[cfg(unix)]
    #[test]
    fn composer_run_memakai_php_versi_situs() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Dua versi PHP; masing-masing menandai dirinya kalau dijalankan.
        for versi in ["8.2.20", "8.3.14"] {
            let vdir = engine.layout().component_dir("php").join(versi);
            std::fs::create_dir_all(&vdir).expect("php");
            let exe = vdir.join("php.exe");
            std::fs::write(
                &exe,
                "#!/bin/sh\nprintf '%s' \"$0\" > \"$0.terpakai\"\nexit 0\n",
            )
            .expect("skrip");
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("izin");
        }
        {
            let php = engine
                .state_mut()
                .components
                .entry("php".to_string())
                .or_default();
            php.versions = vec!["8.2.20".to_string(), "8.3.14".to_string()];
            php.active = Some("8.3.14".to_string());
        }
        let composer_dir = engine.layout().component_version_dir("composer", "2.7.0");
        std::fs::create_dir_all(&composer_dir).expect("composer");
        std::fs::write(composer_dir.join("composer.phar"), "").expect("phar");
        let situs = engine.layout().www().join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");
        engine
            .state_mut()
            .set_site_php("blog", Some("8.2.20".to_string()));

        let laporan = engine.composer_run("blog", "install").expect("composer");
        assert!(laporan.success, "laporan: {laporan:?}");
        let dipakai = engine
            .layout()
            .component_dir("php")
            .join("8.2.20")
            .join("php.exe.terpakai");
        let tidak_dipakai = engine
            .layout()
            .component_dir("php")
            .join("8.3.14")
            .join("php.exe.terpakai");
        assert!(
            dipakai.is_file(),
            "PHP versi situs (8.2.20) harus yang menjalankan Composer"
        );
        assert!(
            !tidak_dipakai.is_file(),
            "PHP aktif yang lebih baru tidak boleh dipakai"
        );
        let log = std::fs::read_to_string(engine.layout().logs().join("blog.log")).expect("log");
        assert!(log.contains("--no-scripts"), "log: {log}");
    }

    #[test]
    fn versi_php_situs_jatuh_ke_versi_aktif() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        {
            let php = engine
                .state_mut()
                .components
                .entry("php".to_string())
                .or_default();
            php.versions = vec!["8.3.14".to_string()];
            php.active = Some("8.3.14".to_string());
        }
        engine
            .state_mut()
            .set_site_php("blog", Some("8.2.20".to_string()));
        assert_eq!(engine.versi_php_situs("blog").as_deref(), Some("8.2.20"));
        // Situs tanpa versi sendiri memakai versi aktif.
        assert_eq!(engine.versi_php_situs("toko").as_deref(), Some("8.3.14"));
    }

    #[test]
    fn port_mysql_pindah_ikut_menulis_config_phpmyadmin() {
        // P2: config.inc.php dulu hanya ditulis saat phpMyAdmin dibuka, jadi
        // bookmark phpmyadmin.test mencoba port lama setelah port pindah.
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let folder = engine.layout().component_dir("phpmyadmin").join("5.2.1");
        std::fs::create_dir_all(&folder).expect("phpmyadmin");
        std::fs::write(folder.join("index.php"), "<?php").expect("index");
        let config = folder.join(crate::phpmyadmin::CONFIG);
        std::fs::write(&config, crate::phpmyadmin::isi_config(3306)).expect("config lama");

        let mut settings = engine.settings();
        settings.mysql_port = 3310;
        engine.apply_settings(settings).expect("simpan pengaturan");

        let isi = std::fs::read_to_string(&config).expect("config");
        assert!(
            isi.contains("'port'] = '3310'"),
            "config.inc.php harus ikut port baru: {isi}"
        );
        assert!(
            !isi.contains("'port'] = '3306'"),
            "port lama tidak boleh tertinggal: {isi}"
        );
    }

    #[test]
    fn profil_bawaan_boleh_diubah_tetapi_tidak_boleh_diganti_nama_atau_dihapus() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());

        // Isi profil bawaan boleh diubah: pengguna boleh menyesuaikan susunan
        // versinya tanpa memutus mesin migrasi.
        let diubah = crate::profiles::Profile::new(
            "Web classic",
            "Apache, PHP 8.2 and MariaDB 11.4",
            vec!["apache".into(), "php".into(), "mysql".into()],
        )
        .with_web_server("apache")
        .with_php("8.2.20")
        .with_mysql("11.4.4");
        engine
            .save_profile("Web classic", diubah.clone())
            .expect("profil bawaan boleh diubah isinya");
        assert_eq!(
            engine.state().profiles.get("Web classic"),
            Some(&diubah),
            "isi baru harus tersimpan"
        );

        // Nama tidak boleh berubah lewat save.
        let pesan = engine
            .save_profile("Web classic", {
                let mut salah = diubah.clone();
                salah.name = "Klasik baru".to_string();
                salah
            })
            .expect_err("ganti nama harus ditolak")
            .to_string();
        assert!(pesan.contains("keeps its name"), "{pesan}");

        // Profil bawaan tidak boleh dihapus.
        let pesan = engine
            .delete_profile("Web classic")
            .expect_err("profil bawaan tidak boleh dihapus")
            .to_string();
        assert!(pesan.contains("built in"), "{pesan}");

        // Profil buatan pengguna: simpan lalu hapus.
        let baru = crate::profiles::Profile::new(
            "Situs Node",
            "Nginx dan Node",
            vec!["nginx".into(), "node".into()],
        )
        .with_web_server("nginx");
        engine
            .save_profile("Situs Node", baru)
            .expect("simpan profil baru");
        assert!(engine.state().profiles.contains_key("Situs Node"));
        engine
            .delete_profile("Situs Node")
            .expect("hapus profil baru");
        assert!(!engine.state().profiles.contains_key("Situs Node"));

        let pesan = engine
            .delete_profile("Situs Node")
            .expect_err("yang sudah dihapus tidak ada")
            .to_string();
        assert!(pesan.contains("does not exist"), "{pesan}");
    }

    #[test]
    fn menyimpan_dengan_nama_yang_sudah_ada_mengganti_isinya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let pertama = crate::profiles::Profile::new(
            "Milik saya",
            "Nginx dan PHP",
            vec!["nginx".into(), "php".into()],
        )
        .with_web_server("nginx");
        engine.save_profile("Milik saya", pertama).expect("simpan");
        let kedua = crate::profiles::Profile::new(
            "Milik saya",
            "Apache dan PHP 8.2",
            vec!["apache".into(), "php".into()],
        )
        .with_web_server("apache")
        .with_php("8.2.20");
        engine
            .save_profile("Milik saya", kedua.clone())
            .expect("simpan ulang");

        // Satu kalimat: menyimpan dengan nama yang sudah ada mengganti isi
        // profil itu, bukan membuat profil kedua dengan nama sama.
        assert_eq!(
            engine
                .state()
                .profiles
                .values()
                .filter(|profil| profil.name == "Milik saya")
                .count(),
            1,
            "tidak boleh ada dua profil bernama sama"
        );
        assert_eq!(engine.state().profiles.get("Milik saya"), Some(&kedua));
    }

    #[cfg(unix)]
    #[test]
    fn profil_yang_benar_benar_berjalan_tidak_bisa_dihapus() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        // Proses nyata, bukan tiruan: yang diuji adalah service yang sedang
        // dipakai, dan hanya proses sungguhan yang membuktikannya.
        let skrip = root.join("jalan.sh");
        std::fs::write(&skrip, "#!/bin/sh\nexec sleep 60\n").expect("skrip");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("izin");
        // Procfile menyebut jalur lengkap: perintah dengan nama program saja
        // dicari di PATH, dan skrip uji ini tidak ada di sana.
        std::fs::write(root.join("Procfile"), format!("web: {}\n", skrip.display()))
            .expect("procfile");

        engine.rebuild_specs();
        let id = "blog:web".to_string();
        assert!(
            engine.manager.spec(&id).is_some(),
            "service Procfile harus terdaftar sebelum dinyalakan"
        );
        engine
            .manager
            .start(&id)
            .expect("proses nyata harus menyala");
        assert!(
            engine
                .manager
                .statuses()
                .iter()
                .any(|status| status.id == id && status.running),
            "service harus benar-benar berjalan sebelum uji ini berarti"
        );
        engine.state_mut().profiles.insert(
            "Jalan".into(),
            crate::profiles::Profile::new("Jalan", "", vec![id.clone()]),
        );

        // Penghapusan dijalankan di dalam catch_unwind supaya prosesnya tetap
        // dimatikan walau ada panic di tengah, lalu hasilnya diperiksa setelah
        // proses benar-benar berhenti. Proses menggantung akan membuat uji
        // berikutnya aneh.
        let hasil = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine.delete_profile("Jalan")
        }));
        let _ = engine.manager.stop(&id);
        assert!(
            !engine
                .manager
                .statuses()
                .iter()
                .any(|status| status.id == id && status.running),
            "proses uji harus berhenti; kalau tidak, uji berikutnya terganggu"
        );

        let pesan = hasil
            .expect("tidak boleh panic")
            .expect_err("profil yang berjalan harus ditolak")
            .to_string();
        assert!(pesan.contains("is running"), "{pesan}");
        assert!(pesan.contains("stop it first"), "{pesan}");
        assert!(
            engine.state().profiles.contains_key("Jalan"),
            "profil yang ditolak tidak boleh terhapus"
        );
    }

    #[test]
    fn conf_apache_yang_hilang_bukan_berarti_apache_belum_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());

        // Belum terpasang sama sekali.
        let pesan = engine
            .apache_conf_contents()
            .expect_err("tanpa Apache harus ditolak")
            .to_string();
        assert!(pesan.ends_with("Apache is not installed"), "{pesan}");

        // Terpasang, tetapi berkas bawaannya hilang: sebab dan jalan keluarnya
        // berbeda, jadi kalimatnya juga harus berbeda.
        let folder = engine.layout().component_version_dir("apache", "2.4.62");
        std::fs::create_dir_all(&folder).expect("folder versi");
        std::fs::write(folder.join("httpd.exe"), "").expect("exe");
        {
            let entry = engine
                .state_mut()
                .components
                .entry("apache".to_string())
                .or_default();
            entry.versions = vec!["2.4.62".to_string()];
            entry.active = Some("2.4.62".to_string());
        }
        let pesan = engine
            .apache_conf_contents()
            .expect_err("conf hilang harus ditolak")
            .to_string();
        assert!(
            pesan.contains("is installed at"),
            "sebabnya pemasangan tidak lengkap, bukan belum terpasang: {pesan}"
        );
        assert!(pesan.contains("conf/httpd.conf"), "{pesan}");
        assert!(
            pesan.contains("Repair"),
            "jalan keluarnya harus disebut: {pesan}"
        );
        assert!(!pesan.contains("Apache is not installed"), "{pesan}");
    }

    #[cfg(unix)]
    #[test]
    fn log_proses_procfile_dibaca_dari_log_situsnya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("situs");
        std::fs::write(root.join("Procfile"), "web: node server.js\n").expect("procfile");
        engine.rebuild_specs();

        // Proses Procfile menulis ke log situsnya, jadi itu berkas yang harus
        // dibaca tail_log - bukan "blog:web.log" yang tidak pernah dibuat.
        let log = engine.layout().logs().join("blog.log");
        std::fs::create_dir_all(engine.layout().logs()).expect("folder log");
        std::fs::write(&log, "siap di port 3000\n").expect("log situs");

        let baris = engine
            .tail_log("blog:web", 10)
            .expect("log proses harus terbaca");
        assert_eq!(baris, vec!["siap di port 3000".to_string()]);

        // Service yang tidak dikenal tetap ditolak.
        let pesan = engine
            .tail_log("tidak-ada", 10)
            .expect_err("service tak dikenal harus ditolak")
            .to_string();
        assert!(pesan.contains("unknown service"), "{pesan}");
    }

    /// Argumen ngrok membawa host header situs yang diminta, dan pertukaran
    /// tunnel diputuskan tanpa menjalankan proses apa pun.
    ///
    /// Di sinilah host header ditentukan, dan kesalahan di sini membuat tunnel
    /// menunjuk situs yang salah. Karena itu ujinya tidak boleh bergantung pada
    /// shell atau izin berkas: ia harus jalan di Linux dan Windows.
    #[test]
    fn argumen_ngrok_membawa_host_situs_dan_pertukaran_tunnel_diputuskan_tanpa_proses() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        // Berkas biasa sudah cukup: pembentukan argumen tidak menjalankan
        // programnya, hanya memeriksa bahwa berkasnya ada.
        let exe = dir.path().join(crate::platform::exe_name("ngrok"));
        std::fs::write(&exe, b"stub").expect("berkas ngrok");

        let command =
            crate::ngrok::command_dengan_host(&layout, &exe, 8080, None, Some("blog.test"))
                .expect("argumen ngrok");
        assert_eq!(
            command.args,
            vec![
                "http".to_string(),
                "8080".to_string(),
                "--log".to_string(),
                "stdout".to_string(),
                "--log-format".to_string(),
                "json".to_string(),
                "--log-level".to_string(),
                crate::ngrok::LOG_LEVEL.to_string(),
                "--host-header=blog.test".to_string(),
            ],
            "host header harus nama situs, dan port harus port web server"
        );
        // Tanpa host header tidak ada argumen karangan: ini jalur tunnel biasa.
        let tanpa_host = crate::ngrok::command_dengan_host(&layout, &exe, 8080, None, None)
            .expect("argumen ngrok tanpa host");
        assert!(
            !tanpa_host
                .args
                .iter()
                .any(|arg| arg.starts_with("--host-header")),
            "tanpa situs tidak boleh ada host header: {:?}",
            tanpa_host.args
        );

        // Pertukaran tunnel: situs lain menggantikan yang lama, situs yang sama
        // tidak menggantikan apa pun, dan tunnel pertama tidak menggantikan apa
        // pun.
        assert_eq!(
            Larasan::situs_yang_digantikan(None, "blog"),
            None,
            "tunnel pertama tidak menggantikan apa pun"
        );
        assert_eq!(
            Larasan::situs_yang_digantikan(Some("blog"), "shop").as_deref(),
            Some("blog"),
            "situs lain menggantikan tunnel lama, dan yang lama harus disebut"
        );
        assert_eq!(
            Larasan::situs_yang_digantikan(Some("blog"), "blog"),
            None,
            "menyalakan ulang situs yang sama bukan pertukaran"
        );
    }

    /// Uji ujung ke ujung dengan stub shell: tunnel benar-benar dinyalakan,
    /// diganti, dan situs yang tidak ada ditolak.
    ///
    /// Hanya jalan di Unix: stub-nya skrip `#!/bin/sh` yang harus bisa
    /// dieksekusi, dan izin berkasnya diatur lewat std::os::unix. Bagian yang
    /// menentukan host header dan pertukaran tunnel diuji terpisah di atas
    /// tanpa proses, supaya cakupannya tidak hilang di Windows.
    #[cfg(unix)]
    #[test]
    fn tunnel_ngrok_menunjuk_situs_yang_diminta_dan_menggantikan_yang_lama() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let exe = engine.layout().component_version_dir("ngrok", "3.0.0");
        std::fs::create_dir_all(&exe).expect("folder ngrok");
        let program = exe.join("ngrok");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").expect("program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("izin");
        {
            let entry = engine
                .state_mut()
                .components
                .entry("ngrok".to_string())
                .or_default();
            entry.versions = vec!["3.0.0".to_string()];
            entry.active = Some("3.0.0".to_string());
        }
        for nama in ["blog", "shop"] {
            std::fs::create_dir_all(engine.layout().www().join(nama)).expect("situs");
        }

        let pertama = engine.ngrok_start_situs("blog").expect("tunnel blog");
        assert_eq!(pertama.site, "blog");
        assert_eq!(pertama.host, "blog.test", "host header harus nama situs");
        assert_eq!(pertama.replaced, None, "belum ada tunnel sebelumnya");
        assert_eq!(
            engine.state().ngrok_situs.as_deref(),
            Some("blog"),
            "situs yang diekspos harus tercatat supaya UI bisa menjawabnya"
        );

        // Situs kedua: tunnel lama diganti, dan laporannya menyebut yang lama.
        let kedua = engine.ngrok_start_situs("shop").expect("tunnel shop");
        assert_eq!(kedua.site, "shop");
        assert_eq!(kedua.host, "shop.test");
        assert_eq!(
            kedua.replaced.as_deref(),
            Some("blog"),
            "pertukaran tunnel tidak boleh senyap"
        );
        engine.manager.stop("ngrok").ok();

        // Situs yang tidak ada ditolak, bukan membuka tautan ke folder kosong.
        let pesan = engine
            .ngrok_start_situs("tidak-ada")
            .expect_err("situs tidak ada harus ditolak")
            .to_string();
        assert!(pesan.contains("does not exist"), "{pesan}");
    }

    #[test]
    fn dua_pekerjaan_database_tidak_berjalan_bersamaan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());

        // Penjaga yang sama dipakai backup dan restore: satu pekerjaan pada
        // satu waktu.
        engine.mulai_sibuk("restore").expect("penanda pertama");
        assert_eq!(engine.database_sibuk(), Some("restore"));
        let pesan = engine
            .mulai_sibuk("backup")
            .expect_err("pekerjaan kedua harus ditolak")
            .to_string();
        assert!(pesan.contains("already running"), "{pesan}");
        assert!(pesan.contains("restore"), "sebabnya harus disebut: {pesan}");

        // Backup otomatis tidak antre di belakang restore: putaran ini dilewati.
        engine.state_mut().settings.backup_interval_hours = 6;
        let hasil = engine
            .backup_otomatis()
            .expect("melewati putaran bukan kegagalan");
        assert!(
            hasil.is_none(),
            "backup otomatis tidak boleh mulai saat restore berjalan"
        );

        engine.selesai_sibuk();
        assert_eq!(engine.database_sibuk(), None);
    }

    #[test]
    fn daftar_profil_menandai_yang_bawaan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        engine
            .save_profile(
                "Milik saya",
                crate::profiles::Profile::new("Milik saya", "", vec!["apache".into()]),
            )
            .expect("simpan profil sendiri");

        let daftar = engine.profiles();
        let klasik = daftar
            .iter()
            .find(|satu| satu.profil.name == "Web classic")
            .expect("profil bawaan harus ada");
        let sendiri = daftar
            .iter()
            .find(|satu| satu.profil.name == "Milik saya")
            .expect("profil sendiri harus ada");
        assert!(klasik.bawaan, "Web classic adalah profil bawaan");
        assert!(!sendiri.bawaan, "profil buatan pengguna bukan bawaan");
    }

    #[test]
    fn profil_yang_tidak_berjalan_boleh_dihapus() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let profil = crate::profiles::Profile::new("Jalan", "Apache saja", vec!["apache".into()]);
        engine.state_mut().profiles.insert("Jalan".into(), profil);
        // Tidak ada layanan yang menyala di tes ini, jadi profilnya tidak
        // berjalan dan boleh dihapus. Penolakan untuk profil yang benar-benar
        // berjalan diuji lewat `profiles::berjalan` (murni) - jalur penuh
        // dengan service nyata belum dibuktikan di tes ini.
        engine
            .delete_profile("Jalan")
            .expect("profil yang tidak berjalan boleh dihapus");
        assert!(!engine.state().profiles.contains_key("Jalan"));
    }

    #[test]
    fn profil_isi_tidak_valid_ditolak_sebelum_disimpan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let kosong = crate::profiles::Profile::new("Kosong", "", Vec::new());
        let pesan = engine
            .save_profile("Kosong", kosong)
            .expect_err("profil tanpa layanan harus ditolak")
            .to_string();
        assert!(pesan.contains("no services"), "{pesan}");
        assert!(
            !engine.state().profiles.contains_key("Kosong"),
            "profil yang ditolak tidak boleh tersimpan"
        );
    }

    #[test]
    fn versi_database_profil_yang_tidak_terpasang_dilaporkan_bukan_diam_diam() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let profil = crate::profiles::Profile::new(
            "Postgres 16",
            "Apache, PHP, PostgreSQL 16",
            vec!["apache".into(), "php".into(), "postgres".into()],
        )
        .with_web_server("apache")
        .with_postgres("16.9");
        engine
            .state_mut()
            .profiles
            .insert("Postgres 16".into(), profil);

        // Tidak ada yang terpasang dan tidak ada yang menyala: perpindahan
        // tetap berjalan, versi yang tidak terpasang disebut di notes, dan
        // tidak ada yang dilaporkan gagal karena itu.
        struct TanpaUnduhan;
        impl crate::download::Fetcher for TanpaUnduhan {
            fn fetch(&self, url: &str, _dest: &std::path::Path) -> crate::error::Result<()> {
                Err(crate::error::Error::msg(format!("offline: {url}")))
            }
            fn fetch_text(&self, url: &str) -> crate::error::Result<String> {
                Err(crate::error::Error::msg(format!("offline: {url}")))
            }
        }
        let laporan = engine
            .start_profile("Postgres 16", &TanpaUnduhan)
            .expect("perpindahan profil tidak boleh gagal karena versi tidak ada");
        assert!(
            laporan
                .notes
                .iter()
                .any(|catatan| catatan.contains("pins postgres 16.9")),
            "versi yang tidak terpasang harus disebut: {laporan:?}"
        );
        assert!(
            !laporan
                .notes
                .iter()
                .any(|catatan| catatan.contains("pins postgres 16.9") && catatan.contains("gagal")),
            "catatan versi bukan kegagalan: {laporan:?}"
        );
    }

    #[test]
    fn stop_profile_hanya_menghentikan_layanan_profil_itu() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Profil yang hanya menyebut apache dan php.
        let profil = crate::profiles::Profile::new(
            "web",
            "web server dan php",
            vec!["apache".into(), "php".into()],
        );
        engine.state_mut().profiles.insert("web".into(), profil);

        let pesan = engine
            .stop_profile("tidak-ada")
            .expect_err("profil tak dikenal harus ditolak")
            .to_string();
        assert!(pesan.contains("tidak-ada"), "{pesan}");

        // P3: tidak ada layanan yang menyala, jadi semuanya skipped. Yang
        // penting: tidak ada yang dilaporkan gagal, dan layanan di luar profil
        // tidak disentuh.
        let laporan = engine.stop_profile("web").expect("stop profile");
        assert!(
            laporan.failed.is_empty(),
            "layanan yang belum menyala bukan kegagalan: {laporan:?}"
        );
        assert!(
            laporan
                .skipped
                .iter()
                .any(|baris| baris.starts_with("apache:"))
                && laporan
                    .skipped
                    .iter()
                    .any(|baris| baris.starts_with("php:")),
            "layanan yang belum menyala harus masuk skipped: {laporan:?}"
        );
        assert!(
            !laporan
                .skipped
                .iter()
                .chain(laporan.started.iter())
                .any(|baris| baris.starts_with("mysql")),
            "layanan di luar profil tidak boleh disentuh: {laporan:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sync_sites_menghentikan_layanan_procfile_situs_yang_foldernya_hilang() {
        // P2: spec layanan Procfile berasal dari folder www. Situs yang
        // dihapus harus kehilangan prosesnya walaupun snapshot belum dimuat.
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let situs = engine.layout().www().join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("Procfile"), "web: sleep 40\n").expect("procfile");
        engine.rebuild_specs();
        let status = engine
            .start_service("blog:web")
            .expect("start layanan procfile");
        assert!(status.running, "detail: {}", status.detail);

        std::fs::remove_dir_all(&situs).expect("hapus situs");
        engine.sync_sites().expect("sync tanpa situs");

        let masih_menyala = engine
            .statuses_uji()
            .into_iter()
            .find(|status| status.id == "blog:web")
            .map(|status| status.running)
            .unwrap_or(false);
        assert!(
            !masih_menyala,
            "proses situs yang foldernya hilang harus berhenti"
        );
    }

    /// Satu tombol layanan hanya menyalakan layanan itu. Dulu tidak ada uji
    /// yang menjaganya, padahal permintaannya jelas: menekan tombol PHP tidak
    /// boleh ikut menyalakan web server atau database.
    #[cfg(unix)]
    #[test]
    fn start_service_hanya_menyalakan_layanan_yang_diminta() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "shop"] {
            let situs = engine.layout().www().join(nama);
            std::fs::create_dir_all(&situs).expect("situs");
            std::fs::write(
                situs.join("Procfile"),
                "web: sleep 40
",
            )
            .expect("procfile");
        }
        engine.rebuild_specs();

        let status = engine
            .start_service("blog:web")
            .expect("start layanan blog");
        assert!(status.running, "detail: {}", status.detail);

        let menyala: Vec<String> = engine
            .statuses_uji()
            .into_iter()
            .filter(|status| status.running)
            .map(|status| status.id)
            .collect();
        assert_eq!(
            menyala,
            vec!["blog:web".to_string()],
            "hanya layanan yang diminta yang boleh menyala"
        );

        let _ = engine.stop_all();
    }

    #[test]
    fn layanan_procfile_meneruskan_nama_situs_dan_nama_entri() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        std::fs::write(
            root.join("Procfile"),
            "web: node server.js\nworker: node worker.js\n",
        )
        .expect("procfile");

        let daftar = engine.site_services("blog").expect("daftar");
        assert_eq!(daftar.len(), 2);
        assert_eq!(daftar[0].name, "web");
        assert_eq!(daftar[0].id, "blog:web");
        assert_eq!(daftar[0].command, "node server.js");
        assert_eq!(daftar[1].name, "worker");
        assert!(
            daftar[0].log_path.ends_with("blog.log"),
            "log harus log situs: {}",
            daftar[0].log_path
        );

        // Nama situs dan nama entri diteruskan apa adanya, dan yang tidak ada
        // disebut persis di pesannya.
        let pesan = engine
            .start_site_service("tidak-ada", "web")
            .expect_err("situs tak dikenal harus ditolak")
            .to_string();
        assert!(pesan.contains("tidak-ada"), "{pesan}");
        let pesan = engine
            .start_site_service("blog", "tidak-ada")
            .expect_err("entri tak dikenal harus ditolak")
            .to_string();
        assert!(pesan.contains("tidak-ada"), "{pesan}");

        // Situs tanpa Procfile menghasilkan daftar kosong, bukan galat.
        let toko = engine.layout().www().join("toko");
        std::fs::create_dir_all(&toko).expect("mkdir");
        std::fs::write(toko.join("index.php"), "<?php").expect("index");
        assert!(engine.site_services("toko").expect("daftar").is_empty());
    }

    /// Cacat dari tangkapan layar 0.1.15: komponen ada di disk, state.json
    /// tidak mencatatnya (state baru dibuat sesudah folder data dipindahkan),
    /// sehingga layar awal menulis "Installed" sementara bilah status menulis
    /// "not installed" dan daftar layanan kosong.
    ///
    /// Satu sumber kebenaran: folder di disk. Uji ini menuntut keduanya
    /// sepakat, dan tidak ada kalimat "not installed" untuk komponen yang
    /// berkasnya ada.
    #[test]
    fn komponen_di_disk_tetapi_tidak_tercatat_di_state_tetap_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Folder komponen ada, state tidak mencatat satu pun.
        for (id, versi, relative) in [
            ("apache", "2.4.72", "bin/httpd.exe"),
            ("php", "8.4.29", "php-cgi.exe"),
            ("mariadb", "11.4.4", "bin/mysqld.exe"),
        ] {
            let exe = engine
                .layout()
                .component_version_dir(id, versi)
                .join(relative);
            std::fs::create_dir_all(exe.parent().expect("folder")).expect("folder komponen");
            std::fs::write(&exe, "").expect("tulis exe");
        }
        assert!(
            engine.state.component("apache").versions.is_empty(),
            "prasyarat: state tidak mencatat versi apa pun"
        );

        // Panel Components dan layar awal membaca dari sini.
        let tampil = engine.components();
        let apache = tampil
            .iter()
            .find(|item| item.id == "apache")
            .expect("apache");
        assert_eq!(
            apache.installed,
            vec!["2.4.72".to_string()],
            "komponen di disk harus terlihat terpasang"
        );
        assert_eq!(apache.active.as_deref(), Some("2.4.72"));

        // Bilah status membaca dari sini: tidak boleh bertentangan. Versi aktif
        // yang sama harus ditemukan dari disk, termasuk oleh pencari berkas
        // program yang dipakai penyusunan daftar layanan.
        assert!(
            engine.component_exe("apache", "bin/httpd.exe").is_some(),
            "httpd.exe harus ditemukan dari disk"
        );
        assert!(
            engine.component_exe("php", "php-cgi.exe").is_some(),
            "php-cgi.exe harus ditemukan dari disk"
        );
        let snap = engine.snapshot();
        let ids: Vec<&str> = snap.services.iter().map(|item| item.id.as_str()).collect();
        assert!(
            ids.contains(&"mysql"),
            "layanan yang komponennya lengkap harus terdaftar: {ids:?}"
        );
        let catatan = snap.notes.join(" | ");
        for salah in [
            "apache is not installed",
            "PHP is not installed",
            "MariaDB is not installed",
        ] {
            assert!(
                !catatan.contains(salah),
                "bilah status tidak boleh menyebut \"{salah}\" saat berkasnya ada: {catatan}"
            );
        }
    }

    /// Cacat layar 0.1.15: folder versi ada tetapi berkas programnya tidak.
    /// Keadaan ini berbeda dari "not installed" dan harus berbunyi apa adanya,
    /// karena sesudah paket bawaan dipasang justru inilah yang paling mungkin
    /// terjadi (folder dibuat, ekstraksi terputus).
    #[test]
    fn folder_versi_tanpa_program_disebut_apa_adanya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for (id, versi, sisa) in [
            ("apache", "2.4.72", "conf/httpd.conf"),
            ("php", "8.4.29", "php.ini"),
            ("mariadb", "11.4.4", "bin/my.ini"),
        ] {
            let berkas = engine.layout().component_version_dir(id, versi).join(sisa);
            std::fs::create_dir_all(berkas.parent().expect("folder")).expect("folder versi");
            std::fs::write(&berkas, "").expect("tulis berkas");
        }

        // Panel Components: tidak boleh menyebutnya terpasang, tetapi versinya
        // tetap tercatat sebagai folder tanpa program.
        let tampil = engine.components();
        for (id, versi) in [
            ("apache", "2.4.72"),
            ("php", "8.4.29"),
            ("mariadb", "11.4.4"),
        ] {
            let item = tampil
                .iter()
                .find(|item| item.id == id)
                .unwrap_or_else(|| panic!("{id}"));
            assert!(
                item.installed.is_empty(),
                "{id} tanpa program tidak boleh terlihat terpasang: {:?}",
                item.installed
            );
            assert_eq!(
                item.tanpa_program,
                vec![versi.to_string()],
                "{id}: folder versi tanpa program harus tercatat"
            );
        }

        // Bilah status menyebut keadaannya, bukan "not installed".
        let catatan = engine.snapshot().notes.join(" | ");
        for (label, berkas) in [
            ("apache 2.4.72", "bin/httpd.exe"),
            ("PHP 8.4.29", "php-cgi.exe"),
            ("MariaDB 11.4.4", "bin/mysqld.exe"),
        ] {
            let diharap = format!("{label} is on disk, but {berkas} was not found in that folder");
            assert!(
                catatan.contains(&diharap),
                "catatan harus menyebut \"{diharap}\": {catatan}"
            );
        }
        for salah in ["PHP is not installed", "MariaDB is not installed"] {
            assert!(
                !catatan.contains(salah),
                "folder versi yang ada tidak boleh disebut \"{salah}\": {catatan}"
            );
        }
    }

    /// Catatan versi di state.json yang berkasnya sudah tidak ada di disk
    /// diperbaiki saat aplikasi dibuka, bukan dibiarkan menjadi jawaban kedua
    /// yang berbeda dari panel.
    #[test]
    fn catatan_versi_state_di_disk_diperbaiki_saat_dibuka() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Disk hanya punya 2.4.72.
        let exe = engine
            .layout()
            .component_version_dir("apache", "2.4.72")
            .join("bin/httpd.exe");
        std::fs::create_dir_all(exe.parent().expect("folder")).expect("folder");
        std::fs::write(&exe, "").expect("tulis exe");
        // State menyebut versi lama yang foldernya tidak ada.
        let catatan = engine
            .state_mut()
            .components
            .entry("apache".into())
            .or_default();
        catatan.versions = vec!["2.4.60".to_string()];
        catatan.active = Some("2.4.60".to_string());
        let layout = engine.layout().clone();
        engine.save().expect("simpan state");
        drop(engine);

        let mut dibuka = Larasan::open(layout).expect("buka ulang");
        let apache = dibuka.state().component("apache");
        assert_eq!(
            apache.versions,
            vec!["2.4.72".to_string()],
            "versi yang tidak ada di disk harus dibuang, yang ada harus dicatat"
        );
        assert_eq!(
            apache.active.as_deref(),
            Some("2.4.72"),
            "versi aktif harus menunjuk versi yang ada di disk"
        );
        let catatan = dibuka.snapshot().notes.join(" | ");
        assert!(
            catatan.contains("no longer on disk"),
            "pengguna harus diberi tahu catatannya diperbaiki: {catatan}"
        );
    }

    /// B-23: blok hosts lama tanpa penutup harus diberitahukan ke pengguna,
    /// lengkap dengan baris mana yang tertinggal dan tindakan yang
    /// memperbaikinya. Berkasnya sendiri tidak disentuh di sini.
    #[test]
    fn snapshot_memberitahukan_blok_hosts_tanpa_penutup() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let hosts = dir.path().join("hosts");
        std::fs::write(
            &hosts,
            format!(
                "127.0.0.1 localhost\n{}\n127.0.0.1 sisa.test\n",
                crate::hosts::BEGIN
            ),
        )
        .expect("tulis hosts");
        engine.hosts_path = hosts.clone();

        let snap = engine.snapshot();
        let catatan = snap.notes.join(" | ");
        assert!(
            catatan.contains("no closing marker"),
            "pengguna harus diberi tahu: {catatan}"
        );
        assert!(
            catatan.contains("127.0.0.1 sisa.test"),
            "catatan harus menyebut baris yang tertinggal: {catatan}"
        );
        assert!(
            catatan.contains("Sync sites"),
            "catatan harus menyebut tindakan yang memperbaikinya: {catatan}"
        );
        // Berkasnya tidak diubah oleh snapshot.
        let sesudah = std::fs::read_to_string(&hosts).expect("baca hosts");
        assert!(
            sesudah.contains("127.0.0.1 sisa.test"),
            "snapshot tidak boleh membersihkan sendiri: {sesudah}"
        );
    }

    /// B-19: sertifikat yang dihapus tidak boleh meninggalkan vhost TLS yang
    /// menunjuk berkas hilang. Start All harus memperbaikinya dan memberi tahu
    /// pengguna, bukan membiarkan web server gagal menyala tanpa sebab.
    #[test]
    fn start_all_mematikan_tls_situs_yang_sertifikatnya_hilang() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("toko");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        engine.state.set_site_tls("toko", true);

        // Vhost TLS yang ditinggalkan versi sebelumnya: berkasnya memuat
        // SSLEngine on dan menunjuk sertifikat yang sudah tidak ada.
        let (cert, key) = crate::ssl::cert_paths(engine.layout(), "toko");
        let vhost = engine.layout().vhost_dir().join("apache-toko.conf");
        std::fs::create_dir_all(vhost.parent().expect("folder vhost")).expect("folder vhost");
        std::fs::write(
            &vhost,
            "Listen 443\n<VirtualHost *:443>\n    SSLEngine on\n</VirtualHost>\n",
        )
        .expect("tulis vhost lama");

        // Sertifikatnya tidak ada sama sekali, seperti sesudah dihapus pengguna.
        assert!(
            !cert.exists() && !key.exists(),
            "sertifikat harus tidak ada"
        );

        // Start All adalah jalur yang dipakai pengguna.
        let report = engine.start_all(&crate::download::CurlFetcher::system());
        let catatan = report.notes.join(" | ");
        assert!(
            catatan.contains("the certificate for toko is no longer"),
            "pengguna harus diberi tahu: {catatan}"
        );
        assert!(
            catatan.contains("without HTTPS"),
            "catatan harus menyebut akibatnya: {catatan}"
        );
        assert!(
            !engine.state.sites.get("toko").expect("situs").tls,
            "TLS situs harus dimatikan"
        );
        let isi = std::fs::read_to_string(&vhost).expect("vhost");
        assert!(
            !isi.contains("SSLEngine on"),
            "vhost harus ditulis ulang tanpa TLS: {isi}"
        );
    }

    /// Layanan dari Procfile membawa PATH komponen Larasan, supaya `node` dan
    /// `python` yang dipasang lewat Components bisa dipakai di Procfile.
    /// make_cert harus mengecilkan izin kunci privat hasil mkcert. Tanpa itu
    /// kunci ditulis dengan izin bawaan sistem (644) dan pengguna lain bisa
    /// membacanya.
    #[cfg(unix)]
    #[test]
    fn make_cert_mengecilkan_izin_kunci_privat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // mkcert tiruan: menulis sertifikat dan kunci dengan izin 644, seperti
        // mkcert sungguhan, lalu keluar tanpa galat.
        let mkcert_dir = engine.layout().component_version_dir("mkcert", "v1.4.4");
        std::fs::create_dir_all(&mkcert_dir).expect("folder mkcert");
        // mkcert dicari dengan pola nama "mkcert*.exe", jadi biner tiruan
        // memakai nama yang sama seperti di Windows.
        let skrip = mkcert_dir.join("mkcert-v1.4.4-windows-amd64.exe");
        std::fs::write(
            &skrip,
            "#!/bin/sh\nfor a in \"$@\"; do\n  case \"$a\" in\n    -cert-file=*) cert=\"${a#-cert-file=}\" ;;\n    -key-file=*) key=\"${a#-key-file=}\" ;;\n  esac\ndone\n[ -n \"$cert\" ] && printf CERT > \"$cert\" && chmod 644 \"$cert\"\n[ -n \"$key\" ] && printf KEY > \"$key\" && chmod 644 \"$key\"\nexit 0\n",
        )
        .expect("tulis mkcert tiruan");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        engine.state.set_active("mkcert", "v1.4.4");

        let root = engine.layout().www().join("toko");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");

        // sync_sites sesudahnya bisa gagal tanpa web server; yang diuji di sini
        // izin berkasnya, jadi hasilnya tidak dipaksakan berhasil.
        engine.make_cert("toko").expect("make_cert");

        let (cert, key) = crate::ssl::cert_paths(engine.layout(), "toko");
        assert!(
            key.exists(),
            "mkcert tiruan harus menulis kunci: {}",
            key.display()
        );
        let mode_kunci = std::fs::metadata(&key)
            .expect("metadata kunci")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode_kunci, 0o600,
            "kunci privat harus 600 sesudah make_cert, bukan {mode_kunci:o}"
        );
        let mode_sert = std::fs::metadata(&cert)
            .expect("metadata sertifikat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode_sert, 0o600,
            "sertifikat harus 600, bukan {mode_sert:o}"
        );
    }

    #[test]
    fn layanan_procfile_membawa_path_komponen() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        std::fs::write(root.join("Procfile"), "web: node server.js\n").expect("procfile");

        // Node terpasang di folder komponen Larasan.
        let bin = engine.layout().component_version_dir("node", "22.11.0");
        std::fs::create_dir_all(&bin).expect("folder komponen");
        std::fs::write(bin.join("node.exe"), "").expect("tulis biner");
        engine.state.set_active("node", "22.11.0");

        let spec = engine
            .custom_services()
            .into_iter()
            .find(|spec| spec.id == "blog:web")
            .expect("spec procfile");
        let path = spec
            .env
            .iter()
            .find(|(kunci, _)| kunci.eq_ignore_ascii_case("PATH"))
            .map(|(_, nilai)| nilai.clone())
            .expect("spec harus membawa PATH");
        assert!(
            path.split(if cfg!(windows) { ';' } else { ':' })
                .any(|bagian| bagian.ends_with("22.11.0")),
            "PATH harus memuat folder komponen: {path}"
        );

        // Sesudah komponennya dicopot, folder itu tidak lagi masuk PATH.
        std::fs::remove_dir_all(&bin).expect("copot");
        let spec = engine
            .custom_services()
            .into_iter()
            .find(|spec| spec.id == "blog:web")
            .expect("spec procfile");
        assert!(
            spec.env.is_empty(),
            "tanpa komponen terpasang tidak ada PATH tambahan: {:?}",
            spec.env
        );
    }

    #[test]
    fn action_report_di_commands_rs_tidak_menulis_medan_satu_per_satu() {
        // Crate src-tauri tidak ikut dikompilasi di mesin pengembangan Linux,
        // jadi medan baru di ActionReport hanya ketahuan di CI Windows. Itu
        // sudah terjadi sekali: medan `stopped` ditambahkan di sini dan empat
        // literal di commands.rs jadi merah di CI.
        //
        // Rust sendiri sudah menjamin literal yang menyebut semua medan harus
        // lengkap; yang lolos hanya karena berkasnya tidak pernah dikompilasi
        // di sini. Penjaganya karena itu sederhana: setiap ActionReport di
        // commands.rs wajib memakai ..Default::default(), supaya medan baru
        // tidak perlu disentuh di sana sama sekali.
        let jalur = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("src-tauri")
            .join("src")
            .join("commands.rs");
        let isi = match std::fs::read_to_string(&jalur) {
            Ok(isi) => isi,
            Err(err) => {
                eprintln!("commands.rs tidak terbaca di {}: {err}", jalur.display());
                return;
            }
        };
        let mut sisa = isi.as_str();
        let mut jumlah = 0usize;
        while let Some(posisi) = sisa.find("ActionReport {") {
            jumlah += 1;
            let sesudah = &sisa[posisi..];
            // Literal terdekat berakhir di "});" pertama; cukup untuk memeriksa
            // apakah ..Default::default() ada di dalamnya.
            let akhir = sesudah.find("});").unwrap_or(sesudah.len());
            let literal = &sesudah[..akhir];
            assert!(
                literal.contains("..Default::default()"),
                "ActionReport di commands.rs harus memakai ..Default::default() supaya medan baru tidak memerahkan CI Windows: {}",
                literal.lines().next().unwrap_or("")
            );
            sisa = &sesudah[akhir.min(sesudah.len())..];
        }
        assert!(
            jumlah >= 4,
            "harus ada minimal empat ActionReport di commands.rs, ketemu {jumlah}"
        );
    }

    #[test]
    fn perintah_tauri_procfile_dan_profil_terdaftar() {
        // Perintah Tauri tidak bisa dites dari crate ini, tapi yang paling
        // mudah lupa adalah mendaftarkannya di generate_handler. Berkas itu
        // dibaca langsung supaya kelalaian itu tertangkap di sini, bukan di
        // aplikasi yang berjalan.
        let jalur = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("src-tauri")
            .join("src")
            .join("lib.rs");
        let isi = match std::fs::read_to_string(&jalur) {
            Ok(isi) => isi,
            Err(err) => {
                eprintln!("lib.rs tidak terbaca di {}: {err}", jalur.display());
                return;
            }
        };
        for perintah in [
            "commands::open_phpmyadmin",
            "commands::can_start_with_defaults",
            "commands::composer_run",
            "commands::list_site_services",
            "commands::start_site_service",
            "commands::stop_site_service",
            "commands::stop_profile",
        ] {
            assert!(
                isi.contains(perintah),
                "{perintah} belum didaftarkan di generate_handler"
            );
        }
    }

    #[test]
    fn versi_php_yang_foldernya_hilang_tidak_memakai_exe_versi_lain() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        engine.set_site_php("blog", "8.2.20").expect("versi blog");

        // Folder versi 8.2.20 hilang (mis. dihapus pengguna), 8.3.14 tetap ada.
        std::fs::remove_dir_all(php_dir.join("8.2.20")).expect("hapus versi");

        let notes = engine.rebuild_specs();
        assert!(
            notes
                .iter()
                .any(|note| note.contains("PHP 8.2.20 is no longer installed")),
            "catatan harus menyebut versi yang hilang: {notes:?}"
        );
        let id: Vec<String> = engine.specs_uji().into_iter().map(|spec| spec.id).collect();
        assert!(
            !id.iter().any(|id| id == "php-8.2.20"),
            "versi yang foldernya hilang tidak boleh dijalankan dengan exe versi lain: {id:?}"
        );
        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog");
        let masalah = blog
            .php_masalah
            .clone()
            .expect("situs harus melaporkan masalah");
        assert!(masalah.contains("8.2.20"), "{masalah}");
        assert!(masalah.contains("is no longer installed"), "{masalah}");
    }

    #[cfg(unix)]
    #[test]
    fn ganti_versi_aktif_menyalakan_lagi_versi_lama_yang_masih_dipakai() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("mkdir");
            std::fs::write(root.join("index.php"), "<?php").expect("index");
        }
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            let exe = dir.join("php-cgi.exe");
            // Meniru php-cgi: mengambil port dari argumen -b lalu benar-benar
            // mendengarkan di situ, karena start menunggu port itu siap.
            let skrip = "#!/bin/sh\nport=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -b) shift; port=\"${1##*:}\" ;;\n  esac\n  shift\ndone\nexec python3 -c \"import socket,sys,time\ns=socket.socket()\ns.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)\ns.bind(('127.0.0.1',int(sys.argv[1])))\ns.listen(1)\ntime.sleep(30)\" \"$port\"\n";
            std::fs::write(&exe, skrip).expect("exe versi");
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("izin");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        // Blog dipin ke 8.3.14 (versi aktif sekarang); toko mengikuti versi aktif.
        engine.set_site_php("blog", "8.3.14").expect("versi blog");

        engine.rebuild_specs();
        engine
            .start_service("php")
            .expect("versi aktif harus menyala");
        assert!(engine.manager.is_running("php"));

        // Versi aktif diganti ke 8.2.20: id lama menjadi "php-8.3.14" dan
        // harus tetap menyala karena blog masih memakainya.
        engine
            .switch_version("php", "8.2.20")
            .expect("ganti versi aktif");

        assert!(
            engine.manager.is_running("php-8.3.14"),
            "situs yang dipin ke versi lama harus tetap menyala sesudah versi aktif diganti"
        );
        assert!(
            engine.manager.is_running("php"),
            "versi aktif baru harus dinyalakan"
        );
        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog");
        assert_eq!(
            blog.php_masalah, None,
            "situs yang versinya tetap menyala tidak boleh dilaporkan bermasalah"
        );
        engine.stop_all();
    }

    #[test]
    fn php_ini_bersama_dibuat_dari_template_versi_itu_sendiri() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");

        // Dua versi dengan template berbeda; yang aktif 8.3.14.
        let php_dir = engine.layout().component_dir("php");
        for (versi, isi) in [
            ("8.2.20", "extension_dir = \"ext-8.2\"\n"),
            ("8.3.14", "extension_dir = \"ext-8.3\"\n"),
        ] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
            std::fs::write(dir.join("php.ini-development"), isi).expect("template versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");

        // Situs memakai versi 8.2.20, dan php.ini bersama belum ada.
        engine.set_site_php("blog", "8.2.20").expect("versi blog");
        engine.rebuild_specs();

        let bersama = engine.layout().etc().join("php.ini");
        assert!(bersama.is_file(), "php.ini bersama harus dibuat");
        let isi = std::fs::read_to_string(&bersama).expect("isi");
        assert!(
            isi.contains("ext-8.2"),
            "php.ini bersama harus dari template versi situs, bukan versi aktif: {isi}"
        );
        let versi_ini = engine
            .layout()
            .etc()
            .join("php")
            .join("8.2.20")
            .join("php.ini");
        assert!(versi_ini.is_file(), "php.ini versi harus ada");
        assert_eq!(std::fs::read_to_string(&versi_ini).expect("isi"), isi);
    }

    /// d4: berkas hosts berpindah lewat Preferences. Blok Larasan milik salinan
    /// ini harus pindah ke berkas baru dan hilang dari berkas lama - bukan
    /// ditinggal, karena dulu pembersihannya memakai id "lama" sehingga blok
    /// beridentitas tidak dikenali.
    #[test]
    fn hosts_path_berpindah_memindahkan_blok_dan_membersihkan_berkas_lama() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let lama = engine.hosts_path.clone();
        let baru = dir.path().join("hosts-baru");
        std::fs::write(&lama, "127.0.0.1 localhost\n10.0.0.5 server-kantor\n").expect("hosts lama");
        std::fs::write(&baru, "127.0.0.1 localhost\n").expect("hosts baru");
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("situs");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        engine.sync_sites().expect("sync pertama");
        let identitas = crate::hosts::identitas(&engine.layout().data());
        let isi_lama = std::fs::read_to_string(&lama).expect("hosts lama");
        assert!(
            isi_lama.contains("blog.test") && isi_lama.contains(&identitas),
            "blok Larasan harus ada di berkas lama lebih dulu: {isi_lama}"
        );

        let mut settings = engine.settings();
        settings.hosts_path = Some(baru.clone());
        engine
            .apply_settings(settings)
            .expect("pengaturan hosts baru");

        let isi_baru = std::fs::read_to_string(&baru).expect("hosts baru");
        assert!(
            isi_baru.contains("blog.test") && isi_baru.contains(&identitas),
            "blok Larasan harus pindah ke berkas baru: {isi_baru}"
        );
        let isi_lama = std::fs::read_to_string(&lama).expect("hosts lama sesudah pindah");
        assert!(
            !isi_lama.contains("blog.test"),
            "baris situs tidak boleh tertinggal di berkas lama: {isi_lama}"
        );
        assert!(
            !isi_lama.contains(&identitas),
            "penanda blok Larasan tidak boleh tertinggal di berkas lama: {isi_lama}"
        );
        assert!(
            isi_lama.contains("127.0.0.1 localhost") && isi_lama.contains("10.0.0.5 server-kantor"),
            "baris hosts milik pengguna di berkas lama tidak boleh berubah: {isi_lama}"
        );
        assert_eq!(
            crate::state::State::load(&engine.layout().state_file())
                .expect("state")
                .settings
                .hosts_path,
            Some(baru),
            "berkas hosts baru harus tersimpan"
        );
    }

    /// Sesudah folder data berpindah, blok hosts untuk folder lama harus
    /// dibersihkan. Dulu blok itu ditinggal, jadi satu hostname punya dua baris
    /// (satu dari folder lama, satu dari folder baru).
    #[test]
    fn blok_hosts_folder_lama_dibersihkan_sesudah_folder_data_pindah() {
        crate::testutil::loloskan_penjaga();
        let dir1 = crate::testutil::tempdir_aman();
        let dir2 = crate::testutil::tempdir_aman();
        let hosts = dir1.path().join("hosts-uji");
        std::fs::write(
            &hosts,
            "127.0.0.1 localhost
",
        )
        .expect("hosts awal");

        let layout1 = Layout::new(dir1.path());
        layout1.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(hosts.clone());
        state.save(&layout1.state_file()).expect("state awal");
        let mut engine1 = Larasan::open(layout1.clone()).expect("buka engine pertama");
        let root1 = layout1.www().join("blog");
        std::fs::create_dir_all(&root1).expect("situs");
        std::fs::write(root1.join("index.php"), "<?php").expect("index");
        engine1.sync_sites().expect("sync pertama");
        let identitas_lama = crate::hosts::identitas(&layout1.data());
        let isi = std::fs::read_to_string(&hosts).expect("hosts sesudah sync");
        assert_eq!(
            isi.matches("\tblog.test\n").count(),
            1,
            "satu situs harus satu baris blog.test: {isi}"
        );
        assert!(isi.contains(&identitas_lama), "blok pertama harus tercatat");
        drop(engine1);

        // Folder data "pindah": state yang sama dipakai di folder baru.
        let layout2 = Layout::new(dir2.path());
        layout2.ensure().expect("folder baru");
        std::fs::copy(layout1.state_file(), layout2.state_file()).expect("salin state");
        let root2 = layout2.www().join("blog");
        std::fs::create_dir_all(&root2).expect("situs baru");
        std::fs::write(root2.join("index.php"), "<?php").expect("index baru");

        let mut engine2 = Larasan::open(layout2.clone()).expect("buka engine kedua");
        engine2.sync_sites().expect("sync kedua");
        let isi = std::fs::read_to_string(&hosts).expect("hosts sesudah pindah");
        assert_eq!(
            isi.matches("\tblog.test\n").count(),
            1,
            "blok folder lama harus dibersihkan, bukan ditinggal: {isi}"
        );
        assert!(
            !isi.contains(&identitas_lama),
            "penanda folder lama tidak boleh tertinggal: {isi}"
        );
        assert!(
            isi.contains(&crate::hosts::identitas(&layout2.data())),
            "blok folder baru harus ada: {isi}"
        );
    }

    /// Sertifikat kedaluwarsa: vhost tidak menyalakan HTTPS, situs tetap
    /// dilayani lewat HTTP, dan pengguna diberi tahu tanggalnya serta dua jalan
    /// keluar.
    #[test]
    fn sertifikat_kedaluwarsa_tidak_menyalakan_https_dan_disebut_di_catatan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("situs");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        engine.state_mut().set_site_tls("blog", true);
        let (cert, key) = crate::ssl::uji_kedaluwarsa::sertifikat_uji("200101000000Z");
        let (cert_path, key_path) = crate::ssl::cert_paths(engine.layout(), "blog");
        std::fs::create_dir_all(engine.layout().cert_dir()).expect("folder sertifikat");
        std::fs::write(&cert_path, cert).expect("cert");
        std::fs::write(&key_path, key).expect("key");

        let laporan = engine.sync_sites().expect("sync");
        let vhost = engine.layout().vhost_dir().join("apache-blog.conf");
        let isi = std::fs::read_to_string(&vhost).expect("vhost");
        assert!(
            !isi.contains("SSLEngine on"),
            "sertifikat kedaluwarsa tidak boleh menyalakan HTTPS: {isi}"
        );
        let _ = &laporan;
        // Situs tetap ada, tetap dilayani lewat HTTP, dan UI menyebut
        // kedaluwarsanya beserta dua jalan keluar.
        let blog = laporan
            .sites
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog harus terdaftar");
        assert!(
            !blog.tls,
            "HTTPS tidak boleh dinyalakan untuk sertifikat kedaluwarsa"
        );
        let pesan = blog
            .tls_masalah
            .clone()
            .expect("situs harus membawa kalimat kedaluwarsa");
        assert!(pesan.contains("expired on 2020-01-01"), "{pesan}");
        assert!(
            pesan.contains("Create a new certificate") && pesan.contains("turn HTTPS off"),
            "dua jalan keluar harus disebut: {pesan}"
        );
    }

    /// Port MySQL yang dipegang program lain: start gagal dengan penjelasan,
    /// dan pengaturan port pengguna tidak diubah diam-diam.
    #[test]
    fn port_mysql_yang_dipakai_program_lain_gagal_dan_port_tidak_pindah() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let pendudukan = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("ikat port");
        let port = pendudukan.local_addr().expect("alamat").port();
        engine.state_mut().settings.mysql_port = port;

        let pesan = engine
            .start_service("mysql")
            .expect_err("port yang dipakai program lain harus gagal")
            .to_string();
        assert!(pesan.contains(&format!("port {port}")), "{pesan}");
        assert!(pesan.contains("is in use"), "{pesan}");
        assert!(
            pesan.contains("Preferences") && pesan.contains("stop that program"),
            "dua jalan keluar harus disebut: {pesan}"
        );
        assert_eq!(
            engine.settings().mysql_port,
            port,
            "port pengguna tidak boleh dipindah diam-diam"
        );
        drop(pendudukan);
    }

    /// Port versi PHP yang dipegang program lain: layanannya gagal dengan
    /// kalimat yang menyebut port dan dua jalan keluar, bukan dipindah
    /// diam-diam ke nomor lain.
    #[test]
    fn port_php_yang_dipakai_program_lain_gagal_dengan_penjelasan() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        let versi_dir = engine.layout().component_version_dir("php", "8.2.20");
        std::fs::create_dir_all(&versi_dir).expect("folder versi");
        std::fs::write(versi_dir.join("php-cgi.exe"), "").expect("exe versi");
        engine.state_mut().set_active("php", "8.2.20");

        // Port yang benar-benar dipegang proses lain: pendengar milik uji ini
        // sendiri, bukan port yang "biasanya" terpakai di mesin.
        let pendudukan = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("ikat port");
        let port = pendudukan.local_addr().expect("alamat").port();
        engine.state_mut().set_php_fpm_port("8.2.20", port);
        engine.rebuild_specs();

        let pesan = engine
            .start_service("php")
            .expect_err("port yang dipakai program lain harus gagal")
            .to_string();
        assert!(pesan.contains(&format!("port {port}")), "{pesan}");
        assert!(pesan.contains("is in use"), "{pesan}");
        assert!(
            pesan.contains("Preferences") && pesan.contains("stop that program"),
            "dua jalan keluar harus disebut: {pesan}"
        );
        if let Some(pid) = crate::ports::port_owner(port) {
            assert!(
                pesan.contains(&format!("PID {pid}")),
                "pemilik port harus disebut kalau terbaca: {pesan}"
            );
        }
        assert_eq!(
            engine.state.php_fpm_port("8.2.20"),
            Some(port),
            "kegagalan tidak boleh memindah port tersimpan"
        );
        drop(pendudukan);
    }

    /// Port satu versi PHP ditentukan state, bukan hasil memindai port bebas.
    /// Dulu port dipindah diam-diam kalau sedang dipakai program lain, dan
    /// hasilnya port berpindah sendiri antar-jalankan.
    #[test]
    fn port_versi_php_tetap_walau_sedang_dipakai_program_lain() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("mkdir");
            std::fs::write(root.join("index.php"), "<?php").expect("index");
        }
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        engine.set_site_php("toko", "8.2.20").expect("versi toko");
        let lama = engine
            .state
            .php_fpm_port("8.2.20")
            .expect("port versi kedua harus tercatat");

        // Port versi itu dipakai program lain sejak aplikasi terakhir ditutup.
        let pendudukan = std::net::TcpListener::bind(("127.0.0.1", lama));
        let pendudukan = match pendudukan {
            Ok(listener) => listener,
            // Port kebetulan tidak bisa diikat di mesin ini: lewati dengan
            // jelas, bukan lulus diam-diam.
            Err(err) => {
                eprintln!("port {lama} tidak bisa diikat di mesin uji: {err}");
                return;
            }
        };

        engine.rebuild_specs();
        let sesudah = engine
            .state
            .php_fpm_port("8.2.20")
            .expect("port versi harus tetap tercatat");
        assert_eq!(
            sesudah, lama,
            "port tersimpan tidak boleh dipindah walau sedang dipakai program lain"
        );
        // Spesifikasi tetap memakai port tersimpan itu; kegagalan bind-nya
        // dilaporkan oleh layanannya sendiri, bukan dengan memindah nomor.
        let spec = engine
            .specs_uji()
            .into_iter()
            .find(|spec| spec.id == "php-8.2.20")
            .expect("spec versi itu harus ada");
        assert_eq!(spec.ports[0], lama);
        drop(pendudukan);
    }

    #[test]
    fn php_ini_versi_baru_disalin_sekali_dan_tidak_ditimpa() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("blog");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");

        // php.ini bersama yang sudah disetel pengguna.
        let bersama = engine.layout().etc().join("php.ini");
        std::fs::create_dir_all(engine.layout().etc()).expect("etc");
        std::fs::write(&bersama, "memory_limit = 512M\n").expect("ini bersama");

        engine.set_site_php("blog", "8.2.20").expect("versi blog");
        engine.rebuild_specs();
        let khusus = engine
            .layout()
            .etc()
            .join("php")
            .join("8.2.20")
            .join("php.ini");
        assert!(khusus.is_file(), "php.ini versi harus disalin");
        assert_eq!(
            std::fs::read_to_string(&khusus).expect("isi"),
            "memory_limit = 512M\n"
        );
        let log = std::fs::read_to_string(engine.layout().logs().join("larasan.log")).expect("log");
        assert!(
            log.contains("was copied once from"),
            "penyalinan harus tercatat: {log}"
        );

        // Setelan versi itu diubah; pemakaian berikutnya tidak boleh menimpa.
        std::fs::write(&khusus, "memory_limit = 128M\n").expect("ubah");
        engine.rebuild_specs();
        assert_eq!(
            std::fs::read_to_string(&khusus).expect("isi"),
            "memory_limit = 128M\n",
            "php.ini versi tidak boleh ditimpa lagi"
        );
    }

    #[test]
    fn init_mariadb_memakai_alat_instalasi_kalau_paketnya_punya() {
        let dir = crate::testutil::tempdir_aman();
        let base = dir.path().join("mariadb-11.4.4");
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        // Paket MariaDB 11.x: alatnya bernama mariadb-install-db.exe, bukan
        // mysql_install_db.exe seperti paket lama.
        std::fs::write(bin.join("mariadb-install-db.exe"), "stub").expect("alat");
        let data = dir.path().join("data-mysql");
        let tmp = dir.path().join("tmp");

        let cmd = perintah_init_mariadb(&base, &data, &tmp).expect("perintah");
        let program = cmd.get_program().to_string_lossy().to_string();
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert!(
            program.ends_with("mariadb-install-db.exe"),
            "alat instalasi yang ada di paket harus dipakai: {program}"
        );
        assert!(
            args.iter().any(|arg| arg.starts_with("--datadir=")),
            "datadir harus diberikan: {args:?}"
        );
        assert!(
            !args.iter().any(|arg| arg.starts_with("--basedir=")),
            "alat instalasi menolak --basedir: {args:?}"
        );
    }

    #[test]
    fn init_mariadb_memakai_server_bootstrap_kalau_tidak_ada_alat_instalasi() {
        let dir = crate::testutil::tempdir_aman();
        let base = dir.path().join("mariadb-11.4.4");
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        // Paket Windows tanpa alat instalasi: servernya bernama mysqld.exe,
        // bukan mariadbd.exe.
        std::fs::write(bin.join("mysqld.exe"), "stub").expect("server");
        let data = dir.path().join("data-mysql");
        let tmp = dir.path().join("tmp");

        let cmd = perintah_init_mariadb(&base, &data, &tmp).expect("perintah");
        let program = cmd.get_program().to_string_lossy().to_string();
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert!(
            program.ends_with("mysqld.exe"),
            "server Windows harus dipakai untuk bootstrap: {program}"
        );
        assert!(
            args.iter().any(|arg| arg == "--bootstrap"),
            "bootstrap harus diminta: {args:?}"
        );
        assert!(
            args.iter().any(|arg| arg.starts_with("--basedir=")),
            "bootstrap butuh basedir: {args:?}"
        );
    }

    #[test]
    fn init_mariadb_tanpa_alat_instalasi_adalah_galat_bukan_sukses_senyap() {
        let dir = crate::testutil::tempdir_aman();
        let base = dir.path().join("mariadb-11.4.4");
        std::fs::create_dir_all(base.join("bin")).expect("bin");
        let data = dir.path().join("data-mysql");
        let tmp = dir.path().join("tmp");

        let err = perintah_init_mariadb(&base, &data, &tmp)
            .expect_err("tanpa alat instalasi harus galat, bukan Ok");
        let pesan = err.to_string();
        assert!(
            pesan.contains("could not be initialised") && pesan.contains("mariadb-install-db.exe"),
            "galat harus menyebut sebab dan alat yang dicari: {pesan}"
        );
        assert!(
            pesan.contains(&base.join("bin").display().to_string()),
            "galat harus menyebut folder yang diperiksa: {pesan}"
        );
        // Pengguna tidak perlu memasang ulang aplikasi: percobaan berikutnya
        // terjadi sendiri pada Start all, dan galatnya harus mengatakan itu.
        assert!(
            pesan.contains("tries again on the next Start all")
                && pesan.contains("does not need to be reinstalled"),
            "galat harus menyebut percobaan ulang tanpa pasang ulang aplikasi: {pesan}"
        );
    }

    #[test]
    fn start_all_hanya_menyalakan_versi_php_yang_dipakai() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko", "kosong"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("mkdir");
            std::fs::write(root.join("index.php"), "<?php").expect("index");
        }
        // Tiga versi terpasang, dua dipakai.
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.1.0", "8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        // Port disiapkan uji ini sendiri, bukan hasil memindai port bebas:
        // hasilnya harus sama di mesin mana pun.
        engine.state_mut().set_php_fpm_port("8.2.20", 9112);
        engine.state_mut().set_php_fpm_port("8.3.14", 9113);
        engine.set_site_php("toko", "8.2.20").expect("versi toko");

        // Start All menyalakan tepat spesifikasi yang dibangun di sini: satu
        // FPM per versi yang dipakai, dan tidak ada untuk 8.1.0 yang terpasang
        // tetapi tidak dipakai situs mana pun.
        engine.rebuild_specs();
        let mut id_php: Vec<String> = engine
            .specs_uji()
            .into_iter()
            .map(|spec| spec.id)
            .filter(|id| id == "php" || id.starts_with("php-"))
            .collect();
        id_php.sort();
        assert_eq!(
            id_php,
            vec!["php".to_string(), "php-8.2.20".to_string()],
            "hanya versi yang dipakai yang boleh disiapkan"
        );

        // Port tiap versi berbeda dan stabil kalau spesifikasi dibangun ulang.
        let port_sebelum: Vec<u16> = engine
            .specs_uji()
            .into_iter()
            .filter(|spec| spec.id == "php" || spec.id.starts_with("php-"))
            .map(|spec| spec.ports[0])
            .collect();
        engine.rebuild_specs();
        let port_sesudah: Vec<u16> = engine
            .specs_uji()
            .into_iter()
            .filter(|spec| spec.id == "php" || spec.id.starts_with("php-"))
            .map(|spec| spec.ports[0])
            .collect();
        assert_eq!(port_sebelum, port_sesudah, "port tidak boleh berubah-ubah");
        let mut urut = port_sebelum.clone();
        urut.sort();
        assert_eq!(
            urut,
            vec![9112, 9113],
            "port harus berasal dari state yang disiapkan uji: {port_sebelum:?}"
        );
        assert_eq!(
            port_sebelum.len(),
            2,
            "dua versi harus punya dua port berbeda"
        );
        assert_ne!(port_sebelum[0], port_sebelum[1]);
    }

    #[test]
    fn kegagalan_satu_versi_hanya_dicatat_pada_situs_yang_memakainya() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("mkdir");
            std::fs::write(root.join("index.php"), "<?php").expect("index");
        }
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        engine.set_site_php("blog", "8.2.20").expect("versi blog");

        // Versi 8.2.20 gagal dinyalakan; 8.3.14 berhasil. Kegagalan satu versi
        // tidak boleh menjatuhkan yang lain.
        let mut laporan = ActionReport::default();
        laporan.failed.push("php-8.2.20: exit code 1".to_string());
        laporan.started.push("php".to_string());
        engine.catat_hasil_php(&laporan);

        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog");
        assert_eq!(blog.php_version.as_deref(), Some("8.2.20"));
        let masalah = blog
            .php_masalah
            .clone()
            .expect("situs yang versinya gagal harus punya masalah");
        assert!(masalah.contains("8.2.20"), "{masalah}");
        assert!(masalah.contains("could not start"), "{masalah}");

        let toko = situs
            .iter()
            .find(|situs| situs.name == "toko")
            .expect("toko");
        assert_eq!(toko.php_version, None, "toko memakai versi aktif");
        assert_eq!(
            toko.php_masalah, None,
            "situs dengan versi lain tidak boleh ikut dilaporkan bermasalah"
        );

        // Berhasil dinyalakan lagi: masalah lama tidak boleh menempel.
        let mut pulih = ActionReport::default();
        pulih.started.push("php-8.2.20".to_string());
        engine.catat_hasil_php(&pulih);
        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog");
        assert_eq!(blog.php_masalah, None, "masalah lama harus hilang");

        // Menghentikan versi itu juga mengosongkan masalahnya.
        let mut gagal_lagi = ActionReport::default();
        gagal_lagi
            .failed
            .push("php-8.2.20: exit code 1".to_string());
        engine.catat_hasil_php(&gagal_lagi);
        let _ = engine.stop_service("php-8.2.20");
        let situs = engine.sites().expect("sites");
        let blog = situs
            .iter()
            .find(|situs| situs.name == "blog")
            .expect("blog");
        assert_eq!(
            blog.php_masalah, None,
            "sesudah dihentikan tidak ada masalah"
        );
    }

    #[test]
    fn menghentikan_satu_versi_tidak_mematikan_versi_lain() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for nama in ["blog", "toko"] {
            let root = engine.layout().www().join(nama);
            std::fs::create_dir_all(&root).expect("mkdir");
            std::fs::write(root.join("index.php"), "<?php").expect("index");
        }
        let php_dir = engine.layout().component_dir("php");
        for versi in ["8.2.20", "8.3.14"] {
            let dir = php_dir.join(versi);
            std::fs::create_dir_all(&dir).expect("folder versi");
            std::fs::write(dir.join("php-cgi.exe"), "").expect("exe versi");
        }
        engine.state_mut().set_active("php", "8.2.20");
        engine.state_mut().set_active("php", "8.3.14");
        engine.set_site_php("toko", "8.2.20").expect("versi toko");

        engine.rebuild_specs();
        let status = engine.statuses_uji();
        let versi_aktif = status
            .iter()
            .find(|status| status.id == "php")
            .map(|status| status.id.clone());
        let versi_lain = status
            .iter()
            .find(|status| status.id == "php-8.2.20")
            .map(|status| status.id.clone());
        assert!(
            versi_aktif.is_some() && versi_lain.is_some(),
            "dua FPM harus ada"
        );

        // Menghentikan satu versi hanya menyentuh id itu.
        let _ = engine.stop_service("php-8.2.20");
        let sesudah = engine.statuses_uji();
        let aktif_sesudah = sesudah.iter().find(|status| status.id == "php");
        assert!(
            aktif_sesudah.is_some(),
            "versi aktif tidak boleh ikut hilang saat versi lain dihentikan"
        );
    }

    #[test]
    fn daftar_backup_menampilkan_berkas_hilang_dan_manifest_rusak() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("mkdir");
        std::fs::write(backups.join("mysql-blog-1.sql"), "x").expect("berkas");
        std::fs::write(
            backups.join("manifest.json"),
            r#"{"version":1,"entries":[
                {"file":"mysql-blog-1.sql","engine":"mysql","database":"blog","created_at":10},
                {"file":"sudah-dihapus.sql","engine":"mysql","database":"blog","created_at":20}
            ]}"#,
        )
        .expect("manifest");

        let daftar = engine.backups();
        assert_eq!(
            daftar.len(),
            2,
            "backup yang berkasnya hilang tetap ditampilkan, bukan disembunyikan"
        );
        let ada = daftar
            .iter()
            .find(|(entry, _)| entry.file == "mysql-blog-1.sql")
            .expect("backup yang ada harus terdaftar");
        assert_eq!(ada.0.database, "blog");
        assert!(ada.1.is_file(), "path harus menunjuk berkasnya");
        let hilang = daftar
            .iter()
            .find(|(entry, _)| entry.file == "sudah-dihapus.sql")
            .expect("backup yang hilang harus tetap terdaftar");
        assert!(
            !hilang.1.is_file(),
            "berkas yang hilang dilaporkan sebagai tidak ada, bukan disembunyikan"
        );

        // Manifest rusak: daftar kosong, bukan galat.
        std::fs::write(backups.join("manifest.json"), "{bukan json").expect("rusak");
        assert!(engine.backups().is_empty());
    }

    #[test]
    fn cadangan_postgres_lama_tidak_ditawarkan_untuk_restore() {
        let dir = crate::testutil::tempdir_aman();
        let engine = engine_di(dir.path());
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("mkdir");
        std::fs::write(
            backups.join("mysql-blog-1700000000.sql"),
            "CREATE TABLE x();\n",
        )
        .expect("berkas mysql");
        std::fs::write(backups.join("postgres-toko-1700000100.sql"), "PGDMP").expect("berkas pg");
        std::fs::write(
            backups.join("manifest.json"),
            r#"{"version":1,"entries":[
                {"file":"mysql-blog-1700000000.sql","engine":"mysql","database":"blog","created_at":10},
                {"file":"postgres-toko-1700000100.sql","engine":"postgres","database":"toko","created_at":20}
            ]}"#,
        )
        .expect("manifest");

        let daftar = engine.backups();
        assert_eq!(
            daftar.len(),
            1,
            "hanya cadangan MariaDB yang bisa dipulihkan: {daftar:?}"
        );
        assert_eq!(daftar[0].0.file, "mysql-blog-1700000000.sql");
        assert!(
            backups.join("postgres-toko-1700000100.sql").is_file(),
            "berkas cadangan PostgreSQL lama tidak boleh dihapus"
        );
    }

    #[test]
    fn pengaturan_tidak_tersimpan_kalau_sync_gagal() {
        // B-37: state disimpan setelah situs dan hosts ditulis. Kalau hosts
        // gagal, tidak boleh ada state.json yang mengaku port baru sudah aktif.
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Satu situs, supaya blok hosts benar-benar ditulis (tanpa situs,
        // tidak ada yang perlu ditulis dan sync tidak menyentuh hosts).
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        let sebelum = engine.settings();
        let mut baru = sebelum.clone();
        baru.http_port = 8081;
        // Folder induk yang tidak ada: menulis hosts di situ pasti gagal.
        baru.hosts_path = Some(dir.path().join("tidak-ada").join("hosts"));

        let pesan = engine
            .apply_settings(baru)
            .expect_err("hosts yang gagal ditulis harus jadi galat")
            .to_string();
        assert!(pesan.contains("were not saved"), "pesan: {pesan}");

        let tersimpan =
            crate::state::State::load(&engine.layout().state_file()).expect("state tersimpan");
        assert_eq!(
            tersimpan.settings.http_port, sebelum.http_port,
            "state di disk tidak boleh memuat pengaturan yang gagal"
        );
        assert_eq!(
            engine.settings().http_port,
            sebelum.http_port,
            "pengaturan di memori harus dikembalikan ke nilai lama"
        );
    }

    #[test]
    fn php_ini_bertahan_saat_versi_php_diganti() {
        // B-29: php.ini di etc/php dipakai bersama semua versi, jadi
        // pengaturan pengguna tidak hilang saat versi diganti, sementara
        // extension_dir mengikuti folder ext versi yang baru.
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for versi in ["8.3.14", "8.4.29"] {
            let vdir = engine.layout().component_version_dir("php", versi);
            std::fs::create_dir_all(vdir.join("ext")).expect("ext");
            std::fs::write(
                vdir.join("php.ini-development"),
                "; template resmi\nmemory_limit = 128M\n",
            )
            .expect("template");
            std::fs::write(vdir.join("php-cgi.exe"), "stub").expect("exe");
        }
        {
            let component = engine
                .state_mut()
                .components
                .entry("php".to_string())
                .or_default();
            component.versions = vec!["8.3.14".to_string(), "8.4.29".to_string()];
            component.active = Some("8.3.14".to_string());
        }

        engine
            .set_php_directive("memory_limit", "512M")
            .expect("set direktif");
        engine.switch_version("php", "8.4.29").expect("ganti versi");

        let isi = engine.read_php_ini().expect("baca php.ini");
        assert!(
            isi.contains("memory_limit = 512M"),
            "pengaturan harus bertahan setelah versi diganti: {isi}"
        );
        let ext = engine
            .layout()
            .component_version_dir("php", "8.4.29")
            .join("ext");
        let diinginkan = format!("\"{}\"", engine.layout().config_path(&ext));
        assert!(
            isi.contains(&diinginkan),
            "extension_dir harus menunjuk folder ext versi baru ({diinginkan}): {isi}"
        );
    }

    /// Penjalan dump tiruan untuk uji: menulis berkas cadangan pengaman
    /// sendiri, tanpa menjalankan program apa pun.
    ///
    /// Uji yang menulis program tiruan ke disk lalu menjalankannya balapan
    /// dengan fork uji lain (Text file busy). Dengan penjalan ini tidak ada
    /// berkas program yang perlu ditulis.
    #[cfg(unix)]
    struct DumpTiruan {
        isi: Option<&'static str>,
    }

    #[cfg(unix)]
    impl PenjalanDump for DumpTiruan {
        fn jalankan(&self, command: &backup::BackupCommand) -> Result<std::path::PathBuf> {
            let Some(isi) = self.isi else {
                // Sama seperti penjalan sungguhan: proses yang keluar 0 tanpa
                // menulis berkas hasil adalah kegagalan, bukan keberhasilan.
                return Err(Error::process(
                    "the dump program finished without writing the backup file".to_string(),
                ));
            };
            if let Some(induk) = command.dest.parent() {
                std::fs::create_dir_all(induk).map_err(|err| Error::io(induk, err))?;
            }
            std::fs::write(&command.dest, isi).map_err(|err| Error::io(&command.dest, err))?;
            Ok(command.dest.clone())
        }
    }

    /// Perintah dump dan restore menyebut berkas hasil, pemisah opsi, dan
    /// stdin. Murni: tidak ada proses yang dijalankan.
    #[test]
    fn perintah_dump_dan_restore_menyebut_berkas_dan_stdin() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        let settings = Settings::default();
        let root = dir.path().join("mariadb");

        let dump = backup::mysql_dump(&layout, &settings, &root, "blog");
        assert!(
            nama_berkas_sama(&dump.program, "mysqldump"),
            "program dump harus mysqldump: {}",
            dump.program.display()
        );
        assert!(
            dump.args
                .iter()
                .any(|arg| arg.starts_with("--result-file=")),
            "dump harus menulis ke berkas hasil: {:?}",
            dump.args
        );
        assert!(dump.args.iter().any(|arg| arg == "--single-transaction"));
        let pemisah = dump.args.iter().position(|arg| arg == "--");
        let nama_db = dump.args.iter().position(|arg| arg == "blog");
        assert!(
            pemisah.is_some() && nama_db.is_some() && pemisah < nama_db,
            "nama database harus sesudah pemisah opsi: {:?}",
            dump.args
        );

        let plan = backup::RestorePlan {
            database: "blog".to_string(),
            engine: "mysql".to_string(),
            dump: dump.dest.clone(),
        };
        let restore = backup::mysql_restore(&layout, &root, &settings, &plan);
        assert!(
            nama_berkas_sama(&restore.program, "mysql"),
            "program restore harus mysql: {}",
            restore.program.display()
        );
        assert!(
            !restore
                .args
                .iter()
                .any(|arg| arg.starts_with("--result-file=")),
            "restore membaca dump dari stdin, bukan dari berkas hasil: {:?}",
            restore.args
        );
        assert_eq!(
            restore.dump, dump.dest,
            "restore harus membaca dump yang diminta"
        );
    }

    /// Apakah nama berkas program ini adalah nama komponen yang dimaksud.
    ///
    /// Ekstensinya mengikuti aturan platform (`platform::exe_name`), bukan
    /// potongan teks: di Windows berkasnya `mysqldump.exe`, dan perbandingan
    /// "berakhir dengan mysqldump" selalu salah di sana.
    fn nama_berkas_sama(program: &std::path::Path, nama: &str) -> bool {
        let harapan = crate::platform::exe_name(nama);
        let ekstensi = harapan.strip_prefix(nama).unwrap_or("").to_string();
        nama_berkas_sama_dengan_ekstensi(program, nama, &ekstensi)
    }

    /// Sama seperti di atas, dengan ekstensi yang disebut langsung.
    ///
    /// Dipisah supaya kedua bentuk nama (tanpa ekstensi dan dengan `.exe`)
    /// bisa diuji di sistem mana pun, bukan hanya di sistem yang memakai
    /// bentuk itu.
    fn nama_berkas_sama_dengan_ekstensi(
        program: &std::path::Path,
        nama: &str,
        ekstensi: &str,
    ) -> bool {
        let Some(berkas) = program
            .file_name()
            .map(|berkas| berkas.to_string_lossy().to_string())
        else {
            return false;
        };
        let harapan = format!("{nama}{ekstensi}");
        // Di Windows nama berkas tidak membedakan huruf besar-kecil.
        let sama = |a: &str, b: &str| {
            if cfg!(windows) {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        let stem = program
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        sama(&berkas, &harapan) && sama(&stem, nama)
    }

    /// Pembanding nama program harus benar untuk kedua bentuk nama: tanpa
    /// ekstensi (Linux) dan dengan ekstensi (Windows).
    ///
    /// Jalur Windows-nya sendiri diverifikasi CI; di sini yang dibuktikan
    /// adalah pembandingnya, dengan kedua bentuk nama dimasukkan langsung.
    #[test]
    fn pembanding_nama_program_menerima_kedua_bentuk_nama() {
        use std::path::Path;
        // Bentuk tanpa ekstensi (Linux), dengan ekstensi disebut eksplisit:
        // memakai nama_berkas_sama di sini akan menghitung ekstensi dari
        // platform yang menjalankan uji, dan di Windows nama tanpa .exe tidak
        // pernah cocok.
        assert!(nama_berkas_sama_dengan_ekstensi(
            Path::new("/x/bin/mysqldump"),
            "mysqldump",
            ""
        ));
        assert!(nama_berkas_sama_dengan_ekstensi(
            Path::new("/x/bin/mysql"),
            "mysql",
            ""
        ));
        assert!(!nama_berkas_sama_dengan_ekstensi(
            Path::new("/x/bin/mysqldump"),
            "mysql",
            ""
        ));
        // Bentuk Windows, diuji di sistem mana pun lewat ekstensi eksplisit.
        assert!(nama_berkas_sama_dengan_ekstensi(
            Path::new("C:/x/bin/mysqldump.exe"),
            "mysqldump",
            ".exe"
        ));
        assert!(nama_berkas_sama_dengan_ekstensi(
            Path::new("C:/x/bin/mysql.exe"),
            "mysql",
            ".exe"
        ));
        assert!(!nama_berkas_sama_dengan_ekstensi(
            Path::new("C:/x/bin/mysql.exe"),
            "mysqldump",
            ".exe"
        ));
        // Kenapa bentuk eksplisit dipakai di atas: nama tanpa ekstensi tidak
        // cocok dengan harapan yang ber-ekstensi. Inilah yang membuat uji ini
        // merah di Windows waktu memakai nama_berkas_sama.
        assert!(!nama_berkas_sama_dengan_ekstensi(
            Path::new("/x/bin/mysqldump"),
            "mysqldump",
            ".exe"
        ));
        // Nama yang hanya berakhiran sama tidak boleh lolos. Ekstensinya
        // disebut eksplisit: dengan nama_berkas_sama, di Windows assertion ini
        // lulus bukan karena menolak akhiran yang mirip, tetapi karena
        // harapannya ber-ekstensi .exe sedangkan path-nya tidak.
        assert!(!nama_berkas_sama_dengan_ekstensi(
            Path::new("/x/bin/notmysqldump"),
            "mysqldump",
            ""
        ));
        assert!(!nama_berkas_sama_dengan_ekstensi(
            Path::new("C:/x/bin/notmysqldump.exe"),
            "mysqldump",
            ".exe"
        ));
    }

    /// Laporan restore hanya boleh menyebut berkas cadangan pengaman yang
    /// benar-benar ada dan berisi.
    #[cfg(unix)]
    #[test]
    fn restore_melaporkan_berkas_cadangan_yang_benar_benar_ada() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let dump = siapkan_restore(&mut engine, "mysql-blog-1700000000.sql");

        let report = engine
            .restore_backup_dengan(
                "mysql",
                "blog",
                &dump,
                true,
                &DumpTiruan {
                    isi: Some("CREATE TABLE a();\n"),
                },
            )
            .expect("restore harus berhasil");
        let jalur = report
            .safety_backup
            .clone()
            .expect("cadangan pengaman harus dilaporkan");
        let meta =
            std::fs::metadata(&jalur).expect("berkas cadangan pengaman harus benar-benar ada");
        assert!(
            meta.len() > 0,
            "berkas cadangan pengaman tidak boleh kosong"
        );
        assert_eq!(
            report.safety_bytes,
            Some(meta.len()),
            "ukuran yang dilaporkan harus ukuran berkasnya"
        );
    }

    // Kalau cadangan pengaman tidak tertulis, restore dibatalkan dan pesannya
    // tidak boleh menunjuk berkas yang tidak ada.
    #[cfg(unix)]
    #[test]
    fn restore_dibatalkan_kalau_cadangan_pengaman_kosong() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let dump = siapkan_restore(&mut engine, "mysql-blog-1700000001.sql");

        let pesan = engine
            .restore_backup_dengan("mysql", "blog", &dump, true, &DumpTiruan { isi: None })
            .expect_err("restore harus dibatalkan kalau cadangan pengaman tidak tertulis")
            .to_string();
        assert!(
            pesan.contains("could not be saved first"),
            "pesan harus menyebut cadangan pengaman: {pesan}"
        );
        assert!(
            !pesan.contains("The previous contents were saved to"),
            "pesan tidak boleh menunjuk berkas yang tidak ada: {pesan}"
        );
    }

    /// Menyiapkan engine, dump, dan komponen MariaDB untuk uji restore.
    ///
    /// Program restore (`mysql`) adalah simpul ke /bin/true, dan dump dibuat
    /// oleh penjalan tiruan, jadi tidak ada program yang ditulis di dalam uji.
    #[cfg(unix)]
    fn siapkan_restore(engine: &mut Larasan, nama_dump: &str) -> std::path::PathBuf {
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("mkdir");
        let dump = backups.join(nama_dump);
        std::fs::write(&dump, "CREATE TABLE x();\n").expect("tulis");
        crate::backup::record_backup(&dump, "blog", crate::backup::ENGINE).expect("manifest");

        let vdir = engine.layout().component_version_dir("mariadb", "11.4.2");
        std::fs::create_dir_all(vdir.join("bin")).expect("bin");
        // /bin/true mengabaikan argumen apa pun dan keluar 0, sama seperti
        // klien MariaDB yang menerima dump. Simpul tidak pernah dibuka untuk
        // ditulis, jadi tidak ada balapan dengan fork uji lain.
        std::os::unix::fs::symlink("/bin/true", vdir.join("bin").join("mysql"))
            .expect("simpul mysql");
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.2".to_string()];
            component.active = Some("11.4.2".to_string());
        }
        dump
    }

    #[test]
    fn restore_backup_menolak_tanpa_konfirmasi() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("mkdir");
        let dump = backups.join("mysql-blog-1700000000.sql");
        std::fs::write(&dump, "CREATE TABLE x();\n").expect("tulis");
        crate::backup::record_backup(&dump, "blog", crate::backup::ENGINE).expect("manifest");

        let hasil = engine.restore_backup("mysql", "blog", &dump, false);
        assert!(hasil.is_err(), "restore tanpa konfirmasi harus ditolak");

        // Konfirmasi benar, tetapi MariaDB belum terpasang: harus gagal dengan
        // pesan yang menyebut komponennya, dan tanpa meninggalkan penanda.
        let pesan = engine
            .restore_backup("mysql", "blog", &dump, true)
            .expect_err("tanpa MariaDB harus gagal")
            .to_string();
        assert!(
            pesan.contains("MariaDB"),
            "pesan harus menyebut MariaDB: {pesan}"
        );
        assert!(crate::backup::pending_restore(engine.layout()).is_none());
    }
}

/// Folder yang ikut diperiksa: akar aplikasi, dan folder yang berkasnya
/// dieksekusi atau dibaca Apache/PHP/Larasan sendiri.
const FOLDER_DIPERIKSA: [&str; 6] = ["www", "etc", "bin", "data", "tmp", "logs"];

/// Folder dependensi yang isinya tidak ditelusuri. Jumlah entrinya puluhan
/// ribu (vendor 10-30 ribu, node_modules 50-200 ribu), dan junction di
/// dalamnya bukan tanda bahaya. Foldernya sendiri tetap diperiksa sebagai
/// reparse point.
const FOLDER_DEPENDENSI: [&str; 3] = ["vendor", "node_modules", ".git"];

/// Kedalaman pemeriksaan di dalam akar situs: akar itu sendiri (sudah lewat
/// `canonicalize`), lalu isinya satu tingkat, lalu isi folder tingkat satu.
/// Di situlah `index.php`, `.htaccess`, `uploads`, `storage`, dan `public`
/// berada, jadi junction yang benar-benar dipakai Apache/PHP tertangkap tanpa
/// harus menelusuri seluruh isi situs.
const KEDALAMAN_SITUS: usize = 2;

/// Batas entri per situs, sebagai pengaman terakhir untuk situs yang tidak
/// lazim. Kalau batas ini tercapai, hasilnya dicatat: "tidak ditemukan" dan
/// "tidak selesai diperiksa" tidak boleh terlihat sama.
const BATAS_ENTRI_SITUS: usize = 2000;

/// Penjaga saat berjalan sebagai Administrator.
///
/// Folder aplikasi, dan folder di dalamnya yang dieksekusi atau ditulisi,
/// tidak boleh bisa ditulisi pengguna Windows lain: berkas yang ditaruh di
/// sana ikut berjalan dengan hak Administrator. Junction di dalam `www` juga
/// ditolak, karena isinya bisa menunjuk folder milik pengguna lain.
///
/// Pemeriksaan yang tidak bisa dilakukan diperlakukan sebagai penolakan,
/// dengan jalan keluar eksplisit lewat `LARASAN_ALLOW_UNSAFE_FOLDER=1`.
fn periksa_folder_aman(layout: &Layout, notes: &mut Vec<String>) -> Result<()> {
    periksa_folder_aman_dengan(layout, notes, true, folder_aman_diloloskan())
}

/// Inti penjaga, dengan hak Administrator sebagai parameter supaya jalur
/// menolak dan jalur meloloskan bisa dites tanpa menjalankan tes sebagai
/// Administrator.
/// Keputusan penjaga folder untuk satu folder.
///
/// Gagal-tertutup hanya untuk keadaan yang TERBUKTI berbahaya; keadaan yang
/// tidak bisa diverifikasi memakai gagal-terbuka dengan peringatan. Larasan
/// adalah alat kerja satu pengguna, dan menolak dibuka karena satu kuirk izin
/// lebih merugikan daripada menjalankannya dengan peringatan yang jelas.
#[derive(Debug, PartialEq, Eq)]
enum KeputusanIzin {
    Aman,
    Peringatkan(String),
    Blokir(String),
}

fn putuskan_izin(path: &std::path::Path, hasil: &Result<Option<bool>>) -> KeputusanIzin {
    match hasil {
        Ok(Some(true)) => KeputusanIzin::Blokir(format!(
            "other Windows users can write to {}",
            path.display()
        )),
        Ok(Some(false)) => KeputusanIzin::Aman,
        Ok(None) => KeputusanIzin::Peringatkan(format!(
            "the permissions of {} could not be read back, so they were not verified; another user might be able to write there",
            path.display()
        )),
        Err(err) => KeputusanIzin::Peringatkan(format!(
            "the permissions of {} could not be checked ({err}), so they were not verified; another user might be able to write there",
            path.display()
        )),
    }
}

fn periksa_folder_aman_dengan(
    layout: &Layout,
    notes: &mut Vec<String>,
    elevated: bool,
    diloloskan: bool,
) -> Result<()> {
    if !elevated {
        return Ok(());
    }
    let root = layout.root();
    let mut masalah: Vec<String> = Vec::new();

    if root.to_string_lossy().starts_with(r"\\") {
        masalah.push(format!(
            "the folder {} is a network path, whose share permissions cannot be checked",
            root.display()
        ));
    }

    let mut diperiksa: Vec<PathBuf> = vec![root.to_path_buf()];
    for nama in FOLDER_DIPERIKSA {
        let path = root.join(nama);
        if path.is_dir() {
            diperiksa.push(path);
        }
    }
    for path in &diperiksa {
        match putuskan_izin(path, &platform::users_can_write(path)) {
            KeputusanIzin::Aman => {}
            // Tidak bisa diverifikasi bukan bukti bahaya: pengguna diberi
            // peringatan, aplikasi tetap jalan. Yang memblokir hanya folder
            // yang TERBUKTI bisa ditulis pengguna lain.
            KeputusanIzin::Peringatkan(pesan) => notes.push(pesan),
            KeputusanIzin::Blokir(pesan) => masalah.push(pesan),
        }
    }

    masalah.extend(situs_di_luar_www(layout, notes));

    if masalah.is_empty() {
        return Ok(());
    }
    let ringkas = masalah.join("; ");
    if diloloskan {
        let pesan = format!(
            "running as Administrator even though {ringkas} (allowed by LARASAN_ALLOW_UNSAFE_FOLDER)"
        );
        // Catatan banner hilang saat banner ditutup, jadi alasannya juga
        // ditulis ke logs/security.log.
        tulis_catatan_keamanan(layout, &pesan);
        notes.push(pesan);
        return Ok(());
    }
    Err(Error::config(format!(
        "Larasan is running as Administrator, but {ringkas}. A program planted there would run with Administrator rights. Give those folders a tighter ACL and start Larasan again, for example: icacls \"{}\" /inheritance:r /grant:r *S-1-5-32-544:(OI)(CI)F *S-1-5-18:(OI)(CI)F /T (this keeps Administrators and SYSTEM and removes every other account; the same command works for any folder named above). Or set LARASAN_ALLOW_UNSAFE_FOLDER=1 to start anyway",
        root.display()
    )))
}

/// Menulis satu baris ke `logs/security.log` dengan cap waktu UTC berpenanda
/// `Z`. Berkas ini dibaca beberapa hari kemudian, jadi cap waktu tanpa
/// penanda zona mudah salah dibaca sebagai waktu lokal.
fn tulis_catatan_keamanan(layout: &Layout, pesan: &str) {
    use std::io::Write;
    let path = layout.logs().join("security.log");
    // Berkas log tidak boleh ditanam sebagai symlink, dan isinya tidak boleh
    // membawa baris baru dari nama folder yang dicatat.
    if platform::is_reparse_point(&path) {
        return;
    }
    let bersih: String = pesan
        .chars()
        .map(|huruf| if huruf.is_control() { ' ' } else { huruf })
        .collect();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{} {bersih}", crate::state::timestamp_utc_iso());
    }
}

/// Apakah pengguna memilih jalan keluar eksplisit `LARASAN_ALLOW_UNSAFE_FOLDER`.
fn folder_aman_diloloskan() -> bool {
    nilai_diloloskan(std::env::var("LARASAN_ALLOW_UNSAFE_FOLDER").ok().as_deref())
}

/// Membaca nilai jalan keluar `LARASAN_ALLOW_UNSAFE_FOLDER`.
///
/// Dipisah dari pembacaan environment supaya bisa dites tanpa mengubah
/// variabel proses, yang akan memengaruhi tes lain yang berjalan bersamaan.
fn nilai_diloloskan(nilai: Option<&str>) -> bool {
    nilai
        .map(|isi| {
            matches!(
                isi.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            )
        })
        .unwrap_or(false)
}

/// Memeriksa akar situs di dalam `www`: setiap folder situs harus benar-benar
/// berada di dalam `www` setelah seluruh junction/symlink diselesaikan, dan
/// folder yang tidak bisa dibaca dianggap temuan.
///
/// `canonicalize` menyelesaikan reparse point berapa pun kedalamannya, jadi
/// akar situs tidak perlu ditelusuri tingkat demi tingkat.
/// Akar dokumen yang tersimpan, hanya kalau subfoldernya masih ada. Folder
/// yang dihapus pengguna tidak boleh membuat vhost menunjuk folder kosong:
/// situs kembali ke akarnya sendiri.
/// Akar dokumen yang dipakai satu situs. Tiga keadaan dibedakan:
/// `None` = pengguna belum memilih, jadi aturan bawaan dipakai (public/ kalau
/// ada public/index.php); string kosong = pengguna memilih folder situs itu
/// sendiri; string berisi = subfolder pilihan pengguna.
fn akar_dokumen_efektif(root: &Path, rel: Option<&str>) -> Option<PathBuf> {
    match rel {
        None => vhost::deteksi_akar_dokumen(root).map(|sub| root.join(sub)),
        Some(rel) => akar_dokumen_tersimpan(root, Some(rel)),
    }
}

fn akar_dokumen_tersimpan(root: &Path, rel: Option<&str>) -> Option<PathBuf> {
    let rel = rel?.trim().trim_matches('/');
    if rel.is_empty() {
        return None;
    }
    vhost::validasi_akar_dokumen(root, rel).ok()
}

/// WordPress perlu satu kali simpan Permalinks supaya `.htaccess` dibuat.
fn butuh_htaccess(akar: &Path) -> bool {
    // Penanda WordPress harus benar-benar ada, dan penanda Laravel tidak boleh
    // ada: situs Laravel tidak butuh Permalinks, dan catatan yang salah tempat
    // membuat pengguna mengejar hal yang tidak ada.
    let wordpress = akar.join("wp-config.php").is_file()
        || akar.join("wp-includes").join("version.php").is_file();
    let laravel = akar.join("artisan").is_file() || akar.join("composer.json").is_file();
    wordpress && !laravel && !akar.join(".htaccess").is_file()
}

/// Ukuran yang bisa dibaca manusia, untuk menyebut besar data sebelum dipindah.
fn format_ukuran(bytes: u64) -> String {
    const SATUAN: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut nilai = bytes as f64;
    let mut satuan = 0;
    while nilai >= 1024.0 && satuan + 1 < SATUAN.len() {
        nilai /= 1024.0;
        satuan += 1;
    }
    if satuan == 0 {
        format!("{bytes} {}", SATUAN[0])
    } else {
        format!("{nilai:.1} {}", SATUAN[satuan])
    }
}

fn situs_di_luar_www(layout: &Layout, catatan: &mut Vec<String>) -> Vec<String> {
    let www = layout.www();
    let kanonik_www = match std::fs::canonicalize(&www) {
        Ok(path) => path,
        Err(err) => {
            return vec![format!(
                "the site folder {} could not be resolved ({err})",
                www.display()
            )]
        }
    };
    let entries = match std::fs::read_dir(&www) {
        Ok(entries) => entries,
        Err(err) => {
            return vec![format!(
                "the site folder {} could not be read ({err})",
                www.display()
            )]
        }
    };
    let mut masalah = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                masalah.push(format!(
                    "an entry in {} could not be read ({err})",
                    www.display()
                ));
                continue;
            }
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        match std::fs::canonicalize(&path) {
            Ok(kanonik) => {
                if !kanonik.starts_with(&kanonik_www) {
                    masalah.push(format!(
                        "the site root {} points outside {} ({})",
                        path.display(),
                        www.display(),
                        kanonik.display()
                    ));
                    continue;
                }
            }
            Err(err) => {
                masalah.push(format!(
                    "the site root {} could not be resolved ({err})",
                    path.display()
                ));
                continue;
            }
        }
        // Junction atau symlink di dalam situs juga berbahaya: berkas yang
        // ditunjuknya bisa berada di folder milik pengguna lain, dan Apache
        // atau PHP menjalankannya sebagai Administrator.
        masalah.extend(periksa_reparse_situs(&path, catatan));
    }
    masalah
}

/// Memeriksa reparse point di sekitar akar situs sampai `KEDALAMAN_SITUS`.
///
/// Folder dependensi yang dikenal tidak ditelusuri isinya, tetapi foldernya
/// sendiri tetap diperiksa: junction bernama `vendor` sama berbahayanya dengan
/// junction lain. Kalau pemeriksaan berhenti karena batas entri, itu dicatat
/// di `catatan` supaya hasilnya tidak terbaca sebagai "bersih".
fn periksa_reparse_situs(akar: &Path, catatan: &mut Vec<String>) -> Vec<String> {
    let mut masalah = Vec::new();
    let mut terperiksa = 0usize;
    let mut lengkap = true;
    let mut antre: Vec<(PathBuf, usize)> = vec![(akar.to_path_buf(), 1)];
    while let Some((dir, kedalaman)) = antre.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                masalah.push(format!("{} could not be read ({err})", dir.display()));
                continue;
            }
        };
        for entry in entries {
            if terperiksa >= BATAS_ENTRI_SITUS {
                lengkap = false;
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    masalah.push(format!(
                        "an entry in {} could not be read ({err})",
                        dir.display()
                    ));
                    continue;
                }
            };
            terperiksa += 1;
            let path = entry.path();
            if platform::is_reparse_point(&path) {
                masalah.push(format!(
                    "{} is a junction or symlink, so it can point outside the Larasan folder",
                    path.display()
                ));
                continue;
            }
            if kedalaman >= KEDALAMAN_SITUS || !path.is_dir() {
                continue;
            }
            if nama_folder_dependensi(&path) {
                continue;
            }
            antre.push((path, kedalaman + 1));
        }
        if !lengkap {
            break;
        }
    }
    if !lengkap {
        catatan.push(format!(
            "only the first {BATAS_ENTRI_SITUS} entries of site {} were checked for junctions",
            akar.display()
        ));
    }
    masalah
}

/// Apakah folder ini salah satu folder dependensi yang isinya tidak perlu
/// ditelusuri.
fn nama_folder_dependensi(path: &Path) -> bool {
    path.file_name()
        .map(|nama| {
            let nama = nama.to_string_lossy().to_ascii_lowercase();
            FOLDER_DEPENDENSI.contains(&nama.as_str())
        })
        .unwrap_or(false)
}

/// Apakah berkas konfigurasi yang sudah ada perlu dibuat ulang. Berkas yang
/// tidak memuat penanda port saat ini (mis. dibuat sebelum port diubah, atau
/// hilang setelah upgrade komponen) harus dibuat ulang; berkas yang sudah
/// benar dibiarkan apa adanya.
/// Keadaan paket Apache sebelum dinyalakan.
#[derive(Debug, Clone)]
pub enum ApacheSiap {
    Siap,
    /// Paket ada tetapi tidak lengkap: folder modules kosong atau ada modul
    /// yang dimuat sementara berkasnya tidak ada.
    PerluPerbaikan {
        server_root: std::path::PathBuf,
        jumlah_so: usize,
        modul_hilang: Vec<String>,
        /// Sebab yang bisa dibaca pengguna. Kosong berarti keadaan biasa
        /// (modul tidak lengkap); diisi untuk keadaan lain seperti conf vendor
        /// yang hilang, supaya catatan repair tidak berbunyi "0 missing".
        sebab: String,
    },
    /// Tidak ada yang bisa diperbaiki otomatis (mis. Apache tidak terpasang).
    TidakBisaDiperbaiki {
        pesan: String,
    },
}

/// Hasil pemasangan ulang satu komponen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepairReport {
    pub version: String,
    pub folder: std::path::PathBuf,
    /// Folder versi lama ada dan ditukar dengan hasil pemasangan baru.
    pub dihapus: bool,
    /// Service komponen ini dihentikan dulu karena sedang menyala.
    pub dihentikan: bool,
    /// Folder versi dipulihkan dari cadangan sisa penukaran yang terputus
    /// sebelum repair ini berjalan.
    #[serde(default)]
    pub dipulihkan: bool,
    /// Service dinyalakan lagi sesudah repair: Some(true) berhasil,
    /// Some(false) gagal, None kalau tadinya memang tidak menyala.
    #[serde(default)]
    pub dinyalakan_kembali: Option<bool>,
    /// Folder sementara atau cadangan yang gagal dibersihkan, supaya pengguna
    /// tahu ada sisa yang bisa ia hapus sendiri.
    #[serde(default)]
    pub sisa_folder: Vec<std::path::PathBuf>,
    /// Konfigurasi yang gagal disiapkan sesudah penukaran berhasil.
    #[serde(default)]
    pub config_error: Option<String>,
}

/// Berkas yang cocok dengan satu baris Include. Path relatif dihitung dari
/// ServerRoot, sama seperti Apache. Pola `*` hanya didukung di nama berkas.
/// Kalimat hasil pemasangan ulang: sebabnya, apakah folder lama dipulihkan
/// dari cadangan, apakah service dinyalakan lagi, dan apa yang masih tersisa.
fn catatan_perbaikan(
    laporan: &RepairReport,
    sebab: &str,
    jumlah_so: usize,
    jumlah_hilang: usize,
) -> String {
    let sebab = if sebab.is_empty() {
        format!(
            "its installation was incomplete ({jumlah_so} module files found, {jumlah_hilang} missing before the repair)"
        )
    } else {
        sebab.to_string()
    };
    let mut pesan = format!(
        "Apache {} was reinstalled because {sebab}.",
        laporan.version
    );
    if laporan.dipulihkan {
        pesan.push_str(
            " The version folder was first restored from the backup an interrupted repair had left behind.",
        );
    }
    match laporan.dinyalakan_kembali {
        Some(true) => pesan
            .push_str(" Apache was running before the repair and has been started again."),
        Some(false) => pesan.push_str(
            " Apache was running before the repair and could not be started again; start it from the Services list.",
        ),
        None => {}
    }
    if let Some(err) = &laporan.config_error {
        pesan.push_str(&format!(
            " Its configuration could not be prepared, so it is not ready to start: {err}"
        ));
    }
    if !laporan.sisa_folder.is_empty() {
        let daftar: Vec<String> = laporan
            .sisa_folder
            .iter()
            .map(|jalur| jalur.display().to_string())
            .collect();
        pesan.push_str(&format!(
            " These leftover folders could not be cleaned up and can be deleted by hand: {}.",
            daftar.join(", ")
        ));
    }
    pesan
}

/// Menyesuaikan nilai direktif `basedir` di my.ini ke folder versi MariaDB
/// yang aktif. Mengembalikan isi baru kalau ada yang berubah.
///
/// Hanya baris `basedir` yang disentuh, dan hanya nilainya: indentasi, komentar
/// di ujung baris, urutan baris, dan direktif lain tetap kata per kata.
/// Direktif yang tidak ada tidak ditambahkan.
fn sesuaikan_basedir(isi: &str, nilai_baru: &str) -> Option<String> {
    let mut berubah = false;
    let mut baris_baru: Vec<String> = Vec::new();
    for baris in isi.lines() {
        let tanpa_indent = baris.trim_start();
        let Some(posisi_sama_dengan) = tanpa_indent.find('=') else {
            baris_baru.push(baris.to_string());
            continue;
        };
        let kunci = tanpa_indent[..posisi_sama_dengan].trim();
        if !kunci.eq_ignore_ascii_case("basedir") {
            baris_baru.push(baris.to_string());
            continue;
        }
        let indent = &baris[..baris.len() - tanpa_indent.len()];
        let nilai = &tanpa_indent[posisi_sama_dengan + 1..];
        // Komentar di ujung baris (; atau #) dipertahankan.
        let (nilai_bagian, komentar) = match nilai.find([';', '#']) {
            Some(posisi) => (&nilai[..posisi], Some(&nilai[posisi..])),
            None => (nilai, None),
        };
        if nilai_bagian.trim().trim_matches('"') == nilai_baru {
            baris_baru.push(baris.to_string());
            continue;
        }
        let mut baru = format!(r#"{indent}{kunci}="{nilai_baru}""#);
        if let Some(komentar) = komentar {
            baru.push(' ');
            baru.push_str(komentar);
        }
        baris_baru.push(baru);
        berubah = true;
    }
    if !berubah {
        return None;
    }
    let mut hasil = baris_baru.join("\n");
    if isi.ends_with('\n') {
        hasil.push('\n');
    }
    Some(hasil)
}

/// Cadangan sisa penukaran masih bisa dipakai: untuk Apache harus ada
/// bin/httpd.exe, untuk komponen lain cukup ada isinya.
fn cadangan_layak_id(id: &str, dir: &std::path::Path) -> bool {
    if id == "apache" {
        return dir.join("bin").join("httpd.exe").is_file();
    }
    std::fs::read_dir(dir)
        .map(|mut isi| isi.next().is_some())
        .unwrap_or(false)
}

/// Cadangan sisa penukaran masih bisa dipakai: untuk Apache harus ada
/// bin/httpd.exe, untuk komponen lain cukup ada isinya.
fn cadangan_layak(component: &Component, dir: &std::path::Path) -> bool {
    if component.id == "apache" {
        return dir.join("bin").join("httpd.exe").is_file();
    }
    std::fs::read_dir(dir)
        .map(|mut isi| isi.next().is_some())
        .unwrap_or(false)
}

/// Menambahkan sisa folder yang gagal dibersihkan ke pesan galat, supaya
/// pengguna tahu ada folder besar yang tertinggal dan di mana.
fn gagal_dengan_sisa(err: Error, sisa: &[std::path::PathBuf]) -> Error {
    if sisa.is_empty() {
        return err;
    }
    let daftar: Vec<String> = sisa.iter().map(|p| p.display().to_string()).collect();
    Error::msg(format!(
        "{} (these folders could not be cleaned up and can be deleted by hand: {})",
        err.pesan_murni(),
        daftar.join(", ")
    ))
}

/// Apakah sebuah argumen Include menunjuk ke luar folder versi Apache.
///
/// Path absolut selalu di luar (ServerRoot bukan folder sistem), dan path
/// relatif yang memakai `..` untuk keluar dari folder versi juga. Larasan hanya
/// menulis berkas di dalam folder versi, jadi keduanya ditolak dan dilaporkan.
fn include_di_luar_apache(
    akar_aplikasi: &std::path::Path,
    server_root: &std::path::Path,
    pola: &str,
) -> Option<String> {
    let path = std::path::Path::new(pola);
    if path.is_absolute() {
        // Path absolut di dalam folder aplikasi (mis. etc/vhosts yang ditulis
        // Larasan sendiri) tetap diperiksa dan boleh ditulis ulang. Di luar
        // folder aplikasi bukan milik Larasan: ditolak, dilaporkan.
        let (Ok(akar), Ok(target)) = (
            std::fs::canonicalize(akar_aplikasi),
            std::fs::canonicalize(path.parent().unwrap_or(path)),
        ) else {
            return Some("the path is absolute and could not be checked".to_string());
        };
        if !target.starts_with(&akar) {
            return Some(
                "the path is absolute, outside the Larasan folder, so it is not touched"
                    .to_string(),
            );
        }
        return None;
    }
    let mut kedalaman: i32 = 0;
    for bagian in path.components() {
        match bagian {
            std::path::Component::ParentDir => {
                kedalaman -= 1;
                if kedalaman < 0 {
                    return Some("the path climbs out of the Apache version folder".to_string());
                }
            }
            std::path::Component::Normal(_) => kedalaman += 1,
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return Some("the path is absolute, outside the Apache version folder".to_string())
            }
            std::path::Component::CurDir => {}
        }
    }
    let absolut = server_root.join(path);
    // Simbol "*" membuat canonicalize gagal; periksa folder induknya saja.
    let dasar = if pola.contains('*') {
        absolut.parent().map(|p| p.to_path_buf())
    } else {
        Some(absolut.clone())
    };
    if let Some(dasar) = dasar {
        if let (Ok(akar), Ok(target)) = (
            std::fs::canonicalize(server_root),
            std::fs::canonicalize(&dasar),
        ) {
            if !target.starts_with(&akar) {
                return Some("the path points outside the Apache version folder".to_string());
            }
        }
    }
    None
}

/// Menyesuaikan satu direktif di berkas konfigurasi tanpa membuang baris lain.
///
/// B-22: dulu port berubah berarti seluruh berkas ditulis ulang dari templat,
/// sehingga komentar dan suntingan pengguna di my.ini, httpd.conf, dan
/// nginx.conf hilang. Fungsi ini hanya menyentuh baris direktif yang
/// dimaksud: baris aktif pertama diganti nilainya, baris aktif lain dengan
/// kunci yang sama dikomentari, dan semua baris lain dipertahankan apa adanya.
pub fn sesuaikan_direktif(konten: &str, kunci: &str, nilai: &str) -> String {
    let kunci_kecil = kunci.to_ascii_lowercase();
    let mut hasil: Vec<String> = Vec::new();
    let mut sudah = false;
    for baris in konten.lines() {
        let tanpa_spasi = baris.trim_start();
        let aktif = !tanpa_spasi.starts_with('#') && !tanpa_spasi.starts_with(';');
        let nama = tanpa_spasi
            .split(|c: char| c.is_whitespace() || c == '=')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if aktif && nama == kunci_kecil {
            if !sudah {
                hasil.push(format!("{kunci} = {nilai}"));
                sudah = true;
            } else {
                // Direktif ganda: hanya satu yang boleh aktif.
                hasil.push(format!("# {baris}"));
            }
            continue;
        }
        hasil.push(baris.to_string());
    }
    if !sudah {
        hasil.push(format!("{kunci} = {nilai}"));
    }
    let mut teks = hasil.join("\n");
    if konten.ends_with('\n') || !konten.is_empty() {
        teks.push('\n');
    }
    teks
}

/// B-22: apakah teks konfigurasi sudah memakai port ini pada direktif `port`
/// yang aktif. Spasi di sekitar `=` diabaikan, karena berkas yang disunting
/// tangan boleh menulis "port = 3307".
fn memakai_port(konten: &str, port: u16) -> bool {
    let diinginkan = port.to_string();
    konten.lines().any(|baris| {
        let rapi = baris.trim();
        if rapi.starts_with('#') || rapi.starts_with(';') {
            return false;
        }
        let Some((nama, nilai)) = rapi.split_once('=') else {
            return false;
        };
        nama.trim().eq_ignore_ascii_case("port") && nilai.trim() == diinginkan
    })
}

/// B-22: mengganti port di my.ini di tempat, tanpa menulis ulang berkasnya.
///
/// Hanya bagian `[mysqld]` dan `[client]` yang memakai direktif `port`.
/// Direktif pertama yang aktif diganti, direktif ganda dikomentari (hanya satu
/// yang boleh aktif), dan kalau bagiannya belum punya port, satu baris
/// ditambahkan di akhir bagian itu. Baris lain, termasuk komentar dan
/// `max_connections`, tidak disentuh. `None` kalau berkasnya tidak punya
/// bagian `[mysqld]` sama sekali: berkas seperti itu bukan my.ini yang bisa
/// disunting dengan aman.
fn sesuaikan_port_mysql(konten: &str, port: u16) -> Option<String> {
    fn target(bagian: &str) -> bool {
        bagian == "mysqld" || bagian == "client"
    }
    let mut hasil: Vec<String> = Vec::new();
    let mut bagian = String::new();
    let mut ada_mysqld = false;
    let mut sudah: Vec<String> = Vec::new();
    for baris in konten.lines() {
        let rapi = baris.trim();
        if rapi.starts_with('[') && rapi.ends_with(']') {
            if target(&bagian) && !sudah.contains(&bagian) {
                hasil.push(format!("port={port}"));
                sudah.push(bagian.clone());
            }
            bagian = rapi
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_ascii_lowercase();
            if bagian == "mysqld" {
                ada_mysqld = true;
            }
            hasil.push(baris.to_string());
            continue;
        }
        let aktif = !rapi.starts_with('#') && !rapi.starts_with(';');
        let nama = rapi
            .split(|c: char| c.is_whitespace() || c == '=')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if aktif && nama == "port" && target(&bagian) {
            if !sudah.contains(&bagian) {
                hasil.push(format!("port={port}"));
                sudah.push(bagian.clone());
            } else {
                hasil.push(format!("# {baris}"));
            }
            continue;
        }
        hasil.push(baris.to_string());
    }
    if target(&bagian) && !sudah.contains(&bagian) {
        hasil.push(format!("port={port}"));
    }
    if !ada_mysqld {
        return None;
    }
    let mut teks = hasil.join("\n");
    if konten.ends_with('\n') || !konten.is_empty() {
        teks.push('\n');
    }
    Some(teks)
}

/// Semua berkas di dalam folder Include, rekursif dengan batas kedalaman.
fn kumpulkan_berkas_folder(
    dir: &std::path::Path,
    kedalaman: usize,
    hasil: &mut Vec<std::path::PathBuf>,
) {
    if kedalaman > 4 {
        return;
    }
    let Ok(isi) = std::fs::read_dir(dir) else {
        return;
    };
    let mut jalur: Vec<std::path::PathBuf> = isi.flatten().map(|item| item.path()).collect();
    jalur.sort();
    for satu in jalur {
        if satu.is_dir() {
            kumpulkan_berkas_folder(&satu, kedalaman + 1, hasil);
        } else if satu.is_file() {
            hasil.push(satu);
        }
    }
}

fn berkas_include(server_root: &std::path::Path, pola: &str) -> Vec<std::path::PathBuf> {
    let path = std::path::Path::new(pola);
    let absolut = if path.is_absolute() {
        path.to_path_buf()
    } else {
        server_root.join(path)
    };
    let teks = absolut.to_string_lossy().to_string();
    if !teks.contains('*') {
        if absolut.is_file() {
            return vec![absolut];
        }
        // Apache menerima folder di Include dan memuat semua berkas di
        // dalamnya. Dulu argumen berbentuk folder menghasilkan daftar kosong,
        // jadi Listen di dalamnya lolos tanpa suara. Ditelusuri dengan batas
        // kedalaman supaya folder yang bersarang tidak berputar selamanya.
        if absolut.is_dir() {
            let mut hasil = Vec::new();
            kumpulkan_berkas_folder(&absolut, 0, &mut hasil);
            hasil.sort();
            return hasil;
        }
        return Vec::new();
    }
    let Some(folder) = absolut.parent() else {
        return Vec::new();
    };
    let Some(nama) = absolut.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return Vec::new();
    };
    let (awal, akhir) = match nama.split_once('*') {
        Some((awal, akhir)) => (awal.to_string(), akhir.to_string()),
        None => return Vec::new(),
    };
    let Ok(isi) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut hasil: Vec<std::path::PathBuf> = isi
        .filter_map(|item| item.ok())
        .map(|item| item.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.file_name()
                .map(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with(&awal) && n.ends_with(&akhir)
                })
                .unwrap_or(false)
        })
        .collect();
    hasil.sort();
    hasil
}

/// Jumlah berkas .so di folder modules sebuah paket Apache.
fn jumlah_modul(server_root: &std::path::Path) -> usize {
    std::fs::read_dir(server_root.join("modules"))
        .map(|isi| {
            isi.filter_map(|item| item.ok())
                .filter(|item| {
                    item.path()
                        .extension()
                        .map(|ext| ext.eq_ignore_ascii_case("so"))
                        .unwrap_or(false)
                })
                .count()
        })
        .unwrap_or(0)
}

/// Modul yang dibutuhkan vhost dan SSL buatan Larasan: rewrite untuk aturan
/// .htaccess, proxy dan proxy_fcgi untuk PHP-FPM, headers, ssl, dan
/// socache_shmcb untuk sesi TLS.
const MODUL_WAJIB: [(&str, &str); 6] = [
    ("rewrite_module", "mod_rewrite.so"),
    ("proxy_module", "mod_proxy.so"),
    ("proxy_fcgi_module", "mod_proxy_fcgi.so"),
    ("headers_module", "mod_headers.so"),
    ("ssl_module", "mod_ssl.so"),
    ("socache_shmcb_module", "mod_socache_shmcb.so"),
];

/// Apakah ada modul wajib yang berkasnya ada tetapi belum dimuat httpd.conf
/// ini. Konfigurasi dari versi Larasan lama menulis komentar "# LoadModule"
/// sehingga modul-modul ini tidak pernah menyala; berkas konfigurasi seperti
/// itu harus dibuat ulang, bukan dipakai terus.
fn modul_wajib_belum_aktif(text: &str, server_root: &std::path::Path) -> bool {
    MODUL_WAJIB.iter().any(|(nama, berkas)| {
        server_root.join("modules").join(berkas).exists()
            && !text.lines().any(|baris| {
                baris
                    .trim_start()
                    .starts_with(&format!("LoadModule {nama} "))
            })
    })
}

fn conf_needs_rewrite(path: &std::path::Path, markers: &[String]) -> bool {
    match std::fs::read_to_string(path) {
        // Semua penanda harus ada. Satu penanda saja tidak cukup: httpd.conf
        // memuat port HTTP DAN port HTTPS, dan berkas yang hanya cocok pada
        // port HTTP dulu tidak ditulis ulang saat port HTTPS berubah,
        // sehingga Apache tetap mendengarkan port lama sementara vhost situs
        // sudah menunjuk port baru.
        Ok(text) => markers.iter().any(|marker| !text.contains(marker)),
        // Berkas tidak ada: tidak ada yang perlu ditulis ulang di sini.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        // Berkas ada tetapi tidak bisa dibaca (izin, terkunci antivirus).
        // Itu bukan "sudah benar": anggap perlu ditulis ulang supaya
        // kegagalannya terlihat, bukan lolos sebagai pengaturan tersimpan.
        Err(_) => true,
    }
}

/// Apakah perubahan pengaturan menuntut service dihentikan dan dimulai lagi.
/// Tema, TLD, hosts_path, dan autostart tidak mengubah konfigurasi service.
fn settings_need_restart(before: &Settings, after: &Settings) -> bool {
    before.http_port != after.http_port
        || before.https_port != after.https_port
        || before.mysql_port != after.mysql_port
        || before.php_fastcgi_port != after.php_fastcgi_port
        || before.web_server != after.web_server
        || before.system_php_dir != after.system_php_dir
}

#[cfg(test)]
mod tests_baru {
    use super::*;
    use crate::state::State;

    fn engine_di(dir: &std::path::Path) -> Larasan {
        // Tes ini tidak menguji penjaga folder aman; ACL folder temp runner
        // bukan urusannya. Jalan keluar resmi aplikasi dipakai supaya hasilnya
        // tidak bergantung pada mesin.
        crate::testutil::loloskan_penjaga();
        let layout = Layout::new(dir);
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.join("hosts-uji"));
        state.save(&layout.state_file()).expect("simpan state");
        Larasan::open(layout).expect("buka engine")
    }

    #[test]
    fn ganti_tema_tidak_menuntut_restart() {
        let before = Settings::default();
        let mut after = before.clone();
        after.theme = "dark".to_string();
        after.tld = "dev".to_string();
        assert!(
            !settings_need_restart(&before, &after),
            "tema dan TLD tidak boleh menghentikan service"
        );

        let mut port = before.clone();
        port.http_port = 8080;
        assert!(settings_need_restart(&before, &port));

        let mut web = before.clone();
        web.web_server = "nginx".to_string();
        assert!(settings_need_restart(&before, &web));
    }

    #[test]
    fn pengaturan_parsial_dari_webview_sah() {
        let settings: Settings =
            serde_json::from_str(r#"{"theme":"dark"}"#).expect("payload parsial harus diterima");
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.http_port, Settings::default().http_port);
    }

    #[test]
    fn inisialisasi_database_idempoten_tanpa_komponen() {
        let folder = crate::testutil::tempdir_aman();
        let dir = folder.path();
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        let mut engine = engine_di(dir);
        // Tanpa komponen terpasang tidak ada yang perlu diinisialisasi, dan
        // pemanggilan berulang tidak boleh gagal atau menjalankan proses.
        engine
            .ensure_database_initialised("mysql")
            .expect("mysql tanpa komponen bukan galat");
        engine
            .ensure_database_initialised("apache")
            .expect("service lain diabaikan");
    }

    #[cfg(unix)]
    #[test]
    fn datadir_dengan_penanda_tidak_diinisialisasi_ulang() {
        use std::os::unix::fs::PermissionsExt;

        let folder = crate::testutil::tempdir_aman();
        let dir = folder.path();
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        // MariaDB tiruan: installer yang meninggalkan jejak kalau dijalankan.
        let vdir = layout.component_version_dir("mariadb", "11.4.4");
        std::fs::create_dir_all(vdir.join("bin")).expect("bin");
        let jejak = dir.join("installer-dijalankan.txt");
        let installer = vdir.join("bin").join("mysql_install_db.exe");
        std::fs::write(
            &installer,
            format!("#!/bin/sh\ntouch '{}'\n", jejak.display()),
        )
        .expect("tulis installer");
        std::fs::set_permissions(&installer, std::fs::Permissions::from_mode(0o755))
            .expect("izin eksekusi");

        let mut engine = engine_di(dir);
        {
            let component = engine
                .state_mut()
                .components
                .entry("mariadb".to_string())
                .or_default();
            component.versions = vec!["11.4.4".to_string()];
            component.active = Some("11.4.4".to_string());
        }

        // Percobaan pertama menjalankan installer dan menulis penanda.
        engine
            .ensure_database_initialised("mysql")
            .expect("init pertama");
        assert!(jejak.is_file(), "installer harus dijalankan sekali");
        std::fs::remove_file(&jejak).expect("hapus jejak");

        // Penanda membuat langkah ini tidak diulang.
        engine
            .ensure_database_initialised("mysql")
            .expect("init kedua");
        assert!(
            !jejak.exists(),
            "penanda harus membuat inisialisasi datadir dilewati"
        );
    }

    #[test]
    fn sisa_postgres_dibersihkan_dan_desired_running_postgres_tidak_galat() {
        let folder = crate::testutil::tempdir_aman();
        let dir = folder.path();
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        // State dari versi yang masih mengelola PostgreSQL: port-nya sudah
        // tidak ada, dan service postgres masih tercatat ingin menyala.
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.join("hosts-uji"));
        state.desired_running.insert("postgres".to_string(), true);
        state.save(&layout.state_file()).expect("simpan state");
        std::fs::create_dir_all(layout.data().join("postgres")).expect("data pg");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");
        std::fs::write(layout.secrets().join("postgres-password.txt"), "rahasia\n").expect("sandi");

        // Membuka aplikasi tidak boleh galat, dan sisa PostgreSQL dibersihkan.
        let mut engine = engine_di(dir);
        assert!(
            !layout.data().join("postgres").exists(),
            "data/postgres harus dibersihkan saat aplikasi dibuka"
        );
        assert!(!layout.secrets().join("postgres-password.txt").exists());
        assert!(
            engine
                .state()
                .load_notes
                .iter()
                .any(|note| note.contains("PostgreSQL leftovers removed")),
            "banner harus menyebut pembersihan: {:?}",
            engine.state().load_notes
        );

        // desired_running yang masih memuat "postgres" tidak boleh galat.
        let notes = engine.resume_desired();
        assert!(
            notes.iter().all(|note| !note.contains("postgres")),
            "service tanpa spec harus dilewati tanpa catatan galat: {notes:?}"
        );

        // Snapshot tetap bisa disusun, dan hanya MariaDB yang dilaporkan.
        let snapshot = engine.snapshot();
        assert_eq!(snapshot.databases.len(), 1);
        assert_eq!(snapshot.databases[0].engine, "mysql");
    }

    #[test]
    fn catatan_keamanan_memakai_cap_waktu_utc_berpenanda() {
        let folder = crate::testutil::tempdir_aman();
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        tulis_catatan_keamanan(&layout, "baris pertama\nbaris kedua");
        let isi = std::fs::read_to_string(layout.logs().join("security.log")).expect("log");
        assert_eq!(
            isi.lines().count(),
            1,
            "satu pesan harus jadi satu baris: {isi}"
        );
        let baris = isi.lines().next().expect("baris");
        let cap = baris.split(' ').next().expect("cap waktu");
        assert!(
            cap.ends_with('Z') && cap.contains('T'),
            "cap waktu harus UTC berpenanda Z: {baris}"
        );
        assert!(
            isi.contains("baris pertama baris kedua"),
            "baris baru dari pesan harus dilipat: {isi}"
        );
    }

    #[test]
    fn penjaga_tidak_berjalan_tanpa_hak_administrator() {
        let folder = crate::testutil::tempdir_aman();
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        let mut catatan = Vec::new();
        periksa_folder_aman_dengan(&layout, &mut catatan, false, false)
            .expect("tanpa hak Administrator penjaga dilewati");
        assert!(catatan.is_empty());
    }

    #[test]
    fn pemeriksaan_situs_yang_tidak_selesai_dicatat() {
        // "Tidak ada temuan" dan "tidak selesai diperiksa" harus bisa
        // dibedakan: situs dengan ribuan entri memberi catatan, bukan diam.
        let folder = crate::testutil::tempdir_aman();
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        let situs = layout.www().join("besar");
        std::fs::create_dir_all(&situs).expect("mkdir");
        for nomor in 0..(BATAS_ENTRI_SITUS + 5) {
            std::fs::write(situs.join(format!("berkas-{nomor}.txt")), "x").expect("berkas");
        }
        let mut catatan = Vec::new();
        let masalah = situs_di_luar_www(&layout, &mut catatan);
        assert!(masalah.is_empty(), "tidak ada junction: {masalah:?}");
        assert_eq!(catatan.len(), 1, "harus ada satu catatan: {catatan:?}");
        assert!(
            catatan[0].contains("only the first") && catatan[0].contains("besar"),
            "catatan harus menyebut situs dan batasnya: {catatan:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn junction_di_dalam_situs_dilaporkan() {
        let folder = crate::testutil::tempdir_aman();
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        let situs = layout.www().join("blog");
        std::fs::create_dir_all(situs.join("public").join("aset")).expect("mkdir");
        std::os::unix::fs::symlink("/etc", situs.join("public").join("luar")).expect("symlink");
        let mut catatan = Vec::new();
        let masalah = situs_di_luar_www(&layout, &mut catatan);
        assert!(
            masalah
                .iter()
                .any(|baris| baris.contains("junction or symlink")),
            "junction dua tingkat di dalam situs harus tertangkap: {masalah:?}"
        );
        assert!(catatan.is_empty(), "pemeriksaan harus selesai: {catatan:?}");
    }

    #[cfg(unix)]
    #[test]
    fn folder_dependensi_diperiksa_tetapi_isinya_tidak_ditelusuri() {
        let folder = crate::testutil::tempdir_aman();
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        // Isi vendor tidak ditelusuri: symlink di dalamnya bukan temuan.
        let situs = layout.www().join("blog");
        std::fs::create_dir_all(situs.join("vendor").join("paket")).expect("mkdir");
        std::os::unix::fs::symlink("/etc", situs.join("vendor").join("paket").join("luar"))
            .expect("symlink");
        let mut catatan = Vec::new();
        let masalah = situs_di_luar_www(&layout, &mut catatan);
        assert!(
            masalah.is_empty(),
            "isi vendor tidak ditelusuri: {masalah:?}"
        );

        // Foldernya sendiri tetap diperiksa: vendor yang berupa junction ditolak.
        let lain = layout.www().join("toko");
        std::fs::create_dir_all(&lain).expect("mkdir");
        std::os::unix::fs::symlink("/etc", lain.join("vendor")).expect("symlink");
        let masalah = situs_di_luar_www(&layout, &mut catatan);
        assert!(
            masalah
                .iter()
                .any(|baris| baris.contains("vendor") && baris.contains("junction or symlink")),
            "folder dependensi yang berupa junction harus tertangkap: {masalah:?}"
        );
    }

    /// Tiga keadaan penjaga: terbukti berbahaya memblokir, aman lolos,
    /// tidak bisa diverifikasi hanya memberi peringatan. Uji ini merah kalau
    /// "tidak bisa diverifikasi" kembali diperlakukan sebagai bahaya.
    #[test]
    fn putuskan_izin_membedakan_terbukti_berbahaya_dari_tidak_terverifikasi() {
        let path = std::path::Path::new("C:\\Larasan");
        assert_eq!(
            putuskan_izin(path, &Ok(Some(true))),
            KeputusanIzin::Blokir(format!(
                "other Windows users can write to {}",
                path.display()
            ))
        );
        assert_eq!(putuskan_izin(path, &Ok(Some(false))), KeputusanIzin::Aman);
        for hasil in [
            Ok(None),
            Err(Error::process(
                "the permissions could not be read back: Access is denied. (os error 5)"
                    .to_string(),
            )),
        ] {
            match putuskan_izin(path, &hasil) {
                KeputusanIzin::Peringatkan(pesan) => {
                    assert!(
                        pesan.contains("were not verified"),
                        "peringatan harus menyebut izin tidak terverifikasi: {pesan}"
                    );
                }
                lain => panic!("tidak bisa diverifikasi bukan bahaya, dapat {lain:?}"),
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn penjaga_menerima_folder_yang_acl_nya_disempitkan_tes() {
        // Folder di bawah %TEMP% bukan keadaan yang sah: induknya bisa ditulis
        // pengguna lain, dan penjaga menolaknya dengan benar (runner CI
        // berjalan sebagai Administrator, jadi seluruh rantai induk diperiksa).
        // Tes membuat akarnya sendiri di akar drive, tempat hanya Administrator
        // yang bisa menulis, lalu menyempitkan ACL folder yang ia buat.
        let akar_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        let unik = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let folder = std::path::PathBuf::from(format!("{akar_drive}\\"))
            .join(format!("larasan-uji-{}-{unik}", std::process::id()));
        // Folder di akar drive dibersihkan lewat penjaga, jadi ia tetap hilang
        // walau assertion gagal di tengah: runner CI dipakai berulang, dan
        // folder sisa di C:\ akan menumpuk di sana.
        struct BersihkanDiAkar(std::path::PathBuf);
        impl Drop for BersihkanDiAkar {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _bersih = BersihkanDiAkar(folder.clone());
        std::fs::create_dir_all(&folder).expect("folder di akar drive");
        crate::testutil::sempitkan_acl(&folder);
        let layout = Layout::new(&folder);
        layout.ensure().expect("layout");
        let mut catatan = Vec::new();
        let hasil = periksa_folder_aman_dengan(&layout, &mut catatan, true, false);
        hasil.expect("folder yang ACL-nya sudah sempit harus diterima penjaga");
        assert!(
            catatan.is_empty(),
            "folder sempit tidak boleh menghasilkan catatan: {catatan:?}"
        );
    }

    /// Pasangan negatifnya: folder yang induknya bisa ditulis pengguna lain
    /// harus ditolak. Kedua arah diuji supaya penjaga tidak bisa dibalik tanpa
    /// ada uji yang merah.
    #[cfg(windows)]
    #[test]
    fn penjaga_menolak_folder_yang_induknya_bisa_ditulis_pengguna_lain() {
        let folder = tempfile::tempdir().expect("tempdir");
        let longgar = folder.path().join("larasan");
        std::fs::create_dir_all(&longgar).expect("folder");
        // Keadaan yang harus ditolak harus benar-benar disiapkan: folder ini
        // dibuat bisa ditulisi grup Users. Sebelumnya uji ini justru
        // MENYEMPITKAN ACL-nya, jadi penjaga meloloskan folder yang memang aman
        // dan ujinya gagal karena keadaannya tidak pernah ada.
        crate::testutil::longgarkan_acl(&longgar);
        let layout = Layout::new(&longgar);
        // Folder harus lengkap sebelum penjaga diperiksa: tanpa ini penjaga
        // berhenti lebih dulu karena folder yang belum ada tidak bisa
        // diresolusi, dan yang diuji jadi bukan penolakan hak akses.
        layout.ensure().expect("layout");
        // ensure() membuat subfolder baru yang mewarisi ACL induknya, jadi
        // folder yang diperiksa tetap terbuka. Dipastikan lagi sesudahnya.
        crate::testutil::longgarkan_acl(&longgar);
        let mut catatan = Vec::new();
        let hasil = periksa_folder_aman_dengan(&layout, &mut catatan, true, false);
        let pesan = match hasil {
            Ok(()) => {
                panic!("folder yang induknya bisa ditulis pengguna lain harus ditolak penjaga")
            }
            Err(err) => err.to_string(),
        };
        // Pesan yang benar-benar keluar penjaga sekarang: satu kalimat per
        // folder yang terbukti bisa ditulis pengguna lain, dan kalimat penutup
        // yang menyebut apa yang harus dilakukan. Catatan terpisah tidak
        // dituntut: penolakan yang pasti tidak butuh peringatan tambahan.
        assert!(
            pesan.contains("other Windows users can write to"),
            "penolakan harus menyebut folder yang bisa ditulis pengguna lain: {pesan}"
        );
        assert!(
            pesan.to_lowercase().contains("administrator"),
            "penolakan harus menyebut sebabnya menjalankan sebagai Administrator: {pesan}"
        );
    }

    /// Jalur yang tidak bisa diresolusi juga harus MENOLAK, bukan meloloskan.
    /// Penjaganya bekerja; yang diuji di sini adalah arah penolakannya, bukan
    /// kalimatnya, karena kalimatnya menyebut sebab yang berbeda.
    #[cfg(windows)]
    #[test]
    fn penjaga_menolak_walau_jalur_tidak_bisa_diresolusi() {
        let folder = tempfile::tempdir().expect("tempdir");
        let belum_ada = folder.path().join("larasan-belum-ada");
        let layout = Layout::new(&belum_ada);
        // Sengaja tanpa layout.ensure(): folder www belum ada, jadi penjaga
        // tidak bisa memeriksa isinya dan harus menolak, bukan meloloskan.
        let mut catatan = Vec::new();
        let hasil = periksa_folder_aman_dengan(&layout, &mut catatan, true, false);
        assert!(
            hasil.is_err(),
            "jalur yang tidak bisa diresolusi tidak boleh diloloskan penjaga"
        );
        assert!(!catatan.is_empty(), "penolakan harus menjelaskan sebabnya");
    }

    #[test]
    fn nilai_jalan_keluar_folder_aman_dibaca_dari_teks() {
        for nilai in ["1", "true", "yes", " TRUE ", "Yes"] {
            assert!(nilai_diloloskan(Some(nilai)), "{nilai:?} harus meloloskan");
        }
        for nilai in ["", "0", "false", "no", "2", "tidak"] {
            assert!(
                !nilai_diloloskan(Some(nilai)),
                "{nilai:?} tidak boleh meloloskan"
            );
        }
        assert!(!nilai_diloloskan(None), "variabel kosong tidak meloloskan");
    }

    #[cfg(windows)]
    #[test]
    fn folder_longgar_ditolak_lalu_diloloskan_dengan_catatan() {
        use std::process::Command;

        let folder = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(folder.path());
        layout.ensure().expect("layout");
        // Folder yang bisa ditulisi pengguna lain: persis kondisi yang membuat
        // berkas asing ikut berjalan dengan hak Administrator.
        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        let keluaran = Command::new(&icacls)
            .arg(folder.path())
            .arg("/grant")
            .arg("*S-1-5-11:(OI)(CI)M")
            .output()
            .expect("jalankan icacls");
        assert!(
            keluaran.status.success(),
            "icacls gagal: {}",
            String::from_utf8_lossy(&keluaran.stderr).trim()
        );

        let mut catatan = Vec::new();
        let pesan = periksa_folder_aman_dengan(&layout, &mut catatan, true, false)
            .expect_err("folder longgar harus ditolak")
            .to_string();
        assert!(
            pesan.contains("icacls"),
            "pesan harus memberi langkah konkret: {pesan}"
        );
        assert!(
            pesan.contains("/inheritance:r"),
            "pesan harus memuat perintah yang bisa disalin: {pesan}"
        );
        assert!(
            !pesan.contains("Move the folder"),
            "saran lama menyesatkan: {pesan}"
        );

        // Jalan keluar eksplisit: diloloskan=true adalah apa yang dipakai
        // aplikasi saat pengguna menyetel LARASAN_ALLOW_UNSAFE_FOLDER=1.
        // Parameternya eksplisit supaya tes ini tidak mengubah environment
        // proses yang dipakai tes lain secara bersamaan.
        let mut catatan_lolos = Vec::new();
        periksa_folder_aman_dengan(&layout, &mut catatan_lolos, true, true)
            .expect("folder longgar harus diloloskan lewat jalan keluar eksplisit");
        assert!(
            catatan_lolos
                .iter()
                .any(|baris| baris.contains("LARASAN_ALLOW_UNSAFE_FOLDER")),
            "alasan lolos harus tercatat di banner: {catatan_lolos:?}"
        );
        let log = std::fs::read_to_string(layout.logs().join("security.log")).expect("log");
        assert!(log.contains("LARASAN_ALLOW_UNSAFE_FOLDER"), "{log}");
    }
}

/// Melucuti satu folder akar dari hasil ekstrak.
///
/// Banyak arsip (WordPress `latest.zip`, tema, plugin) membungkus isinya dalam
/// satu folder. Kalau akar tujuan hanya berisi satu folder dan tidak punya
/// index, isi folder itu dinaikkan satu tingkat lalu folder kosongnya dihapus.
fn strip_single_root(dir: &std::path::Path) -> Result<()> {
    if dir.join("index.php").is_file() || dir.join("index.html").is_file() {
        return Ok(());
    }
    let entries: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| Error::io(dir, e))?
        .filter_map(|entry| entry.ok().map(|item| item.path()))
        .collect();
    if entries.len() != 1 {
        return Ok(());
    }
    let only = &entries[0];
    if !only.is_dir() {
        return Ok(());
    }
    for child in std::fs::read_dir(only).map_err(|e| Error::io(only, e))? {
        let child = child.map_err(|e| Error::io(only, e))?.path();
        let name = match child.file_name() {
            Some(name) => name.to_os_string(),
            None => continue,
        };
        let target = dir.join(name);
        std::fs::rename(&child, &target).map_err(|e| Error::io(&child, e))?;
    }
    // Hanya hapus kalau sudah benar-benar kosong.
    if std::fs::read_dir(only)
        .map(|mut items| items.next().is_none())
        .unwrap_or(false)
    {
        std::fs::remove_dir(only).map_err(|e| Error::io(only, e))?;
    }
    Ok(())
}

/// Validator TLD yang dipakai engine dan (lewat pesan galat yang sama) UI.
pub fn validate_tld(value: &str) -> Result<String> {
    let lowered = value.trim().to_lowercase();
    if lowered.is_empty() {
        return Err(Error::config("TLD must not be empty"));
    }
    if lowered.len() > 63 {
        return Err(Error::config("TLD must be at most 63 characters"));
    }
    let valid = lowered
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !lowered.starts_with('-')
        && !lowered.ends_with('-');
    if !valid {
        return Err(Error::config(format!(
            "TLD '{value}' may only contain lowercase letters, digits and hyphens, without dots"
        )));
    }
    Ok(lowered)
}

#[cfg(test)]
mod tests_quick {
    use super::*;

    #[test]
    fn strip_single_root_menaikkan_isi_folder_akar() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("proyek");
        std::fs::create_dir_all(root.join("wordpress").join("wp-admin")).expect("mkdir");
        std::fs::write(root.join("wordpress").join("index.php"), "<?php").expect("tulis");
        std::fs::write(root.join("wordpress").join("wp-admin").join("a.php"), "x").expect("tulis");
        strip_single_root(&root).expect("strip");
        assert!(root.join("index.php").is_file(), "index.php harus di akar");
        assert!(root.join("wp-admin").join("a.php").is_file());
        assert!(!root.join("wordpress").exists(), "folder akar harus hilang");
    }

    #[test]
    fn strip_single_root_tidak_menyentuh_akar_yang_sudah_benar() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("proyek");
        std::fs::create_dir_all(root.join("sub")).expect("mkdir");
        std::fs::write(root.join("index.php"), "<?php").expect("tulis");
        strip_single_root(&root).expect("strip");
        assert!(root.join("index.php").is_file());
        assert!(root.join("sub").is_dir());
    }

    #[test]
    fn strip_single_root_membiarkan_beberapa_entri() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("proyek");
        std::fs::create_dir_all(root.join("a")).expect("mkdir");
        std::fs::create_dir_all(root.join("b")).expect("mkdir");
        strip_single_root(&root).expect("strip");
        assert!(root.join("a").is_dir());
        assert!(root.join("b").is_dir());
    }

    #[test]
    fn tld_divalidasi_sama_seperti_nama_situs() {
        assert_eq!(validate_tld(" test ").expect("sah"), "test");
        assert_eq!(validate_tld("DEV").expect("sah"), "dev");
        assert!(validate_tld("").is_err());
        assert!(validate_tld("contoh.test").is_err(), "titik ditolak");
        assert!(validate_tld("dua kata").is_err(), "spasi ditolak");
        assert!(validate_tld("-awal").is_err());
        assert!(validate_tld("akhir-").is_err());
        assert!(validate_tld("tanda!").is_err());
    }
}

#[cfg(test)]
mod tes_a1_a2 {
    use super::*;
    use std::path::Path;

    fn engine_di(dir: &Path) -> Larasan {
        crate::testutil::loloskan_penjaga();
        let layout = Layout::new(dir);
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.join("hosts-uji"));
        state.save(&layout.state_file()).expect("simpan state");
        Larasan::open(layout).expect("buka engine")
    }

    const TEMPLATE: &str = ";extension=mysqli\n;extension=pdo_mysql\n;extension=curl\n;extension=mbstring\n;extension=openssl\n;extension=gd\n;extension=zip\n;extension=intl\n;extension=fileinfo\n;extension=exif\n;extension=sockets\n;zend_extension=opcache\nextension_dir = \"ext\"\n";

    /// Menyiapkan folder versi PHP dengan daftar DLL di `ext/`.
    fn versi_php(engine: &Larasan, versi: &str, dll: &[&str]) {
        let dir = engine.layout().component_version_dir("php", versi);
        std::fs::create_dir_all(dir.join("ext")).expect("ext");
        std::fs::write(dir.join("php-cgi.exe"), "").expect("exe");
        std::fs::write(dir.join("php.ini-development"), TEMPLATE).expect("template");
        for nama in dll {
            std::fs::write(dir.join("ext").join(format!("php_{nama}.dll")), "").expect("dll");
        }
    }

    fn semua_dll() -> Vec<&'static str> {
        vec![
            "mysqli",
            "pdo_mysql",
            "curl",
            "mbstring",
            "openssl",
            "gd",
            "zip",
            "fileinfo",
            "exif",
            "sockets",
        ]
    }

    #[test]
    fn a1_php_ini_baru_menyalakan_ekstensi_yang_dll_nya_ada() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        versi_php(&engine, "8.3.14", &semua_dll());
        engine.state_mut().set_active("php", "8.3.14");
        let ini = engine.php_ini_untuk("8.3.14");
        let teks = std::fs::read_to_string(&ini).expect("php.ini");
        for nama in semua_dll() {
            assert!(
                teks.lines()
                    .any(|baris| baris.trim() == format!("extension={nama}")),
                "extension={nama} harus aktif di php.ini: {teks}"
            );
        }
        // Bentuk barisnya bentuk Windows: tanpa awalan php_ dan tanpa .dll.
        assert!(!teks.contains("extension=php_"), "{teks}");
        assert!(!teks.contains(".dll"), "{teks}");
        // opcache tetap mati: baris aktif akan membuatnya hidup.
        assert!(
            !teks
                .lines()
                .any(|baris| !baris.trim_start().starts_with(';') && baris.contains("opcache")),
            "opcache harus tetap mati: {teks}"
        );
        let log = std::fs::read_to_string(engine.layout().logs().join("larasan.log")).expect("log");
        assert!(log.contains("default PHP extensions were enabled"), "{log}");
    }

    #[test]
    fn a1_ekstensi_tanpa_dll_tidak_pernah_ditulis() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        // Hanya mysqli yang DLL-nya ada; sisanya tidak.
        versi_php(&engine, "8.3.14", &["mysqli"]);
        engine.state_mut().set_active("php", "8.3.14");
        let ini = engine.php_ini_untuk("8.3.14");
        let teks = std::fs::read_to_string(&ini).expect("php.ini");
        assert!(teks.lines().any(|baris| baris.trim() == "extension=mysqli"));
        for nama in ["curl", "zip", "gd", "openssl"] {
            assert!(
                !teks
                    .lines()
                    .any(|baris| baris.trim() == format!("extension={nama}")),
                "extension={nama} tidak boleh ditulis tanpa DLL: {teks}"
            );
        }
        let log = std::fs::read_to_string(engine.layout().logs().join("larasan.log")).expect("log");
        assert!(
            log.contains("PHP extension curl is not in") && log.contains("left off"),
            "ekstensi yang dilewati harus tercatat di log: {log}"
        );
    }

    #[test]
    fn a1_intl_tanpa_icu_tidak_dinyalakan_dan_dinyalakan_kalau_icu_ada() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let mut dll = semua_dll();
        dll.push("intl");
        versi_php(&engine, "8.3.14", &dll);
        engine.state_mut().set_active("php", "8.3.14");
        let ini = engine.php_ini_untuk("8.3.14");
        let teks = std::fs::read_to_string(&ini).expect("php.ini");
        assert!(
            !teks.lines().any(|baris| baris.trim() == "extension=intl"),
            "intl tanpa ICU akan membuat PHP menolak start: {teks}"
        );
        let log = std::fs::read_to_string(engine.layout().logs().join("larasan.log")).expect("log");
        assert!(
            log.contains("intl was left off because the ICU DLLs"),
            "{log}"
        );

        // ICU ada: intl dinyalakan.
        let dir2 = crate::testutil::tempdir_aman();
        let mut engine2 = engine_di(dir2.path());
        versi_php(&engine2, "8.3.14", &dll);
        let php_dir = engine2.layout().component_version_dir("php", "8.3.14");
        for nama in ["icudt74.dll", "icuin74.dll", "icuuc74.dll"] {
            std::fs::write(php_dir.join(nama), "").expect("icu");
        }
        engine2.state_mut().set_active("php", "8.3.14");
        let ini2 = engine2.php_ini_untuk("8.3.14");
        let teks2 = std::fs::read_to_string(&ini2).expect("php.ini");
        assert!(
            teks2.lines().any(|baris| baris.trim() == "extension=intl"),
            "intl harus hidup kalau ICU ada: {teks2}"
        );
    }

    #[test]
    fn a1_php_ini_lama_tanpa_ekstensi_dinyalakan_sekali_saja() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        versi_php(&engine, "8.3.14", &semua_dll());
        engine.state_mut().set_active("php", "8.3.14");
        // php.ini dari versi Larasan sebelumnya: semua ekstensi dikomentari.
        let ini = engine.layout().etc().join("php.ini");
        std::fs::create_dir_all(ini.parent().expect("etc")).expect("etc");
        std::fs::write(&ini, TEMPLATE).expect("ini lama");
        let path = engine.php_ini_untuk("8.3.14");
        let teks = std::fs::read_to_string(&path).expect("php.ini");
        assert!(
            teks.lines().any(|baris| baris.trim() == "extension=mysqli"),
            "php.ini lama tanpa ekstensi harus dinyalakan sekali: {teks}"
        );
        // Pengguna mematikan semuanya lagi: jangan dinyalakan paksa.
        let dimatikan: String = teks
            .lines()
            .map(|baris| {
                if baris.trim_start().starts_with("extension=") {
                    format!(";{}\n", baris.trim())
                } else {
                    format!("{baris}\n")
                }
            })
            .collect();
        std::fs::write(&path, &dimatikan).expect("matikan");
        let lagi = std::fs::read_to_string(engine.php_ini_untuk("8.3.14")).expect("php.ini");
        assert!(
            !lagi.lines().any(|baris| baris.trim() == "extension=mysqli"),
            "pilihan pengguna tidak boleh ditimpa: {lagi}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a1_pemeriksaan_sesudah_start_membandingkan_php_m() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        versi_php(&engine, "8.3.14", &semua_dll());
        engine.state_mut().set_active("php", "8.3.14");
        engine.php_ini_untuk("8.3.14");
        // Pengganti php.exe: melaporkan hanya mysqli dan curl yang termuat.
        let exe = engine
            .layout()
            .component_version_dir("php", "8.3.14")
            .join("php.exe");
        std::fs::write(
            &exe,
            "#!/bin/sh\necho '[PHP Modules]'\necho mysqli\necho curl\n",
        )
        .expect("skrip");
        let mut perms = std::fs::metadata(&exe).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&exe, perms).expect("chmod");

        let hasil = engine.periksa_ekstensi_php();
        let cari = |nama: &str| hasil.iter().find(|ext| ext.name == nama).cloned();
        assert_eq!(cari("mysqli").expect("mysqli").loaded, Some(true));
        assert_eq!(cari("curl").expect("curl").loaded, Some(true));
        assert_eq!(
            cari("zip").expect("zip").loaded,
            Some(false),
            "zip tidak dilaporkan php -m"
        );
        assert_eq!(cari("gd").expect("gd").loaded, Some(false));
    }

    /// Bukti untuk laporan: cetak baris extension aktif dan baris DocumentRoot
    /// yang dihasilkan kode, untuk situs WordPress dan situs Laravel.
    /// Dijalankan dengan `--nocapture`.
    #[test]
    fn a1_a2_bukti_cetak() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        versi_php(&engine, "8.3.14", &semua_dll());
        let php_dir = engine.layout().component_version_dir("php", "8.3.14");
        for nama in ["icudt74.dll", "icuin74.dll", "icuuc74.dll"] {
            std::fs::write(php_dir.join(nama), "").expect("icu");
        }
        std::fs::write(php_dir.join("ext").join("php_intl.dll"), "").expect("intl");
        engine.state_mut().set_active("php", "8.3.14");
        let ini = engine.php_ini_untuk("8.3.14");
        let teks = std::fs::read_to_string(&ini).expect("php.ini");
        let aktif: Vec<&str> = teks
            .lines()
            .filter(|baris| baris.trim_start().starts_with("extension="))
            .collect();
        println!("BUKTI php.ini ({}): {}", ini.display(), aktif.join(" | "));

        let www = engine.layout().www();
        let vhosts = engine.layout().vhost_dir();
        let wordpress = www.join("wordpress");
        std::fs::create_dir_all(&wordpress).expect("wp");
        std::fs::write(wordpress.join("index.php"), "<?php").expect("index");
        let laravel = www.join("laravel-app");
        std::fs::create_dir_all(laravel.join("public")).expect("public");
        std::fs::write(laravel.join("public").join("index.php"), "<?php").expect("index");
        std::fs::write(laravel.join("artisan"), "").expect("artisan");
        engine.sync_sites().expect("sync");
        for nama in ["wordpress", "laravel-app"] {
            let conf =
                std::fs::read_to_string(vhosts.join(format!("apache-{nama}.conf"))).expect("vhost");
            let baris: Vec<&str> = conf
                .lines()
                .filter(|baris| {
                    baris.trim_start().starts_with("DocumentRoot")
                        || baris.trim_start().starts_with("<Directory")
                })
                .collect();
            println!("BUKTI vhost {nama}: {}", baris.join(" | "));
        }
    }

    /// Memeriksa bahwa setiap ekstensi bawaan benar-benar punya DLL di arsip
    /// PHP yang dipakai. Arsipnya diberikan lewat LARASAN_PHP_ARSIP karena
    /// arsip vendor tidak ikut di repo.
    #[test]
    fn a1_setiap_ekstensi_bawaan_ada_di_arsip_php() {
        let Ok(path) = std::env::var("LARASAN_PHP_ARSIP") else {
            return;
        };
        let file = std::fs::File::open(&path).expect("arsip");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut isi: Vec<String> = Vec::new();
        for index in 0..zip.len() {
            if let Ok(item) = zip.by_index(index) {
                isi.push(item.name().to_ascii_lowercase());
            }
        }
        for nama in EKSTENSI_BAWAAN {
            let dicari = format!("ext/php_{nama}.dll");
            assert!(
                isi.iter().any(|entry| entry.ends_with(&dicari)),
                "arsip {path} tidak memuat {dicari}"
            );
        }
        println!("BUKTI arsip {path}: 11 ekstensi bawaan ditemukan di ext/");
    }

    #[test]
    fn k1_port_tiap_versi_php_terlihat_di_daftar_komponen() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        for versi in ["8.2.20", "8.3.14", "8.4.29"] {
            let folder = engine.layout().component_version_dir("php", versi);
            std::fs::create_dir_all(&folder).expect("folder versi");
            std::fs::write(folder.join("php-cgi.exe"), "").expect("exe");
        }
        engine.state_mut().set_active("php", "8.3.14");
        engine.rebuild_specs();

        let php = engine
            .components()
            .into_iter()
            .find(|item| item.id == "php")
            .expect("komponen php");
        assert_eq!(php.ports.len(), 3, "tiap versi terpasang harus punya port");
        let mut port: Vec<u16> = php.ports.values().copied().collect();
        port.sort_unstable();
        port.dedup();
        assert_eq!(port.len(), 3, "tidak boleh ada dua versi berbagi port");
    }

    #[test]
    fn a2_situs_laravel_disajikan_dari_public() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        let root = layout.www().join("app");
        std::fs::create_dir_all(root.join("public")).expect("public");
        std::fs::write(root.join("public").join("index.php"), "<?php").expect("index");
        std::fs::write(root.join("artisan"), "").expect("artisan");

        let mut site = Site::new("app", root.clone());
        site.docroot = vhost::deteksi_akar_dokumen(&root).map(|rel| root.join(rel));
        let conf = vhost::apache_vhost(&site, &Settings::default(), &layout);
        let publik = layout.config_path(&root.join("public"));
        assert!(
            conf.contains(&format!("DocumentRoot \"{publik}\"")),
            "akar dokumen Laravel harus public/: {conf}"
        );
        assert!(
            conf.contains(&format!("<Directory \"{publik}\">")),
            "blok Directory harus ikut public/: {conf}"
        );

        let nginx = vhost::nginx_server(&site, &Settings::default(), &layout);
        assert!(nginx.contains(&format!("root \"{publik}\";")), "{nginx}");
    }

    #[test]
    fn a2_situs_biasa_disajikan_dari_akarnya() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        let root = layout.www().join("blog");
        std::fs::create_dir_all(&root).expect("mk");
        std::fs::write(root.join("index.php"), "<?php").expect("index");
        let mut site = Site::new("blog", root.clone());
        site.docroot = vhost::deteksi_akar_dokumen(&root).map(|rel| root.join(rel));
        let conf = vhost::apache_vhost(&site, &Settings::default(), &layout);
        let akar = layout.config_path(&root);
        assert!(conf.contains(&format!("DocumentRoot \"{akar}\"")), "{conf}");
    }

    #[test]
    fn a2_catatan_wordpress_hanya_untuk_situs_wordpress() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let wp = engine.layout().www().join("wordpress");
        std::fs::create_dir_all(&wp).expect("wp");
        std::fs::write(wp.join("index.php"), "<?php").expect("index");
        std::fs::write(wp.join("wp-config.php"), "<?php").expect("config");
        let laravel = engine.layout().www().join("laravel-app");
        std::fs::create_dir_all(laravel.join("public")).expect("public");
        std::fs::write(laravel.join("public").join("index.php"), "<?php").expect("index");
        std::fs::write(laravel.join("artisan"), "").expect("artisan");
        engine.sync_sites().expect("sync");

        let situs = engine.sites().expect("sites");
        let cari = |nama: &str| situs.iter().find(|item| item.name == nama).cloned();
        assert!(
            cari("wordpress").expect("wordpress").butuh_htaccess,
            "WordPress tanpa .htaccess harus diberi catatan Permalinks"
        );
        assert!(
            !cari("laravel-app").expect("laravel").butuh_htaccess,
            "situs Laravel tidak boleh menampilkan catatan WordPress"
        );

        // WordPress yang sudah punya .htaccess tidak perlu catatan lagi.
        std::fs::write(wp.join(".htaccess"), "").expect("htaccess");
        engine.sync_sites().expect("sync ulang");
        let situs = engine.sites().expect("sites");
        assert!(
            !situs
                .iter()
                .find(|item| item.name == "wordpress")
                .expect("wordpress")
                .butuh_htaccess
        );
    }

    #[test]
    fn a2_akar_dokumen_bisa_diubah_dan_ditolak_di_luar_folder_situs() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let root = engine.layout().www().join("app");
        std::fs::create_dir_all(root.join("public")).expect("public");
        std::fs::write(root.join("public").join("index.php"), "<?php").expect("index");
        std::fs::create_dir_all(root.join("web")).expect("web");
        engine.sync_sites().expect("sync");

        // Di luar folder situs ditolak, dan state tidak berubah.
        let err = engine
            .set_site_document_root("app", Some("../lain".to_string()))
            .expect_err("akar dokumen di luar folder situs harus ditolak");
        assert!(err.to_string().contains("inside the site folder"), "{err}");
        assert!(
            engine.state().site_state("app").document_root.is_none(),
            "nilai yang ditolak tidak boleh tersimpan"
        );

        engine
            .set_site_document_root("app", Some("public".to_string()))
            .expect("akar dokumen public");
        let conf = std::fs::read_to_string(engine.layout().vhost_dir().join("apache-app.conf"))
            .expect("vhost");
        assert!(
            conf.contains(&format!(
                "DocumentRoot \"{}\"",
                engine.layout().config_path(&root.join("public"))
            )),
            "{conf}"
        );

        // Folder akar dokumen dihapus. Perilakunya BERUBAH dengan sengaja
        // (audit keamanan 2026-12-20): vhost TIDAK ditulis ulang dan tidak
        // dihapus. Jatuh ke akar situs berarti menyajikan .env dan .git;
        // menghapus berkasnya berarti situs mati diam-diam. Yang lama
        // dipertahankan, dan situsnya dilaporkan.
        std::fs::remove_dir_all(root.join("public")).expect("hapus");
        let laporan = engine.sync_sites().expect("sync ulang");
        let conf = std::fs::read_to_string(engine.layout().vhost_dir().join("apache-app.conf"))
            .expect("vhost");
        assert!(
            conf.contains(&format!(
                "DocumentRoot \"{}\"",
                engine.layout().config_path(&root.join("public"))
            )),
            "vhost lama harus dipertahankan, bukan jatuh ke akar situs: {conf}"
        );
        assert!(
            laporan
                .vhost_dilewati
                .iter()
                .any(|catatan| catatan.contains("document root")),
            "laporan sinkronisasi harus menyebut situs yang dilewati: {:?}",
            laporan.vhost_dilewati
        );
    }
}

#[cfg(test)]
mod tes_migrasi_layar {
    use super::*;

    #[test]
    fn b22_sesuaikan_direktif_mempertahankan_suntingan_dan_hanya_satu_baris_aktif() {
        // 1. Direktif tak dikenal dan komentar pengguna dipertahankan.
        let awal = "# dibuat otomatis oleh Larasan\nport = 3306\n# suntingan saya\nmax_connections = 500\n";
        let hasil = sesuaikan_direktif(awal, "port", "3307");
        assert!(hasil.contains("port = 3307"), "{hasil}");
        assert!(hasil.contains("# suntingan saya"), "{hasil}");
        assert!(hasil.contains("max_connections = 500"), "{hasil}");
        assert!(!hasil.contains("port = 3306"), "{hasil}");

        // 2. Dua baris port aktif: hanya satu yang tersisa aktif.
        let awal = "port = 3306\nport = 3306\n";
        let hasil = sesuaikan_direktif(awal, "port", "3307");
        assert_eq!(hasil.matches("port = 3307").count(), 1, "{hasil}");
        assert_eq!(hasil.matches("# port = 3306").count(), 1, "{hasil}");

        // 3. Baris port lama yang sudah dikomentari pengguna tidak dihidupkan.
        let awal = "# port = 3306\nport = 3306\n";
        let hasil = sesuaikan_direktif(awal, "port", "3307");
        assert!(hasil.contains("# port = 3306"), "{hasil}");
        assert_eq!(hasil.matches("port = 3307").count(), 1, "{hasil}");
    }

    #[test]
    fn m1_proyek_tertinggal_memakai_layar_kegagalan_bukan_hanya_banner() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        // Situs masih di folder pemasangan, sedangkan folder tujuan sudah berisi
        // berkas lain sehingga migrasi menolak memindahkannya.
        std::fs::create_dir_all(root.join("www/toko")).expect("www lama");
        std::fs::write(root.join("www/toko/index.php"), "lama").expect("index");
        std::fs::create_dir_all(projects.join("toko")).expect("tujuan");
        // Berkas dengan nama sama sudah ada di tujuan: penggabungan tidak
        // menimpa, jadi berkas lama tetap tertinggal dan layar harus muncul.
        std::fs::write(projects.join("toko/index.php"), "baru").expect("index baru");
        std::fs::write(projects.join("milik-pengguna.txt"), "jangan disentuh").expect("isi");

        crate::testutil::loloskan_penjaga();
        let layout = Layout::with_home(&root, &home, &projects);
        let mut engine = Larasan::open(layout).expect("buka engine");
        let pesan = engine
            .snapshot()
            .migrasi_gagal
            .expect("proyek tertinggal harus memakai layar kegagalan, bukan hanya banner");
        assert!(pesan.contains("sites folder"), "{pesan}");
        assert!(
            pesan.contains(&root.join("www").display().to_string()),
            "folder lama harus disebut: {pesan}"
        );
        assert!(
            pesan.contains(&projects.display().to_string()),
            "folder tujuan harus disebut: {pesan}"
        );
        // Berkas pengguna di folder tujuan tidak tersentuh.
        assert_eq!(
            std::fs::read_to_string(projects.join("milik-pengguna.txt")).expect("baca"),
            "jangan disentuh"
        );
    }

    #[test]
    fn migrasi_gagal_tampil_dan_bisa_disahkan() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state");

        crate::testutil::loloskan_penjaga();
        let layout = Layout::with_home(&root, &home, &projects);
        let mut engine = Larasan::open(layout).expect("buka engine");
        // Migrasi berhasil: layar tidak muncul.
        assert!(engine.migrasi_gagal().is_none(), "migrasi berhasil");

        // Keadaan gagal: state lama masih di folder aplikasi, state baru tidak
        // ada (mis. salinan state.json gagal). Layar harus muncul.
        std::fs::create_dir_all(root.join("data")).expect("data lama lagi");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        std::fs::remove_file(engine.layout.state_file()).expect("state baru hilang");
        let pesan = engine
            .hitung_migrasi_gagal(&[])
            .expect("kegagalan migrasi harus terlihat, bukan hanya catatan");
        assert!(
            pesan.contains(&root.join("data").display().to_string()),
            "lokasi data lama harus disebut: {pesan}"
        );
        assert!(pesan.contains("default settings"), "{pesan}");

        engine.migrasi_gagal = Some(pesan);
        engine
            .setujui_pengaturan_bawaan()
            .expect("sahkan pengaturan bawaan");
        assert!(
            engine.migrasi_gagal().is_none(),
            "setelah disahkan layar tidak muncul lagi"
        );
        assert!(
            engine.layout.data().join("bawaan-disetujui").is_file(),
            "pilihan pengguna harus tercatat"
        );
        assert!(
            engine.hitung_migrasi_gagal(&[]).is_none(),
            "pilihan yang sudah disahkan tidak boleh ditanyakan lagi"
        );
    }
}

#[cfg(test)]
mod tes_penunjuk_folder {
    use super::*;

    fn engine_di(dir: &Path) -> Larasan {
        crate::testutil::loloskan_penjaga();
        let layout = Layout::new(dir);
        layout.ensure().expect("folder");
        let mut state = State::default();
        state.settings.hosts_path = Some(dir.join("hosts-uji"));
        state.save(&layout.state_file()).expect("simpan state");
        Larasan::open(layout).expect("buka engine")
    }

    #[test]
    fn peringatan_onedrive_muncul_sekali_dan_bisa_disahkan() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("OneDrive/Documents/Larasan/www");
        crate::testutil::loloskan_penjaga();
        let layout = Layout::with_detail(&root, &home, &projects, true, None);
        let mut engine = Larasan::open(layout).expect("buka engine");

        let pesan = engine
            .peringatan_onedrive()
            .expect("folder proyek di OneDrive harus diberi tahu")
            .to_string();
        assert!(pesan.contains("OneDrive"), "{pesan}");
        assert!(pesan.contains(".env"), "{pesan}");

        engine.setujui_onedrive().expect("setujui");
        assert!(
            engine.peringatan_onedrive().is_none(),
            "setelah dipilih, peringatan tidak muncul lagi"
        );
    }

    #[test]
    fn penunjuk_rusak_menahan_daftar_situs() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        crate::testutil::loloskan_penjaga();
        let layout = Layout::with_detail(
            &root,
            &home,
            &projects,
            false,
            Some("the data folder chosen in home.txt was not found (D:\\\\hilang)".to_string()),
        );
        let engine = Larasan::open(layout).expect("buka engine");
        let pesan = engine
            .migrasi_gagal()
            .expect("penunjuk yang menunjuk folder hilang harus tampil di layar");
        assert!(pesan.contains("not found"), "{pesan}");
    }

    #[cfg(unix)]
    #[test]
    fn d2_tombol_bersihkan_hanya_baca_mengubah_atribut_lalu_menulis_hosts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::create_dir_all(engine.layout().www().join("blog")).expect("mkdir");
        let hosts = engine
            .layout()
            .data()
            .parent()
            .map(|_| ())
            .map(|_| dir.path().join("hosts-uji"));
        let hosts = hosts.expect("jalur hosts");
        std::fs::write(&hosts, "127.0.0.1\tlocalhost\n").expect("hosts");
        let mut perms = std::fs::metadata(&hosts).expect("meta").permissions();
        perms.set_mode(0o444);
        std::fs::set_permissions(&hosts, perms).expect("hanya-baca");
        // Atribut sebelum: hanya-baca.
        assert!(
            crate::hosts::hanya_baca(&hosts),
            "prasyarat: berkas hanya-baca"
        );

        let pesan = engine
            .bersihkan_hanya_baca_hosts()
            .expect("bersihkan dan tulis hosts");
        assert!(pesan.contains("read-only attribute"), "{pesan}");
        assert!(pesan.contains("was written"), "{pesan}");

        // Atribut sesudah: tidak lagi hanya-baca, dan blok Larasan tertulis.
        assert!(
            !crate::hosts::hanya_baca(&hosts),
            "atribut hanya-baca harus hilang"
        );
        let isi = std::fs::read_to_string(&hosts).expect("isi hosts");
        assert!(isi.contains("blog.test"), "{isi}");
        assert!(isi.contains("# >>> larasan ("), "{isi}");
    }

    #[test]
    fn pakai_folder_lama_menghilangkan_layar_tanpa_memindah_apa_pun() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state");
        crate::testutil::loloskan_penjaga();
        let mut engine = Larasan::open(Layout::with_home(&root, &home, &projects)).expect("buka");

        // Keadaan gagal dibuat seperti audit: state baru hilang, data lama ada.
        std::fs::remove_file(engine.layout.state_file()).expect("state baru hilang");
        std::fs::create_dir_all(root.join("data")).expect("data lama lagi");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        assert!(
            engine.hitung_migrasi_gagal(&[]).is_some(),
            "prasyarat: layar muncul"
        );

        let pesan = engine.pakai_folder_lama().expect("pakai folder lama");
        assert!(pesan.contains("Nothing was moved"), "{pesan}");
        assert!(engine.migrasi_gagal().is_none(), "layar tidak muncul lagi");
        assert!(
            engine.hitung_migrasi_gagal(&[]).is_none(),
            "pilihan itu bertahan untuk pemanggilan berikutnya"
        );
        // Tidak ada yang dipindah atau dihapus.
        assert!(
            root.join("data/state.json").is_file(),
            "data lama tetap di tempatnya"
        );
    }

    #[test]
    fn ukuran_data_lama_dan_folder_relatif_ditolak() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        std::fs::write(engine.layout().data().join("state.json"), vec![0u8; 2048]).expect("state");
        assert!(engine.ukuran_data_lama() >= 2048);
        let err = engine
            .pilih_folder_data("data-lain")
            .expect_err("jalur relatif harus ditolak");
        assert!(err.to_string().contains("absolute"), "{err}");
    }

    /// Menyiapkan klaster tiruan yang sandinya DITOLAK server: pg_hba sudah
    /// aturan Larasan, berkas sandi ada, dan "server" punya sandi lain.
    /// Mengembalikan (data, psql, berkas sandi, berkas sandi aktif server).
    #[cfg(unix)]
    fn klaster_sandi_ditolak(
        engine: &mut Larasan,
        sandi_tersimpan: &str,
        sandi_server: &str,
    ) -> (
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        use std::os::unix::fs::PermissionsExt;
        // Klaster tiruan: penanda klaster siap, pg_hba lama, dan versi
        // PostgreSQL yang terpasang. Dibuat di sini supaya modul uji ini
        // tidak bergantung pada pembantu modul lain.
        let data = crate::postgres::datadir(engine.layout());
        std::fs::create_dir_all(&data).expect("datadir");
        std::fs::write(data.join("PG_VERSION"), "17\n").expect("penanda");
        let versi_awal = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi_awal.join("bin")).expect("bin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        std::fs::write(
            crate::postgres::hba_path(&data),
            crate::postgres::isi_pg_hba(),
        )
        .expect("hba larasan");
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        let pid_berkas = engine.layout().root().join("server-sandi.pid");
        let server = versi
            .join("bin")
            .join(crate::platform::exe_name("postgres"));
        std::fs::write(
            &server,
            format!(
                "#!/bin/sh\necho $$ > \"{}\"\nexec sleep 60\n",
                pid_berkas.display()
            ),
        )
        .expect("server");
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).expect("izin");

        // "Sandi yang dipegang server" disimpan di berkas; ALTER ROLE
        // mengubahnya, SELECT 1 membandingkannya dengan PGPASSWORD.
        let sandi_aktif = engine.layout().root().join("sandi-server.txt");
        std::fs::write(&sandi_aktif, sandi_server).expect("sandi server");
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        // Argumen setiap pemanggilan dicatat, supaya uji bisa membuktikan
        // sandi tidak pernah lewat baris perintah. SQL dibaca dari stdin.
        let args_berkas = engine.layout().root().join("psql-args.txt");
        let skrip = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"{args}\"\nsql=$(cat)\nprintf '%s\\n' \"$sql\" >> \"{sql_berkas}\"\n\
case \"$sql\" in\n\
  \"ALTER ROLE\"*)\n\
    s=\"${{sql#*PASSWORD \\'}}\"\n\
    s=\"${{s%\\';}}\"\n\
    s=$(printf '%s' \"$s\" | sed \"s/''/'/g\")\n\
    printf '%s' \"$s\" > \"{aktif}\"\n\
    exit 0\n\
    ;;\n\
esac\n\
if [ \"$PGPASSWORD\" = \"$(cat \"{aktif}\")\" ]; then exit 0; fi\n\
echo 'FATAL:  password authentication failed for user \"postgres\"' >&2\n\
exit 1\n",
            aktif = sandi_aktif.display(),
            args = args_berkas.display(),
            sql_berkas = engine.layout().root().join("psql-sql.txt").display()
        );
        std::fs::write(&psql, skrip).expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");

        std::fs::create_dir_all(engine.layout().secrets()).expect("secrets");
        let sandi_path = crate::postgres::superuser_password_path(engine.layout());
        std::fs::write(&sandi_path, sandi_tersimpan).expect("sandi tersimpan");
        engine.rebuild_specs();
        (data, psql, sandi_path, sandi_aktif)
    }

    /// Server yang menolak sandi lama menerima sandi tersimpan sesudah jalur
    /// setel sandi dijalankan, dan start berikutnya tidak lagi mengeluh.
    #[cfg(unix)]
    #[test]
    fn sandi_ditolak_disetel_ulang_lalu_start_berhasil() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let (_data, psql, sandi_path, sandi_aktif) =
            klaster_sandi_ditolak(&mut engine, "sandi-tersimpan", "sandi-lain");

        // Keadaan awal memang rusak: sandi tersimpan ditolak server.
        let sandi = crate::secret::read(&sandi_path).expect("sandi");
        assert!(
            !sandi_diterima(&psql, crate::postgres::DEFAULT_PORT, &sandi).expect("psql"),
            "keadaan awal uji harus menolak sandi tersimpan"
        );

        engine
            .setel_ulang_sandi_ditolak()
            .expect("setel ulang harus berhasil");
        let dipegang_server = std::fs::read_to_string(&sandi_aktif).expect("sandi aktif");
        assert_eq!(
            dipegang_server, "sandi-tersimpan",
            "server harus memakai sandi yang tersimpan, bukan sandi ketiga"
        );

        // Bukti sambungan, bukan hanya ALTER ROLE yang keluar 0.
        let sandi = crate::secret::read(&sandi_path).expect("sandi");
        assert!(
            sandi_diterima(&psql, crate::postgres::DEFAULT_PORT, &sandi).expect("psql"),
            "sesudah setel ulang, sandi tersimpan harus diterima"
        );

        // Sandi diubah dengan tangan sesudah itu: server kembali menolak sandi
        // tersimpan, dan server tetap menyala. Inilah keadaan yang dulu
        // dibiarkan: berkas sandi ada, pg_hba sudah benar, jadi start berhenti
        // lebih awal dan sandi yang ditolak tidak pernah diperbaiki.
        std::fs::write(&sandi_aktif, "sandi-palsu").expect("sandi palsu");
        let hasil = engine.pastikan_postgres_berkata_sandi();
        assert!(
            hasil.is_ok(),
            "start berikutnya harus berhasil, bukan: {:?}",
            hasil.err().map(|err| err.to_string())
        );
        // Bukti bahwa jalur setel sandi benar-benar jalan, bukan hanya tidak
        // mengeluh: server sekarang memakai sandi tersimpan lagi.
        assert_eq!(
            std::fs::read_to_string(&sandi_aktif).expect("sandi aktif"),
            "sandi-tersimpan",
            "start harus menyetel ulang sandi yang ditolak server"
        );
        let sandi = crate::secret::read(&sandi_path).expect("sandi");
        assert!(
            sandi_diterima(&psql, crate::postgres::DEFAULT_PORT, &sandi).expect("psql"),
            "sesudah start, sandi tersimpan harus diterima"
        );
    }

    /// Sandi yang memuat tanda kutip tunggal dilipat di SQL, bukan memutus
    /// kalimatnya. Server tiruan membuka lipatannya lagi, jadi nilainya harus
    /// kembali sama persis.
    #[cfg(unix)]
    #[test]
    fn sandi_bertanda_kutip_tetap_tersimpan_utuh() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let (_data, psql, sandi_path, sandi_aktif) =
            klaster_sandi_ditolak(&mut engine, "a'b", "sandi-lain");

        engine
            .setel_ulang_sandi_ditolak()
            .expect("setel ulang harus berhasil");
        assert_eq!(
            std::fs::read_to_string(&sandi_aktif).expect("sandi aktif"),
            "a'b",
            "sandi bertanda kutip harus sampai utuh, bukan terpotong"
        );
        let sandi = crate::secret::read(&sandi_path).expect("sandi");
        assert!(
            sandi_diterima(&psql, crate::postgres::DEFAULT_PORT, &sandi).expect("psql"),
            "sandi tersimpan harus diterima server sesudah setel ulang"
        );
        // SQL yang benar-benar dikirim harus melipat tanda kutipnya. Tanpa
        // lipatan, kalimatnya putus di tengah sandi.
        let sql = std::fs::read_to_string(engine.layout().root().join("psql-sql.txt"))
            .expect("sql tercatat");
        assert!(
            sql.contains("PASSWORD 'a''b'"),
            "tanda kutip di sandi harus dilipat: {sql}"
        );
    }

    /// Sandi tidak boleh muncul di baris perintah psql maupun di pesan galat,
    /// walaupun psql mengutip pernyataannya sendiri saat gagal.
    #[cfg(unix)]
    #[test]
    fn sandi_tidak_muncul_di_argumen_atau_pesan() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let (_data, psql, _sandi_path, _aktif) =
            klaster_sandi_ditolak(&mut engine, "a'b", "sandi-lain");
        // psql yang mengutip pernyataannya sendiri (termasuk sandi) lalu gagal.
        std::fs::write(
            &psql,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$(dirname \"$0\")/../args-leak.txt\"\nsql=$(cat)\necho \"ERROR:  syntax error\" >&2\necho \"LINE 1: $sql\" >&2\nexit 1\n",
        )
        .expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");

        let err = engine
            .setel_ulang_sandi_ditolak()
            .expect_err("psql yang gagal harus dilaporkan");
        let pesan = err.to_string();
        // Sandi uji memuat tanda kutip tunggal: itu yang paling mungkin
        // membuat psql mencetak pernyataannya sendiri saat gagal.
        assert!(
            !pesan.contains("a'b") && !pesan.contains("a''b"),
            "sandi tidak boleh muncul di pesan galat: {pesan}"
        );
        assert!(
            !pesan.to_uppercase().contains("LINE 1"),
            "potongan pernyataan yang dicetak psql harus dibuang: {pesan}"
        );
        assert!(
            pesan.contains("syntax error"),
            "sebab galatnya tetap harus terbaca: {pesan}"
        );

        let args = std::fs::read_to_string(
            engine
                .layout()
                .component_version_dir("postgres", "17.7")
                .join("args-leak.txt"),
        )
        .unwrap_or_default();
        assert!(
            !args.contains("a'b") && !args.contains("a''b"),
            "sandi tidak boleh ada di argumen psql (terlihat di daftar proses): {args}"
        );
        assert!(
            !args.to_uppercase().contains("ALTER ROLE"),
            "SQL tidak boleh lewat argumen: {args}"
        );
    }

    /// Server yang menolak semuanya: pesannya jujur, tidak mengaku sudah
    /// diperbaiki, dan tidak diulang tanpa batas.
    #[cfg(unix)]
    #[test]
    fn sandi_ditolak_semuanya_dilaporkan_jujur() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let (_data, _psql, _sandi_path, _aktif) =
            klaster_sandi_ditolak(&mut engine, "sandi-tersimpan", "sandi-lain");
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        // psql yang menolak ALTER ROLE dan menolak SELECT 1: tidak ada sandi
        // yang diterima server tiruan ini.
        std::fs::write(
            &psql,
            "#!/bin/sh\necho 'FATAL:  password authentication failed for user \"postgres\"' >&2\nexit 1\n",
        )
        .expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");

        let err = engine
            .setel_ulang_sandi_ditolak()
            .expect_err("server yang menolak semuanya harus dilaporkan");
        let pesan = err.to_string();
        assert!(
            pesan.to_lowercase().contains("password") || pesan.to_lowercase().contains("sandi"),
            "pesan harus menyebut sandi: {pesan}"
        );
        assert!(
            !pesan.contains("has been reset") && !pesan.contains("was reset"),
            "pesan tidak boleh mengaku sandi sudah diperbaiki: {pesan}"
        );
        assert!(
            !pesan.contains("sandi-tersimpan"),
            "sandi tidak boleh muncul di pesan: {pesan}"
        );
    }
    /// Penjalan dump tiruan untuk uji restore PostgreSQL: menulis berkas
    /// cadangan pengaman sendiri, tanpa menjalankan program apa pun.
    #[cfg(unix)]
    struct DumpUjiPg {
        isi: Option<&'static str>,
    }

    #[cfg(unix)]
    impl PenjalanDump for DumpUjiPg {
        fn jalankan(&self, command: &backup::BackupCommand) -> Result<std::path::PathBuf> {
            let Some(isi) = self.isi else {
                return Err(Error::process(
                    "the dump program finished without writing the backup file".to_string(),
                ));
            };
            if let Some(induk) = command.dest.parent() {
                std::fs::create_dir_all(induk).map_err(|err| Error::io(induk, err))?;
            }
            std::fs::write(&command.dest, isi).map_err(|err| Error::io(&command.dest, err))?;
            Ok(command.dest.clone())
        }
    }

    /// Menyiapkan komponen PostgreSQL tiruan dengan psql yang membaca stdin.
    #[cfg(unix)]
    fn psql_pemulih(engine: &mut Larasan) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let versi = engine.layout().component_version_dir("postgres", "17.7");
        std::fs::create_dir_all(versi.join("bin")).expect("bin");
        let psql = versi.join("bin").join(crate::platform::exe_name("psql"));
        std::fs::write(&psql, "#!/bin/sh\ncat > \"$(dirname \"$0\")/masuk.sql\"\n").expect("psql");
        std::fs::set_permissions(&psql, std::fs::Permissions::from_mode(0o755)).expect("izin");
        {
            let component = engine
                .state_mut()
                .components
                .entry("postgres".to_string())
                .or_default();
            component.versions = vec!["17.7".to_string()];
            component.active = Some("17.7".to_string());
        }
        engine.rebuild_specs();
        versi.join("bin").join("masuk.sql")
    }

    /// Restore PostgreSQL: dump dikirim ke psql lewat stdin, dan cadangan
    /// pengaman dibuat lebih dulu.
    #[cfg(unix)]
    #[test]
    fn restore_postgres_mengirim_dump_ke_psql() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let masuk = psql_pemulih(&mut engine);
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("backups");
        let dump = backups.join("postgres-larasan-1700000000.sql");
        let isi = "--\n-- PostgreSQL database dump complete\n--\nCREATE TABLE x (id int);\n";
        std::fs::write(&dump, isi).expect("dump");
        backup::record_backup(&dump, "larasan", backup::ENGINE_POSTGRES).expect("manifest");

        let laporan = engine
            .restore_backup_dengan(
                backup::ENGINE_POSTGRES,
                "larasan",
                &dump,
                true,
                &DumpUjiPg {
                    isi: Some("-- cadangan pengaman\n"),
                },
            )
            .expect("restore PostgreSQL harus berhasil");
        assert_eq!(laporan.engine, backup::ENGINE_POSTGRES);
        assert!(
            laporan.safety_backup.is_some(),
            "cadangan pengaman harus dibuat lebih dulu"
        );
        assert_eq!(
            std::fs::read_to_string(&masuk).expect("berkas masuk"),
            isi,
            "dump harus sampai ke psql lewat stdin, utuh"
        );
    }

    /// Tanpa psql, restore PostgreSQL berhenti dengan kalimat jujur dan tidak
    /// ada isi database yang tertimpa.
    #[cfg(unix)]
    #[test]
    fn restore_postgres_tanpa_psql_tidak_menimpa_apa_pun() {
        let dir = crate::testutil::tempdir_aman();
        let mut engine = engine_di(dir.path());
        let masuk = psql_pemulih(&mut engine);
        let psql = masuk
            .parent()
            .expect("bin")
            .join(crate::platform::exe_name("psql"));
        std::fs::remove_file(&psql).expect("psql dihapus");
        let backups = engine.layout().backups();
        std::fs::create_dir_all(&backups).expect("backups");
        let dump = backups.join("postgres-larasan-1700000000.sql");
        std::fs::write(&dump, "--\n-- PostgreSQL database dump complete\n--\n").expect("dump");
        backup::record_backup(&dump, "larasan", backup::ENGINE_POSTGRES).expect("manifest");

        let pesan = engine
            .restore_backup_dengan(
                backup::ENGINE_POSTGRES,
                "larasan",
                &dump,
                true,
                &DumpUjiPg {
                    isi: Some("-- cadangan pengaman\n"),
                },
            )
            .expect_err("tanpa psql restore harus gagal")
            .to_string();
        assert!(
            pesan.contains("psql") && pesan.contains("not found"),
            "pesan harus menyebut psql yang tidak ada: {pesan}"
        );
        assert!(
            !masuk.exists(),
            "tidak ada yang boleh tertimpa kalau psql tidak ada"
        );
    }
}
