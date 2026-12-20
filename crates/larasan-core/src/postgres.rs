//! PostgreSQL sebagai layanan Larasan: deteksi yang sudah terpasang, port
//! efektif dari `postgresql.conf`, dan penyiapan data directory.
//!
//! Larasan tidak mengatur vhost atau hosts untuk PostgreSQL: ia hanya layanan
//! yang menyala dan mati bersama yang lain, dan database-nya dipakai lewat
//! SQLsan atau klien lain. Port yang dilaporkan adalah port yang tertulis di
//! `postgresql.conf` yang benar-benar dibaca server, bukan angka di pengaturan
//! Larasan - kalau berkasnya tidak terbaca, hasilnya "unknown" beserta berkas
//! yang dicoba.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::paths::Layout;
use crate::process::ServiceSpec;

/// Id komponen dan id layanan PostgreSQL.
pub const ID: &str = "postgres";
/// Nama layanan di blok Services.
pub const DISPLAY: &str = "PostgreSQL";
/// Port yang dipakai kalau data directory baru dibuat dan 5432 kosong.
pub const DEFAULT_PORT: u16 = 5432;

/// Dari mana PostgreSQL yang terdeteksi berasal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sumber {
    /// Dipasang lewat Larasan, ada di `bin/postgres/<versi>`.
    Larasan,
    /// Sudah terpasang di Windows, dipakai apa adanya.
    Sistem,
}

/// Satu PostgreSQL yang terdeteksi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terpasang {
    pub versi: String,
    pub dir: PathBuf,
    pub sumber: Sumber,
}

/// Program server di dalam folder satu versi.
pub fn exe_server(dir: &Path) -> PathBuf {
    dir.join("bin").join(crate::platform::exe_name("postgres"))
}

/// Program `initdb` di dalam folder satu versi.
pub fn exe_initdb(dir: &Path) -> PathBuf {
    dir.join("bin").join(crate::platform::exe_name("initdb"))
}

/// Versi PostgreSQL yang terpasang lewat Larasan.
///
/// Folder versi tanpa `bin/postgres` bukan PostgreSQL yang bisa dipakai: itu
/// sisa unduhan atau folder yang dipindah, dan melaporkannya sebagai terpasang
/// membuat Start all gagal tanpa sebab yang jelas.
pub fn terpasang_larasan(layout: &Layout) -> Vec<Terpasang> {
    let dasar = layout.component_dir(ID);
    let mut hasil: Vec<Terpasang> = Vec::new();
    let entries = match std::fs::read_dir(&dasar) {
        Ok(entries) => entries,
        Err(_) => return hasil,
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() || !exe_server(&dir).is_file() {
            continue;
        }
        hasil.push(Terpasang {
            versi: entry.file_name().to_string_lossy().to_string(),
            dir,
            sumber: Sumber::Larasan,
        });
    }
    hasil.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
    hasil
}

/// PostgreSQL yang sudah terpasang di Windows, kalau ada.
///
/// Dua tempat yang lazim: folder `PostgreSQL\<versi>` di Program Files (lokasi
/// installer EDB), dan `pg_ctl` di PATH. Yang dicari program servernya, bukan
/// nama foldernya, supaya folder kosong tidak dianggap instalasi.
pub fn terpasang_sistem() -> Option<Terpasang> {
    #[cfg(windows)]
    {
        let dasar = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .map(|dir| dir.join("PostgreSQL"));
        if let Some(dasar) = dasar {
            if let Ok(entries) = std::fs::read_dir(&dasar) {
                let mut calon: Vec<Terpasang> = entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .filter(|entry| exe_server(&entry.path()).is_file())
                    .map(|entry| Terpasang {
                        versi: entry.file_name().to_string_lossy().to_string(),
                        dir: entry.path(),
                        sumber: Sumber::Sistem,
                    })
                    .collect();
                calon.sort_by(|a, b| crate::version::compare_versions(&b.versi, &a.versi));
                if let Some(pertama) = calon.into_iter().next() {
                    return Some(pertama);
                }
            }
        }
        let path = std::env::var("PATH").unwrap_or_default();
        if let Some(file) = crate::bootstrap::find_in_path("pg_ctl.exe", &path) {
            let dir = Path::new(&file)
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)?;
            if exe_server(&dir).is_file() {
                return Some(Terpasang {
                    versi: "system".to_string(),
                    dir,
                    sumber: Sumber::Sistem,
                });
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let path = std::env::var("PATH").unwrap_or_default();
        crate::bootstrap::find_in_path("pg_ctl", &path).and_then(|file| {
            let dir = Path::new(&file)
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)?;
            exe_server(&dir).is_file().then_some(Terpasang {
                versi: "system".to_string(),
                dir,
                sumber: Sumber::Sistem,
            })
        })
    }
}

/// Data directory milik Larasan.
///
/// Sengaja BUKAN `data/postgres`: folder itu dihapus oleh pembersihan sisa
/// PostgreSQL dari versi lama (cleanup::bersihkan, yang berjalan sekali saat
/// aplikasi dibuka). Kalau data directory baru ditaruh di sana, pembersihan
/// itu akan menghapus database pengguna.
pub fn datadir(layout: &Layout) -> PathBuf {
    layout.data().join("pgdata")
}

/// Berkas konfigurasi yang dibaca server: `postgresql.conf` di data directory.
pub fn conf_path(layout: &Layout) -> PathBuf {
    datadir(layout).join("postgresql.conf")
}

/// Apakah data directory sudah pernah disiapkan.
///
/// `PG_VERSION` ditulis `initdb` dan tidak ada di folder kosong; memakai
/// penanda ini lebih jujur daripada memeriksa jumlah berkas.
pub fn sudah_disiapkan(datadir: &Path) -> bool {
    datadir.join("PG_VERSION").is_file()
}

