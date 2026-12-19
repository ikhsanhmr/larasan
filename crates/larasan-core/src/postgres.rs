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

/// Port dari isi `postgresql.conf`.
///
/// Hanya baris yang tidak dikomentari yang dihitung: baris `#port = 5432`
/// adalah contoh bawaan PostgreSQL, bukan keadaan server.
pub fn port_dari_conf(teks: &str) -> Option<u16> {
    for baris in teks.lines() {
        let isi = match baris.find('#') {
            Some(potong) => &baris[..potong],
            None => baris,
        };
        let isi = isi.trim();
        if isi.is_empty() {
            continue;
        }
        let (kunci, nilai) = match isi.split_once('=') {
            Some(pasangan) => pasangan,
            None => continue,
        };
        if !kunci.trim().eq_ignore_ascii_case("port") {
            continue;
        }
        // Nilai bisa diikuti satuan atau tanda kutip: "5432", '5432', 5432.
        let bersih = nilai.trim().trim_matches('\'').trim_matches('"').trim();
        let angka: String = bersih.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(port) = angka.parse::<u16>() {
            return Some(port);
        }
    }
    None
}

/// Port efektif PostgreSQL, dibaca dari `postgresql.conf` di data directory.
pub fn baca_port(layout: &Layout) -> crate::port_aktif::PortTerbaca {
    let path = conf_path(layout);
    let tampil = path.to_string_lossy().to_string();
    match std::fs::read_to_string(&path) {
        Ok(teks) => match port_dari_conf(&teks) {
            Some(port) => crate::port_aktif::PortTerbaca::dari_berkas(vec![port], tampil),
            None => crate::port_aktif::PortTerbaca::dari_berkas(
                Vec::new(),
                tampil,
            )
            .dengan_galat(
                "postgresql.conf has no active port line, so the port it uses is unknown"
                    .to_string(),
            ),
        },
        Err(err) => crate::port_aktif::PortTerbaca::dari_berkas(Vec::new(), tampil)
            .dengan_galat(format!("postgresql.conf could not be read: {err}")),
    }
}

/// Apakah data directory sudah pernah disiapkan.
///
/// `PG_VERSION` ditulis `initdb` dan tidak ada di folder kosong; memakai
/// penanda ini lebih jujur daripada memeriksa jumlah berkas.
pub fn sudah_disiapkan(datadir: &Path) -> bool {
    datadir.join("PG_VERSION").is_file()
}

/// Argumen `initdb` untuk data directory baru.
///
/// Tanpa kata sandi: PostgreSQL hanya mendengarkan 127.0.0.1 (lihat
/// `baris_konfigurasi`), dan `--auth=trust` di loopback adalah cara yang sama
/// dengan MariaDB tanpa kata sandi root di mesin lokal. `--no-locale` dipakai
/// supaya hasilnya sama di mesin dengan locale apa pun.
pub fn argumen_initdb(datadir: &Path) -> Vec<String> {
    vec![
        "-D".to_string(),
        datadir.to_string_lossy().to_string(),
        "-U".to_string(),
        "postgres".to_string(),
        "--auth=trust".to_string(),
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
        assert_eq!(port_dari_conf(teks), Some(5433));
        // Berkas bawaan PostgreSQL hanya punya baris komentar: tidak ada port
        // yang bisa dilaporkan.
        assert_eq!(port_dari_conf("#port = 5432\n"), None);
        // Bentuk lain yang sah: tanpa spasi dan dengan tanda kutip.
        assert_eq!(port_dari_conf("port=5434\n"), Some(5434));
        assert_eq!(port_dari_conf("port = '5435'\n"), Some(5435));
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
        assert_eq!(port_dari_conf(&hasil), Some(5432));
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
        let port = baca_port(&layout);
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
    fn argumen_initdb_menyiapkan_folder_dan_tanpa_kata_sandi() {
        let dir = crate::testutil::tempdir_aman();
        let data = dir.path().join("postgres");
        let args = argumen_initdb(&data);
        assert_eq!(args[0], "-D");
        assert_eq!(args[1], data.to_string_lossy());
        assert!(args.contains(&"--auth=trust".to_string()));
        assert!(args.contains(&"--encoding=UTF8".to_string()));
    }
}