/// Berkas kata sandi superuser PostgreSQL.
///
/// Pola yang sama dengan MariaDB (`dbinit::mysql_root_password_path`): kata
/// sandi acak, disimpan di folder secrets dengan ACL pemilik saja, dan dipakai
/// aplikasi untuk menyambung. Tanpa kata sandi, siapa pun yang bisa menghubungi
/// 127.0.0.1 menjadi superuser - dan karena Larasan berjalan sebagai
/// Administrator, superuser PostgreSQL juga bisa menjalankan perintah sistem.
pub fn superuser_password_path(layout: &Layout) -> PathBuf {
    layout.secrets().join("postgres-superuser-password.txt")
}

/// `pg_hba.conf` di dalam data directory.
pub fn hba_path(datadir: &Path) -> PathBuf {
    datadir.join("pg_hba.conf")
}

/// Isi `pg_hba.conf` yang ditulis Larasan.
///
/// Hanya loopback, dan hanya dengan `scram-sha-256`. Di Windows tidak ada
/// soket lokal, jadi tidak ada baris `local`; dua baris `host` untuk IPv4 dan
/// IPv6 sudah cukup untuk aplikasi. `trust` di salah satu baris membuat akun
/// lokal lain masuk sebagai superuser tanpa sandi.
pub fn isi_pg_hba() -> String {
    let mut out = String::new();
    out.push_str("# ditulis Larasan: hanya loopback, dan hanya dengan kata sandi\n");
    out.push_str("# TYPE  DATABASE  USER  ADDRESS       METHOD\n");
    out.push_str("host    all       all   127.0.0.1/32  scram-sha-256\n");
    out.push_str("host    all       all   ::1/128       scram-sha-256\n");
    out
}

/// Apakah `pg_hba.conf` sudah memakai aturan Larasan.
pub fn hba_sesuai(isi: &str) -> bool {
    let rapi = |teks: &str| -> Vec<String> {
        teks.lines()
            .map(|baris| baris.split('#').next().unwrap_or("").trim().to_string())
            .filter(|baris| !baris.is_empty())
            .collect()
    };
    rapi(isi) == rapi(&isi_pg_hba())
}

/// Argumen `initdb` untuk data directory baru.
///
/// Kata sandi superuser dibaca dari berkas (`--pwfile`), bukan dari argumen:
/// argumen proses bisa dibaca proses lain di mesin yang sama. `--auth` disetel
/// ke `scram-sha-256` supaya klaster baru tidak pernah lahir dengan trust.
/// `--no-locale` dipakai supaya hasilnya sama di mesin dengan locale apa pun.
pub fn argumen_initdb(datadir: &Path, pwfile: &Path) -> Vec<String> {
    vec![
        "-D".to_string(),
        datadir.to_string_lossy().to_string(),
        "-U".to_string(),
        "postgres".to_string(),
        "--auth=scram-sha-256".to_string(),
        "--pwfile".to_string(),
        pwfile.to_string_lossy().to_string(),
        "--encoding=UTF8".to_string(),
        "--no-locale".to_string(),
    ]
}

/// Baris yang ditambahkan ke `postgresql.conf` sesudah `initdb`.
///
/// PostgreSQL bawaannya mendengarkan semua antarmuka; Larasan hanya butuh
/// loopback, sama seperti MariaDB. Port ditulis eksplisit supaya angka yang
/// dilaporkan UI benar-benar angka yang dipakai server.
pub fn baris_konfigurasi(port: u16) -> String {
    format!("listen_addresses = '127.0.0.1'\nport = {port}\n")
}

/// Menyisipkan baris konfigurasi Larasan ke isi `postgresql.conf` yang ada.
///
/// Baris lama untuk kunci yang sama dibuang lebih dulu (yang tidak
/// dikomentari), karena dua baris `port` membuat yang terakhir menang dan
/// angka yang dilaporkan bisa berbeda dari yang dipakai.
pub fn sisipkan_konfigurasi(teks: &str, port: u16) -> String {
    let kunci = ["listen_addresses", "port"];
    let mut hasil: Vec<String> = Vec::new();
    for baris in teks.lines() {
        let isi = match baris.find('#') {
            Some(potong) => &baris[..potong],
            None => baris,
        };
        let nama = isi
            .split_once('=')
            .map(|(k, _)| k.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if kunci.contains(&nama.as_str()) {
            continue;
        }
        hasil.push(baris.to_string());
    }
    let mut teks = hasil.join("\n");
    if !teks.ends_with('\n') {
        teks.push('\n');
    }
    teks.push_str("# ditulis Larasan: hanya loopback, port yang dilaporkan UI\n");
    teks.push_str(&baris_konfigurasi(port));
    teks
}

/// Spesifikasi layanan PostgreSQL.
///
/// Portnya tidak diberikan lewat argumen `-p`: dengan begitu angka yang dipakai
/// server benar-benar angka di `postgresql.conf`, dan itulah yang dilaporkan
/// UI. Kalau berkasnya tidak terbaca, `ports` kosong dan UI berkata "unknown".
pub fn spec(program: &Path, layout: &Layout, port: Option<u16>) -> ServiceSpec {
    let data = datadir(layout);
    let mut spec = ServiceSpec::new(ID, DISPLAY, program, layout.root())
        .arg("-D")
        .arg(data.to_string_lossy().to_string());
    if let Some(port) = port {
        spec = spec.port(port).ready_port(port, 60);
    }
    // PostgreSQL butuh waktu menyiapkan shared memory dan menulis log; proses
    // yang lambat siap tidak boleh dibunuh seperti layanan lain.
    spec.patient()
}

/// Kegagalan menyiapkan data directory, dengan kalimat yang menyebut berkas dan
/// langkah berikutnya.
pub fn galat_siapkan(datadir: &Path, sebab: impl std::fmt::Display) -> Error {
    Error::config(format!(
        "PostgreSQL could not prepare its data folder {}: {sebab}. Larasan tries again on the next Start all; if it keeps failing, open the folder and check that it is writable.",
        datadir.display()
    ))
}

/// Membuang kata sandi yang baru dibuat tetapi tidak sempat dipakai server.
///
/// Kalau penyetelan gagal di tengah, sandi di berkas tidak dikenal server.
/// Menyimpannya berarti aplikasi memegang sandi yang salah dan pengguna
/// terkunci dari database-nya sendiri. Sandi lama (kalau ada) tidak disentuh.
pub fn bersihkan_sandi_gagal(sandi_path: &Path, sandi_baru: bool) {
    if sandi_baru {
        let _ = std::fs::remove_file(sandi_path);
    }
}

/// Galat penyetelan kata sandi superuser pada klaster yang sudah ada.
///
/// Kalimatnya menyebut apa yang terjadi, apa yang sudah dikembalikan, dan apa
/// yang bisa dilakukan pemilik. Klaster TIDAK ditinggalkan dengan sandi yang
/// tidak diketahui siapa pun: sandi yang baru dibuat dibuang lagi oleh
/// pemanggil, dan `pg_hba.conf` sudah ditutup kembali.
pub fn galat_setel_sandi_keadaan(
    datadir: &Path,
    sebab: &str,
    server_dihentikan: bool,
    galat_pulih: Option<&str>,
) -> Error {
    // Kalimat tengahnya menyebut keadaan yang SEBENARNYA: apakah PostgreSQL
    // kini berhenti (dan karena itu situsnya mati), atau hanya akses
    // sementaranya yang ditutup.
    let keadaan = if server_dihentikan {
        " Larasan stopped the PostgreSQL server it had started with the temporary rules, and that server was running before this attempt, so PostgreSQL is stopped now; Start all starts it again."
    } else {
        " Larasan closed the temporary access again, so the database is not left open."
    };
    let pulih = match galat_pulih {
        Some(galat) => format!(" {galat}."),
        None => String::new(),
    };
    Error::config(format!(
        "PostgreSQL in {} is still installed but its superuser password could not be set: {sebab}.{keadaan}{pulih} Larasan will try once more on the next Start all. If it keeps failing, open Components, press Repair on PostgreSQL, and start it again.",
        datadir.display()
    ))
}

pub fn galat_setel_sandi(datadir: &Path, sebab: &str) -> Error {
    Error::config(format!(
        "PostgreSQL in {} is still installed but its superuser password could not be set: {sebab}. Larasan closed the temporary access again, so the database is not left open, and it will try once more on the next Start all. If it keeps failing, open Components, press Repair on PostgreSQL, and start it again.",
        datadir.display()
    ))
}

/// Selisih waktu mulai yang masih dianggap proses yang sama.
///
/// `postmaster.pid` menulis waktunya saat server mulai, dan jam sistem bisa
/// bergeser sedikit; dua menit jauh lebih longgar daripada selisih nyata antara
/// proses lama dan proses baru yang memakai PID yang sama.
pub const BATAS_SELISIH_MULAI: u64 = 120;

/// Waktu mulai server menurut `postmaster.pid` (baris ketiga, detik epoch).
pub fn waktu_mulai_postmaster(isi: &str) -> Option<u64> {
    isi.lines().nth(2)?.trim().parse::<u64>().ok()
}

/// PID dari `postmaster.pid` (baris pertama), kalau berkasnya masuk akal.
pub fn pid_postmaster(isi: &str) -> Option<u32> {
    isi.lines().next()?.trim().parse::<u32>().ok()
}

/// Data directory yang ditulis `postmaster.pid` di baris kedua.
pub fn datadir_postmaster(isi: &str) -> Option<&str> {
    isi.lines().nth(1).map(str::trim)
}

/// Port yang ditulis `postmaster.pid` di baris keempat.
pub fn port_postmaster(isi: &str) -> Option<u16> {
    isi.lines().nth(3)?.trim().parse::<u16>().ok()
}

/// Bukti yang dikumpulkan sebelum menyimpulkan bahwa sebuah proses adalah
/// sisa server PostgreSQL milik Larasan.
///
/// Setiap medan boleh kosong: yang tidak bisa dibuktikan tidak boleh
/// disimpulkan. Server yatim yang dibiarkan jauh lebih baik daripada proses
/// milik orang lain yang dibunuh.
#[derive(Debug)]
pub struct BuktiYatim<'a> {
    /// PID dari postmaster.pid.
    pub pid_berkas: u32,
    /// Data directory dari baris kedua postmaster.pid.
    pub datadir_berkas: Option<&'a str>,
    /// Data directory kita.
    pub datadir: &'a Path,
    /// Jalur program proses yang hidup, kalau bisa dibaca.
    pub exe_proses: Option<&'a Path>,
    /// Nama program proses yang hidup, kalau hanya nama yang bisa dibaca.
    pub nama_proses: Option<&'a str>,
    /// Baris perintah proses, kalau bisa dibaca.
    pub cmdline: Option<&'a str>,
    /// Port dari postmaster.pid.
    pub port_berkas: Option<u16>,
    /// Waktu mulai proses (detik epoch), kalau bisa dibaca.
    pub waktu_mulai_proses: Option<u64>,
    /// Waktu mulai dari postmaster.pid (detik epoch).
    pub waktu_mulai_berkas: Option<u64>,
    /// PID yang benar-benar memegang port itu sekarang.
    pub port_pemilik: Option<u32>,
    /// Program postgres milik Larasan yang diharapkan.
    pub exe_diharapkan: &'a Path,
}

/// Apakah proses ini boleh dihentikan sebagai sisa server Larasan.
///
/// Tiga syarat, semuanya harus terbukti: berkasnya menunjuk data directory
/// kita, programnya adalah biner postgres milik Larasan, dan prosesnya memang
/// memakai data directory kita (dari baris perintah, atau - kalau baris
/// perintah tidak terbaca - dari port yang ditulis postmaster.pid dan
/// pemiliknya sekarang).
pub fn yatim_boleh_dihentikan(bukti: &BuktiYatim<'_>) -> bool {
    if bukti.pid_berkas == 0 {
        return false;
    }
    // 1. Berkas itu milik data directory kita.
    let Some(datadir_berkas) = bukti.datadir_berkas else {
        return false;
    };
    let sama = |kiri: &str, kanan: &Path| {
        let kiri = kiri.trim();
        if kiri.is_empty() {
            return false;
        }
        let kanan = kanan.to_string_lossy();
        if cfg!(windows) {
            kiri.eq_ignore_ascii_case(&kanan)
        } else {
            kiri == kanan
        }
    };
    if !sama(datadir_berkas, bukti.datadir) {
        return false;
    }
    // 2. Programnya biner postgres milik Larasan.
    let nama_diharapkan = bukti
        .exe_diharapkan
        .file_name()
        .map(|nama| nama.to_string_lossy().to_string())
        .unwrap_or_default();
    match bukti.exe_proses {
        Some(exe) => {
            if !sama(&exe.to_string_lossy(), bukti.exe_diharapkan) {
                return false;
            }
        }
        None => {
            let nama = bukti.nama_proses.unwrap_or_default();
            if nama.is_empty() || !nama.eq_ignore_ascii_case(&nama_diharapkan) {
                return false;
            }
        }
    }
    // 3. Kalau programnya hanya dikenal dari NAMANYA (bukan jalur lengkap),
    //    nama saja tidak cukup: postmaster.pid yang basi bisa menunjuk PID
    //    yang sekarang dipakai postgres.exe lain yang kebetulan memegang port
    //    yang sama. Waktu mulai proses harus cocok dengan waktu di berkas.
    if bukti.exe_proses.is_none() {
        match (bukti.waktu_mulai_proses, bukti.waktu_mulai_berkas) {
            (Some(proses), Some(berkas)) => {
                let selisih = proses.abs_diff(berkas);
                if selisih > BATAS_SELISIH_MULAI {
                    return false;
                }
            }
            _ => return false,
        }
    }
    // 4. Prosesnya memakai data directory kita.
    match bukti.cmdline {
        Some(cmdline) => {
            let datadir = bukti.datadir.to_string_lossy().to_string();
            cmdline.contains("-D") && cmdline.contains(&datadir)
        }
        None => match (bukti.port_berkas, bukti.port_pemilik) {
            (Some(_), Some(pemilik)) => pemilik == bukti.pid_berkas,
            _ => false,
        },
    }
}

/// Baris di `pg_hba.conf` yang bukan aturan Larasan dan bukan penanda Larasan.
///
/// Berkas ini milik aplikasi, jadi baris seperti itu akan diganti. Jumlahnya
/// dilaporkan supaya pemilik yang pernah menambahkan aturan sendiri tahu
/// bahwa aturannya hilang, bukan menemukannya sendiri suatu hari.
pub fn baris_aturan_asing(isi: &str) -> Vec<String> {
    let larasan: Vec<String> = isi_pg_hba()
        .lines()
        .map(|baris| baris.trim().to_string())
        .collect();
    isi.lines()
        .map(str::trim)
        .filter(|baris| !baris.is_empty())
        .filter(|baris| !baris.starts_with('#'))
        .filter(|baris| !larasan.iter().any(|milik| milik == baris))
        .map(|baris| baris.to_string())
        .collect()
}

/// Apakah `pg_hba.conf` masih memuat aturan trust SEMENTARA milik Larasan.
///
/// Berkas seperti itu hanya boleh ada selama Larasan menyetel kata sandi
/// superuser. Kalau ia ditemukan saat start, proses Larasan sebelumnya mati di
/// tengah jendela trust dan aturannya harus dikembalikan lebih dulu.
pub fn hba_sementara_tertinggal(isi: &str) -> bool {
    isi.contains("sementara oleh Larasan")
}

/// Apakah keluaran psql berarti server menolak autentikasi.
///
/// Keadaan ini bukan "database belum siap" biasa: klaster ada, server jalan,
/// dan sandi yang Larasan simpan tidak diterima. Panel yang menampilkan
/// keadaan sehat membuat pengguna baru tahu saat ada yang mencoba memakainya.
pub fn galat_autentikasi(keluaran: &str) -> bool {
    let kecil = keluaran.to_ascii_lowercase();
    kecil.contains("password authentication failed")
        || kecil.contains("no password supplied")
        || kecil.contains("authentication failed")
}

/// Galat untuk keadaan "sandi tersimpan ditolak server".
///
/// Kalimatnya menyebut sebabnya dan apa yang bisa dilakukan, bukan meneruskan
/// keluaran vendor apa adanya.
pub fn galat_sandi_ditolak(datadir: &Path, sandi_path: &Path, sebab: &str) -> Error {
    // Kalimat ini TIDAK boleh menjanjikan pemulihan yang tidak dijalankan.
    // Menyalakan Larasan lagi tidak menyetel sandi baru: `init_postgres`
    // berhenti lebih awal begitu berkas sandi ada dan pg_hba.conf sudah aturan
    // Larasan, jadi sandi tersimpan yang ditolak server tetap tersimpan. Repair
    // hanya memasang ulang berkas program, bukan sandi klaster. Yang benar:
    // sebut keadaannya, dan katakan bahwa Larasan belum bisa memperbaikinya.
    Error::config(format!(
        "PostgreSQL in {} is running but it rejects the superuser password Larasan has stored, so the database cannot be used yet: {sebab}. The usual cause is a secrets folder restored from an older backup, or a superuser password changed by hand. Larasan cannot reset that password yet: starting Larasan again keeps the stored password, and Repair only reinstalls PostgreSQL's files. To recover, set the cluster's superuser password back to the one in {} by hand, or restore a secrets folder that matches this cluster.",
        datadir.display(),
        sandi_path.display()
    ))
}

/// Apakah klaster yang sudah ada masih perlu diberi kata sandi.
///
/// Dua keadaan yang harus diperbaiki: belum ada berkas kata sandi superuser
/// (klaster dari versi yang memakai `--auth=trust`), atau `pg_hba.conf` belum
/// memakai aturan Larasan. Keduanya berarti akun lokal lain bisa masuk tanpa
/// sandi.
pub fn perlu_setel_sandi(sandi_ada: bool, isi_hba: &str) -> bool {
    !sandi_ada || !hba_sesuai(isi_hba)
}

/// `pg_hba.conf` sementara: trust hanya untuk loopback, hanya selama Larasan
/// menyetel kata sandi superuser. Ditulis ulang menjadi `isi_pg_hba()` sesudah
/// sandinya tersimpan.
pub fn isi_pg_hba_sementara() -> String {
    let mut out = String::new();
    out.push_str("# sementara oleh Larasan: menyetel kata sandi superuser, lalu ditutup lagi\n");
    out.push_str("host    all       all   127.0.0.1/32  trust\n");
    out.push_str("host    all       all   ::1/128       trust\n");
    out
}

/// Variabel lingkungan untuk klien PostgreSQL.
///
/// Kata sandi tidak pernah masuk ke argumen perintah: argumen proses bisa
/// dibaca proses lain di mesin yang sama. `PGPASSWORD` adalah cara resmi klien
/// psql menerima kata sandi tanpa argumen.
pub fn psql_env(layout: &Layout) -> Vec<(String, String)> {
    match crate::secret::read(&superuser_password_path(layout)) {
        Some(sandi) => vec![("PGPASSWORD".to_string(), sandi)],
        None => Vec::new(),
    }
}

/// Nama database contoh dan pengguna yang dibuat Larasan.
pub const DATABASE_CONTOH: &str = "larasan";
pub const USER_CONTOH: &str = "larasan";

/// Berkas kata sandi pengguna contoh.
pub fn password_path(layout: &Layout) -> PathBuf {
    layout.secrets().join("postgres-app-password.txt")
}

/// Penanda bahwa database dan pengguna contoh sudah dibuat.
pub fn marker_path(layout: &Layout) -> PathBuf {
    layout.data().join("pgdata").join(".larasan-app-user-ok")
}

/// Koneksi database contoh seperti yang ditampilkan panel dan dikirim ke SQLsan.
pub fn akses(layout: &Layout, port: u16) -> crate::dbinit::Access {
    crate::dbinit::Access {
        engine: ID.to_string(),
        host: "127.0.0.1".to_string(),
        port,
        database: DATABASE_CONTOH.to_string(),
        user: USER_CONTOH.to_string(),
        password_path: password_path(layout),
        ready: marker_path(layout).is_file() && password_path(layout).is_file(),
    }
}

/// SQL yang membuat pengguna dan database contoh.
///
/// Dipisah dari penjalanannya supaya bisa diuji tanpa server. Kata sandi
/// berasal dari `secret::generate_password` (huruf dan angka), tetapi tanda
/// kutip tetap dilipat: satu tanda kutip yang lolos akan mengubah arti kalimat
/// SQL, dan itu tidak boleh bergantung pada bentuk kata sandinya.
pub fn pernyataan_contoh(kata_sandi: &str) -> Vec<String> {
    let sandi = kata_sandi.replace('\'', "''");
    vec![
        format!("CREATE ROLE {USER_CONTOH} LOGIN PASSWORD '{sandi}'"),
        format!("CREATE DATABASE {DATABASE_CONTOH} OWNER {USER_CONTOH}"),
    ]
}

/// Argumen `psql` untuk menjalankan satu kalimat SQL.
///
/// Tanpa kata sandi di argumen: argumen proses terlihat oleh pengguna lain di
/// mesin yang sama, dan server lokal memakai `--auth=trust` di loopback.
/// Argumen psql yang membaca SQL dari stdin, bukan dari baris perintah.
///
/// SQL yang memuat kata sandi TIDAK boleh lewat argumen: daftar proses bisa
/// dibaca pengguna lain di mesin yang sama, dan berkas log proses ikut
/// menyimpannya. Lewat stdin, sandi hanya ada di memori dua proses.
pub fn argumen_psql_stdin(port: u16) -> Vec<String> {
    vec![
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--username".to_string(),
        "postgres".to_string(),
        "--dbname".to_string(),
        "postgres".to_string(),
        "--no-psqlrc".to_string(),
        "--quiet".to_string(),
        "--set".to_string(),
        "ON_ERROR_STOP=1".to_string(),
        "--file".to_string(),
        "-".to_string(),
    ]
}

pub fn argumen_psql(port: u16, sql: &str) -> Vec<String> {
    vec![
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--username".to_string(),
        "postgres".to_string(),
        "--dbname".to_string(),
        "postgres".to_string(),
        "--no-psqlrc".to_string(),
        "--quiet".to_string(),
        "--set".to_string(),
        "ON_ERROR_STOP=1".to_string(),
        "--command".to_string(),
        sql.to_string(),
    ]
}

/// Apakah galat `psql` berarti objeknya sudah ada.
///
/// Pemasangan ulang atau percobaan kedua tidak boleh gagal hanya karena
/// database dan penggunanya sudah dibuat percobaan pertama.
pub fn sudah_ada(stderr: &str) -> bool {
    stderr.contains("already exists")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_dibaca_dari_baris_aktif_saja() {
        let teks = "#port = 5432\nlisten_addresses = 'localhost'\nport = 5433\n# port = 5440\n";
        assert_eq!(crate::port_aktif::port_postgres(teks), Some(5433));
        // Berkas bawaan PostgreSQL hanya punya baris komentar: tidak ada port
        // yang bisa dilaporkan.
        assert_eq!(crate::port_aktif::port_postgres("#port = 5432\n"), None);
        // Bentuk lain yang sah: tanpa spasi dan dengan tanda kutip.
        assert_eq!(crate::port_aktif::port_postgres("port=5434\n"), Some(5434));
        assert_eq!(
            crate::port_aktif::port_postgres("port = '5435'\n"),
            Some(5435)
        );
    }

    #[test]
    fn konfigurasi_larasan_mengganti_baris_lama_bukan_menambah() {
        let teks = "#port = 5432\nlisten_addresses = '*'\nport = 5433\nshared_buffers = 128MB\n";
        let hasil = sisipkan_konfigurasi(teks, 5432);
        assert_eq!(
            hasil.matches("\nport = ").count(),
            1,
            "hanya satu baris port yang aktif: {hasil}"
        );
        assert!(hasil.contains("port = 5432"), "{hasil}");
        assert!(!hasil.contains("port = 5433"), "{hasil}");
        // Baris `listen_addresses = '*'` yang aktif diganti, bukan ditambah:
        // dua baris untuk kunci yang sama membuat yang terakhir menang.
        assert_eq!(
            hasil.matches("listen_addresses =").count(),
            1,
            "hanya satu baris listen_addresses yang aktif: {hasil}"
        );
        assert!(hasil.contains("listen_addresses = '127.0.0.1'"), "{hasil}");
        assert!(!hasil.contains("listen_addresses = '*'"), "{hasil}");
        assert!(
            hasil.contains("shared_buffers = 128MB"),
            "baris lain tidak boleh hilang: {hasil}"
        );
        assert_eq!(crate::port_aktif::port_postgres(&hasil), Some(5432));
    }

    #[test]
    fn data_directory_baru_dikenali_dari_penanda_initdb() {
        let dir = crate::testutil::tempdir_aman();
        let data = dir.path().join("postgres");
        assert!(!sudah_disiapkan(&data));
        std::fs::create_dir_all(&data).expect("folder");
        assert!(!sudah_disiapkan(&data), "folder kosong belum disiapkan");
        std::fs::write(data.join("PG_VERSION"), "17\n").expect("penanda");
        assert!(sudah_disiapkan(&data));
    }

    #[test]
    fn konfigurasi_yang_tidak_ada_menghasilkan_unknown_beserta_berkasnya() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let port = crate::port_aktif::baca_postgres(&layout);
        assert!(port.ports.is_empty());
        assert_eq!(port.utama(), None);
        assert!(
            port.berkas[0].ends_with("postgresql.conf"),
            "{:?}",
            port.berkas
        );
        let galat = port.galat.clone().unwrap_or_default();
        assert!(galat.contains("could not be read"), "{galat}");
    }

    #[test]
    fn folder_versi_tanpa_program_bukan_postgresql_terpasang() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let kosong = layout.component_dir(ID).join("17.7");
        std::fs::create_dir_all(kosong.join("bin")).expect("bin");
        assert!(
            terpasang_larasan(&layout).is_empty(),
            "folder tanpa bin/postgres bukan instalasi"
        );
        std::fs::write(
            kosong
                .join("bin")
                .join(crate::platform::exe_name("postgres")),
            "stub",
        )
        .expect("program");
        let terdeteksi = terpasang_larasan(&layout);
        assert_eq!(terdeteksi.len(), 1);
        assert_eq!(terdeteksi[0].versi, "17.7");
        assert_eq!(terdeteksi[0].sumber, Sumber::Larasan);
    }

    #[test]
    fn pernyataan_contoh_membuat_pengguna_lalu_database() {
        let sql = pernyataan_contoh("rahasia123");
        assert_eq!(sql.len(), 2);
        assert!(sql[0].starts_with("CREATE ROLE larasan LOGIN PASSWORD '"));
        assert!(sql[1].starts_with("CREATE DATABASE larasan OWNER larasan"));
        // Tanda kutip di kata sandi dilipat, bukan dibiarkan memutus kalimat.
        let aneh = pernyataan_contoh("a'b");
        assert!(aneh[0].contains("'a''b'"), "{}", aneh[0]);
    }

    #[test]
    fn argumen_psql_tidak_membawa_kata_sandi_dan_berhenti_pada_galat() {
        let args = argumen_psql(5433, "SELECT 1");
        assert!(args.contains(&"5433".to_string()));
        assert!(args.contains(&"ON_ERROR_STOP=1".to_string()));
        assert!(args.contains(&"SELECT 1".to_string()));
        assert!(
            !args
                .iter()
                .any(|arg| arg.to_lowercase().contains("password")),
            "kata sandi tidak boleh ada di argumen proses: {args:?}"
        );
    }

    #[test]
    fn objek_yang_sudah_ada_dikenali_dari_pesan_psql() {
        assert!(sudah_ada("ERROR:  database \"larasan\" already exists"));
        assert!(sudah_ada("ERROR:  role \"larasan\" already exists"));
        assert!(!sudah_ada("ERROR:  could not connect to server"));
    }

    #[test]
    fn akses_menyebut_database_dan_berkas_sandi_contoh() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        let access = akses(&layout, 5433);
        assert_eq!(access.engine, "postgres");
        assert_eq!(access.database, "larasan");
        assert_eq!(access.user, "larasan");
        assert_eq!(access.port, 5433);
        assert!(!access.ready, "belum ada penanda, jadi belum siap");
        assert!(access.password_path.ends_with("postgres-app-password.txt"));
    }

    #[test]
    fn argumen_initdb_memakai_scram_dan_berkas_kata_sandi() {
        let dir = crate::testutil::tempdir_aman();
        let data = dir.path().join("postgres");
        let pwfile = dir.path().join("pw.txt");
        let args = argumen_initdb(&data, &pwfile);
        assert_eq!(args[0], "-D");
        assert_eq!(args[1], data.to_string_lossy());
        // Klaster baru tidak boleh lahir dengan trust: akun lokal lain akan
        // menjadi superuser tanpa sandi.
        assert!(args.contains(&"--auth=scram-sha-256".to_string()));
        assert!(!args.iter().any(|arg| arg.contains("trust")));
        // Kata sandi lewat berkas, bukan argumen: argumen proses terbaca
        // proses lain di mesin yang sama.
        let posisi = args
            .iter()
            .position(|arg| arg == "--pwfile")
            .expect("--pwfile");
        assert_eq!(args[posisi + 1], pwfile.to_string_lossy());
        assert!(args.contains(&"--encoding=UTF8".to_string()));
    }

    /// Klaster lama (tanpa berkas sandi, pg_hba bawaan trust) harus dianggap
    /// perlu disetel sandinya; klaster yang sudah benar tidak.
    #[test]
    fn yatim_hanya_dihentikan_dengan_bukti_lengkap() {
        let data = Path::new("/data/pgdata");
        let exe = Path::new("/bin/postgres");
        let lengkap = BuktiYatim {
            pid_berkas: 4242,
            datadir_berkas: Some("/data/pgdata"),
            datadir: data,
            exe_proses: Some(exe),
            nama_proses: None,
            cmdline: Some("/bin/postgres -D /data/pgdata"),
            port_berkas: Some(5432),
            port_pemilik: Some(4242),
            waktu_mulai_proses: None,
            waktu_mulai_berkas: None,
            exe_diharapkan: exe,
        };
        assert!(yatim_boleh_dihentikan(&lengkap));

        // Program lain di folder data kita: bukan sisa Larasan.
        let exe_lain = BuktiYatim {
            exe_proses: Some(Path::new("/usr/bin/python3")),
            ..lengkap_ulang(&lengkap)
        };
        assert!(!yatim_boleh_dihentikan(&exe_lain));

        // Berkasnya menunjuk folder data lain.
        let data_lain = BuktiYatim {
            datadir_berkas: Some("/data/pgdata-lama"),
            ..lengkap_ulang(&lengkap)
        };
        assert!(!yatim_boleh_dihentikan(&data_lain));

        // Tanpa baris perintah DAN port tidak membuktikan apa pun.
        let tanpa_bukti = BuktiYatim {
            cmdline: None,
            port_pemilik: Some(999),
            ..lengkap_ulang(&lengkap)
        };
        assert!(!yatim_boleh_dihentikan(&tanpa_bukti));

        // Tanpa baris perintah, port yang dipegang PID itu sendiri sudah bukti.
        let lewat_port = BuktiYatim {
            cmdline: None,
            ..lengkap_ulang(&lengkap)
        };
        assert!(yatim_boleh_dihentikan(&lewat_port));

        // PID 0 atau tanpa keterangan apa pun: jangan sentuh.
        let nol = BuktiYatim {
            pid_berkas: 0,
            ..lengkap_ulang(&lengkap)
        };
        assert!(!yatim_boleh_dihentikan(&nol));
        let kosong = BuktiYatim {
            datadir_berkas: None,
            ..lengkap_ulang(&lengkap)
        };
        assert!(!yatim_boleh_dihentikan(&kosong));
    }

    /// Pembantu: menyalin bukti tanpa meminjam medan yang sudah dipinjam.
    fn lengkap_ulang<'a>(asli: &BuktiYatim<'a>) -> BuktiYatim<'a> {
        BuktiYatim {
            pid_berkas: asli.pid_berkas,
            datadir_berkas: asli.datadir_berkas,
            datadir: asli.datadir,
            exe_proses: asli.exe_proses,
            nama_proses: asli.nama_proses,
            cmdline: asli.cmdline,
            port_berkas: asli.port_berkas,
            port_pemilik: asli.port_pemilik,
            waktu_mulai_proses: asli.waktu_mulai_proses,
            waktu_mulai_berkas: asli.waktu_mulai_berkas,
            exe_diharapkan: asli.exe_diharapkan,
        }
    }

    /// Jalur nama-saja (Windows) hanya boleh menghentikan proses kalau waktu
    /// mulainya cocok dengan postmaster.pid.
    #[test]
    fn nama_saja_perlu_waktu_mulai_yang_cocok() {
        let data = Path::new("/data/pgdata");
        // Jalur program lengkap yang namanya sama dengan nama proses.
        let exe = Path::new("/pg/bin/postgres.exe");
        let dasar = BuktiYatim {
            pid_berkas: 77,
            datadir_berkas: Some("/data/pgdata"),
            datadir: data,
            exe_proses: None,
            nama_proses: Some("postgres.exe"),
            cmdline: None,
            port_berkas: Some(5432),
            port_pemilik: Some(77),
            waktu_mulai_proses: Some(1_700_000_000),
            waktu_mulai_berkas: Some(1_700_000_030),
            exe_diharapkan: exe,
        };
        assert!(
            yatim_boleh_dihentikan(&dasar),
            "nama cocok, port cocok, waktu mulai cocok -> boleh"
        );

        // PID yang sama, tetapi prosesnya mulai jauh sesudah berkas ditulis:
        // postmaster.pid basi, dan prosesnya bukan sisa kita.
        let basi = BuktiYatim {
            waktu_mulai_proses: Some(1_700_090_000),
            ..salin_bukti(&dasar)
        };
        assert!(
            !yatim_boleh_dihentikan(&basi),
            "waktu mulai tidak cocok -> jangan sentuh"
        );

        // Tanpa waktu mulai sama sekali, nama saja tidak cukup.
        let tanpa_waktu = BuktiYatim {
            waktu_mulai_proses: None,
            waktu_mulai_berkas: None,
            ..salin_bukti(&dasar)
        };
        assert!(!yatim_boleh_dihentikan(&tanpa_waktu));
    }

    /// Pembantu: salin bukti untuk variasi uji.
    fn salin_bukti<'a>(asli: &BuktiYatim<'a>) -> BuktiYatim<'a> {
        BuktiYatim {
            pid_berkas: asli.pid_berkas,
            datadir_berkas: asli.datadir_berkas,
            datadir: asli.datadir,
            exe_proses: asli.exe_proses,
            nama_proses: asli.nama_proses,
            cmdline: asli.cmdline,
            port_berkas: asli.port_berkas,
            port_pemilik: asli.port_pemilik,
            waktu_mulai_proses: asli.waktu_mulai_proses,
            waktu_mulai_berkas: asli.waktu_mulai_berkas,
            exe_diharapkan: asli.exe_diharapkan,
        }
    }

    /// Butir 7: penolakan autentikasi dikenali, dan kalimatnya menyebut sebab
    /// serta jalan keluarnya. Uji ini merah kalau pengenalnya dilepas.
    #[test]
    fn penolakan_autentikasi_dikenali_dan_dijelaskan() {
        for teks in [
            "psql: error: FATAL:  password authentication failed for user \"postgres\"",
            "FATAL: no password supplied",
            "authentication failed for user postgres",
        ] {
            assert!(galat_autentikasi(teks), "harus dikenali: {teks}");
        }
        // Galat lain bukan penolakan autentikasi.
        assert!(!galat_autentikasi("database \"larasan\" already exists"));
        assert!(!galat_autentikasi("could not connect to server"));
        assert!(!galat_autentikasi(""));

        let pesan = galat_sandi_ditolak(
            Path::new("/data/pgdata"),
            Path::new("/data/secrets/postgres-superuser"),
            "password authentication failed",
        )
        .to_string();
        assert!(
            pesan.contains("rejects the superuser password"),
            "pesan harus menyebut sandi ditolak: {pesan}"
        );
        // Jalan keluar yang disebut harus jalan keluar yang benar-benar ada.
        // Dulu pesan ini menjanjikan "start Larasan again so it sets a new
        // password", padahal start berhenti sebelum menyetel apa pun.
        assert!(
            !pesan.contains("start Larasan again so it sets a new password"),
            "pesan tidak boleh menjanjikan setel sandi otomatis: {pesan}"
        );
        assert!(
            pesan.contains("cannot reset that password yet"),
            "pesan harus jujur bahwa Larasan belum bisa: {pesan}"
        );
        assert!(
            pesan.contains("starting Larasan again keeps the stored password"),
            "pesan harus menyebut bahwa menyalakan ulang tidak menolong: {pesan}"
        );
        assert!(
            pesan.contains("/data/secrets/postgres-superuser"),
            "berkas sandi yang harus dicocokkan disebut: {pesan}"
        );
        assert!(
            pesan.contains("Repair"),
            "Repair disebut apa adanya: {pesan}"
        );
        assert!(
            pesan.contains("secrets folder"),
            "sebab yang paling mungkin disebut: {pesan}"
        );
    }

    #[test]
    fn aturan_asing_dihitung() {
        assert!(baris_aturan_asing(&isi_pg_hba()).is_empty());
        assert!(baris_aturan_asing("").is_empty());
        assert!(baris_aturan_asing("# komentar\n\n").is_empty());
        let dengan_aturan = format!(
            "{}host all all 192.168.1.0/24 scram-sha-256\n",
            isi_pg_hba()
        );
        assert_eq!(
            baris_aturan_asing(&dengan_aturan),
            vec!["host all all 192.168.1.0/24 scram-sha-256".to_string()]
        );
        assert!(hba_sementara_tertinggal(&isi_pg_hba_sementara()));
    }

    #[test]
    fn penanda_trust_sementara_dikenali() {
        assert!(hba_sementara_tertinggal(&isi_pg_hba_sementara()));
        assert!(!hba_sementara_tertinggal(&isi_pg_hba()));
        assert!(!hba_sementara_tertinggal(""));
        // Aturan yang ditulis pemilik sendiri, tanpa penanda Larasan, bukan
        // sisa jendela trust: tidak boleh ditimpa diam-diam.
        assert!(!hba_sementara_tertinggal(
            "host all all 127.0.0.1/32 trust\n"
        ));
    }

    #[test]
    fn klaster_lama_perlu_setel_sandi() {
        let hba_lama = "host all all 127.0.0.1/32 trust\nhost all all ::1/128 trust\n";
        assert!(
            perlu_setel_sandi(false, hba_lama),
            "tanpa sandi berarti perlu"
        );
        assert!(
            perlu_setel_sandi(true, hba_lama),
            "pg_hba trust berarti perlu"
        );
        assert!(
            !perlu_setel_sandi(true, &isi_pg_hba()),
            "sudah benar berarti tidak perlu"
        );
        // Berkas sementara (trust untuk menyetel sandi) juga bukan keadaan
        // akhir: kalau prosesnya terputus di tengah, ia ditutup pada start
        // berikutnya.
        assert!(perlu_setel_sandi(true, &isi_pg_hba_sementara()));
    }

    /// Jalur gagal penyetelan sandi: sandi baru dibuang, sandi lama dibiarkan.
    #[test]
    fn sandi_baru_dibuang_saat_penyetelan_gagal() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("sandi.txt");
        std::fs::write(&path, "baru").expect("berkas");
        bersihkan_sandi_gagal(&path, true);
        assert!(!path.exists(), "sandi yang tidak terpakai harus dibuang");

        std::fs::write(&path, "lama").expect("berkas");
        bersihkan_sandi_gagal(&path, false);
        assert!(path.exists(), "sandi lama tidak boleh disentuh");
        assert_eq!(std::fs::read_to_string(&path).expect("isi"), "lama");
    }

    #[test]
    fn pg_hba_hanya_loopback_dengan_scram() {
        let isi = isi_pg_hba();
        assert!(isi.contains("127.0.0.1/32  scram-sha-256"));
        assert!(isi.contains("::1/128       scram-sha-256"));
        assert!(!isi.contains("trust"), "tidak boleh ada trust: {}", isi);
        assert!(
            !isi.contains("0.0.0.0/0"),
            "tidak boleh menerima semua alamat"
        );
        assert!(hba_sesuai(&isi));
        // Berkas bawaan initdb (trust untuk loopback) tidak dianggap sesuai,
        // supaya klaster lama ikut ditulis ulang.
        let bawaan = "host all all 127.0.0.1/32 trust\nhost all all ::1/128 trust\n";
        assert!(!hba_sesuai(bawaan));
    }
}
