//! Pembuatan user dan database awal untuk MariaDB.
//!
//! Menyiapkan data directory saja tidak cukup: server menyala, tetapi pengguna
//! baru tidak punya database dan tidak punya user selain superuser, sehingga
//! aplikasi apa pun yang mau dipasang langsung gagal tersambung. Langkah ini
//! membuat satu database `larasan` dan satu user `larasan` dengan kata sandi
//! acak yang disimpan di `data/secrets`.
//!
//! PostgreSQL tidak lagi dikelola Larasan, jadi seluruh langkah di modul ini
//! hanya untuk MariaDB.
//!
//! Idempoten: setelah berhasil, penanda di folder data membuat langkah ini
//! tidak dijalankan lagi.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;
use crate::secret;

/// Mesin database yang dikelola Larasan. PostgreSQL sudah dihapus, jadi tidak
/// ada lagi nama mesin yang perlu dipilih di sini.
pub const ENGINE: &str = "mysql";

pub const DATABASE: &str = "larasan";
pub const USER: &str = "larasan";

/// Keterangan sambungan yang bisa ditampilkan ke pengguna.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Access {
    pub engine: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password_path: PathBuf,
    /// User dan database sudah dibuat (penanda ada dan berkas sandi ada).
    pub ready: bool,
}

pub fn access(layout: &Layout, port: u16) -> Access {
    Access {
        engine: ENGINE.to_string(),
        host: "127.0.0.1".to_string(),
        port,
        database: DATABASE.to_string(),
        user: USER.to_string(),
        password_path: password_path(layout),
        ready: ready(layout),
    }
}

fn password_path(layout: &Layout) -> PathBuf {
    layout.secrets().join(format!("{ENGINE}-app-password.txt"))
}

fn marker_path(layout: &Layout) -> PathBuf {
    layout.data().join(ENGINE).join(".larasan-app-user-ok")
}

/// Berkas kata sandi root MariaDB.
///
/// Root tanpa kata sandi berarti siapa pun yang bisa menghubungi port 3306
/// menjadi administrator database. Kata sandinya dibuat acak di sini dan
/// dipakai juga oleh `mysqldump` dan restore.
pub fn mysql_root_password_path(layout: &Layout) -> PathBuf {
    layout.secrets().join("mysql-root-password.txt")
}

/// Variabel lingkungan untuk klien MariaDB.
///
/// Kata sandi tidak pernah masuk ke argumen perintah: argumen proses bisa
/// dibaca proses lain di mesin yang sama.
pub fn mysql_env(layout: &Layout) -> Vec<(String, String)> {
    match secret::read(&mysql_root_password_path(layout)) {
        Some(password) => vec![("MYSQL_PWD".to_string(), password)],
        None => Vec::new(),
    }
}

fn ready(layout: &Layout) -> bool {
    marker_path(layout).is_file() && password_path(layout).is_file()
}

/// SQL untuk MariaDB. Kata sandi hanya berisi huruf hex, jadi tidak ada tanda
/// kutip yang perlu di-escape.
///
/// `root_password` disetel **paling akhir**: klien mysql berhenti di galat
/// pertama, jadi kalau ada perintah sebelumnya yang gagal, kata sandi root
/// belum berubah dan percobaan berikutnya masih bisa masuk.
pub fn mysql_sql(password: &str, root_password: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "CREATE DATABASE IF NOT EXISTS `{DATABASE}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;\n"
    ));
    for host in ["localhost", "127.0.0.1"] {
        out.push_str(&format!(
            "CREATE USER IF NOT EXISTS '{USER}'@'{host}' IDENTIFIED BY '{password}';\n"
        ));
        out.push_str(&format!(
            "ALTER USER '{USER}'@'{host}' IDENTIFIED BY '{password}';\n"
        ));
        out.push_str(&format!(
            "GRANT ALL PRIVILEGES ON `{DATABASE}`.* TO '{USER}'@'{host}';\n"
        ));
    }
    out.push_str("FLUSH PRIVILEGES;\n");
    // Kata sandi root: tanpa ini MariaDB lokal punya administrator tanpa
    // kata sandi, dan siapa pun di mesin yang sama bisa membacanya.
    for host in ["localhost", "127.0.0.1"] {
        out.push_str(&format!(
            "CREATE USER IF NOT EXISTS 'root'@'{host}' IDENTIFIED BY '{root_password}';\n"
        ));
        out.push_str(&format!(
            "ALTER USER 'root'@'{host}' IDENTIFIED BY '{root_password}';\n"
        ));
        out.push_str(&format!(
            "GRANT ALL PRIVILEGES ON *.* TO 'root'@'{host}' WITH GRANT OPTION;\n"
        ));
    }
    out.push_str("FLUSH PRIVILEGES;\n");
    out
}

/// Membuat user dan database awal kalau belum pernah berhasil.
///
/// `base` adalah folder versi komponen yang aktif (berisi `bin/`). Server harus
/// sudah menyala: perintah klien dijalankan ke `127.0.0.1:<port>`.
pub fn ensure(layout: &Layout, base: &Path, port: u16) -> Result<Access> {
    let mut hasil = access(layout, port);
    let mut alasan_penanda: Option<String> = None;
    if hasil.ready {
        // Penanda hanya berarti "langkah ini pernah selesai". Datadir bisa
        // diganti, dan percobaan yang gagal di tengah bisa meninggalkan
        // penanda tanpa user yang benar-benar bisa masuk. Jadi penandanya
        // dibuktikan dengan koneksi sungguhan; kalau gagal, penanda dibuang
        // dan langkah ini dicoba sekali lagi (SQL-nya idempoten).
        match periksa_koneksi(layout, base, port) {
            StatusKoneksi::Ditolak(alasan) => {
                let _ = std::fs::remove_file(marker_path(layout));
                alasan_penanda = Some(alasan);
            }
            StatusKoneksi::Terhubung | StatusKoneksi::TidakBisaDiperiksa => return Ok(hasil),
        }
    }
    std::fs::create_dir_all(layout.secrets()).map_err(|e| Error::io(layout.secrets(), e))?;

    let password = match secret::read(&hasil.password_path) {
        Some(existing) => existing,
        None => {
            let generated = secret::generate_password()?;
            secret::write(&hasil.password_path, &format!("{generated}\n"))?;
            generated
        }
    };

    // Kata sandi root MariaDB. Dua hal berbeda dipisahkan di sini: nilai yang
    // akan **disetel** di SQL, dan nilai yang dipakai untuk **menyambung**
    // sekarang. Kalau berkasnya baru dibuat, root belum punya kata sandi,
    // jadi percobaan pertama harus tanpa kata sandi.
    let mut sandi_root_lama: Option<String> = None;
    let sandi_root = match secret::read(&mysql_root_password_path(layout)) {
        Some(existing) => {
            sandi_root_lama = Some(existing.clone());
            existing
        }
        None => {
            let generated = secret::generate_password()?;
            secret::write(&mysql_root_password_path(layout), &format!("{generated}\n"))?;
            generated
        }
    };

    let sql = mysql_sql(&password, &sandi_root);
    // Berkas SQL memuat kata sandi, jadi ditulis dengan izin ketat dan dihapus
    // setelah dipakai. Kata sandi tidak pernah masuk ke argumen perintah, yang
    // bisa dibaca proses lain di mesin yang sama.
    let sql_file = layout.tmp().join(format!("{ENGINE}-app-user.sql"));
    secret::write(&sql_file, &sql)?;
    let run = run_client(base, port, &sql_file, sandi_root_lama.as_deref());
    let _ = std::fs::remove_file(&sql_file);
    if let Err(err) = run {
        // Alasan penanda dibuang ikut dilaporkan: tanpa itu, pengguna hanya
        // melihat galat kedua dan tidak tahu kenapa langkah ini diulang.
        return Err(match alasan_penanda {
            Some(alasan) => Error::process(format!(
                "{err} (the marker was removed first because the saved user could not connect: {alasan})"
            )),
            None => err,
        });
    }

    let marker = marker_path(layout);
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    std::fs::write(&marker, "ok\n").map_err(|e| Error::io(&marker, e))?;
    hasil.ready = true;
    Ok(hasil)
}

/// Hasil memeriksa sambungan sebagai user aplikasi.
enum StatusKoneksi {
    /// User benar-benar bisa masuk.
    Terhubung,
    /// Koneksi ditolak: penanda tidak bisa dipercaya lagi.
    Ditolak(String),
    /// Tidak bisa diperiksa (klien tidak ada): penanda dibiarkan apa adanya.
    TidakBisaDiperiksa,
}

/// Membuktikan bahwa user aplikasi benar-benar bisa masuk.
///
/// Penanda `.larasan-app-user-ok` hanya mencatat bahwa langkah ini pernah
/// selesai. Datadir yang diganti, atau percobaan yang gagal di tengah, bisa
/// meninggalkan penanda tanpa user yang bisa dipakai. Karena itu penandanya
/// dibuktikan dengan koneksi, bukan dipercaya begitu saja.
fn periksa_koneksi(layout: &Layout, base: &Path, port: u16) -> StatusKoneksi {
    let Some(password) = secret::read(&password_path(layout)) else {
        return StatusKoneksi::Ditolak("the password file is missing".to_string());
    };
    let Some(client) = client_mysql(base) else {
        return StatusKoneksi::TidakBisaDiperiksa;
    };
    let mut command = Command::new(client);
    command
        .args(["--protocol=TCP", "-h", "127.0.0.1", "-P"])
        .arg(port.to_string())
        .args(["-u", USER, "-e", "SELECT 1"])
        // Kata sandi lewat environment, bukan argumen perintah.
        .env("MYSQL_PWD", &password);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(base);
    platform::hide_console(&mut command);
    match command.output() {
        Ok(output) if output.status.success() => StatusKoneksi::Terhubung,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            StatusKoneksi::Ditolak(if stderr.is_empty() { stdout } else { stderr })
        }
        // Klien tidak bisa dijalankan: bukan bukti apa pun, jadi penanda
        // dibiarkan dan galatnya muncul di langkah berikutnya.
        Err(_) => StatusKoneksi::TidakBisaDiperiksa,
    }
}

/// Klien MariaDB di folder komponen, kalau ada.
fn client_mysql(base: &Path) -> Option<PathBuf> {
    ["mariadb.exe", "mysql.exe"]
        .iter()
        .map(|name| base.join("bin").join(name))
        .find(|path| path.exists())
}

fn run_client(
    base: &Path,
    port: u16,
    sql_file: &Path,
    sandi_root_lama: Option<&str>,
) -> Result<()> {
    // Kata sandi root yang tersimpan mungkin belum berlaku (percobaan
    // sebelumnya gagal sebelum baris terakhir). Klien dicoba dengan kata
    // sandi itu, lalu tanpa kata sandi; SQL-nya idempoten, jadi percobaan
    // kedua tidak merusak apa pun.
    if let Some(password) = sandi_root_lama {
        match jalankan_mysql(base, port, sql_file, Some(password)) {
            Ok(()) => return Ok(()),
            Err(err) if pesan_sandi_ditolak(&err.to_string()) => {}
            Err(err) => return Err(err),
        }
    }
    jalankan_mysql(base, port, sql_file, None)
}

/// Menjalankan klien MariaDB dengan SQL dari berkas lewat stdin.
fn jalankan_mysql(base: &Path, port: u16, sql_file: &Path, sandi_root: Option<&str>) -> Result<()> {
    let client = client_mysql(base).ok_or_else(|| {
        Error::process(
            "the MariaDB client (mariadb.exe or mysql.exe) was not found, so the default database and user could not be created".to_string(),
        )
    })?;
    let mut command = Command::new(client);
    // SQL dikirim lewat stdin, bukan --execute: argumen perintah bisa dibaca
    // proses lain, dan isi berkas ini memuat kata sandi.
    let sql = std::fs::File::open(sql_file).map_err(|err| Error::io(sql_file, err))?;
    command
        .args(["--protocol=TCP", "-h", "127.0.0.1", "-P"])
        .arg(port.to_string())
        .args(["-u", "root"])
        .stdin(Stdio::from(sql))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(base);
    if let Some(password) = sandi_root {
        command.env("MYSQL_PWD", password);
    }
    platform::hide_console(&mut command);
    let output = command.output().map_err(|err| {
        Error::process(format!(
            "the mysql client could not be started, so the default database and user could not be created: {err}"
        ))
    })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        stderr.trim().to_string()
    };
    Err(Error::process(format!(
        "the default database and user for mysql could not be created (exit {}): {detail}",
        output.status
    )))
}

/// Apakah kegagalan klien MariaDB karena kata sandi root yang dipakai ditolak.
fn pesan_sandi_ditolak(pesan: &str) -> bool {
    let pesan = pesan.to_ascii_lowercase();
    pesan.contains("access denied") || pesan.contains("using password: yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_mysql_membuat_database_dan_user_untuk_dua_host() {
        let sql = mysql_sql("abc123", "root456");
        assert!(sql.contains("CREATE DATABASE IF NOT EXISTS `larasan`"));
        assert!(sql.contains("'larasan'@'localhost'"));
        assert!(sql.contains("'larasan'@'127.0.0.1'"));
        assert!(sql.contains("IDENTIFIED BY 'abc123'"));
        assert!(sql.contains("GRANT ALL PRIVILEGES ON `larasan`.*"));
        // Root tidak boleh tinggal tanpa kata sandi.
        assert!(sql.contains("ALTER USER 'root'@'localhost' IDENTIFIED BY 'root456'"));
        assert!(sql.contains("ALTER USER 'root'@'127.0.0.1' IDENTIFIED BY 'root456'"));
        // Perubahan kata sandi root harus paling akhir: klien mysql berhenti
        // di galat pertama, jadi perintah sebelumnya yang gagal tidak boleh
        // membuat kata sandi root berubah.
        let posisi_root = sql.find("'root'@'localhost'").expect("baris root");
        let posisi_user = sql.find("'larasan'@'localhost'").expect("baris user");
        assert!(
            posisi_root > posisi_user,
            "kata sandi root harus disetel setelah user aplikasi"
        );
    }

    #[test]
    fn penanda_dan_berkas_sandi_berarti_sudah_siap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        assert!(!access(&layout, 3306).ready);

        secret::write(&password_path(&layout), "abc\n").expect("sandi");
        let marker = marker_path(&layout);
        std::fs::create_dir_all(marker.parent().expect("folder")).expect("mkdir");
        std::fs::write(&marker, "ok\n").expect("penanda");

        let hasil = access(&layout, 3306);
        assert!(hasil.ready);
        assert_eq!(hasil.engine, "mysql");
        assert_eq!(hasil.database, "larasan");
        assert_eq!(hasil.user, "larasan");
        assert_eq!(hasil.host, "127.0.0.1");
        assert_eq!(hasil.port, 3306);
    }

    #[cfg(unix)]
    fn klien_tiruan(base: &Path, skrip: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(base.join("bin")).expect("bin");
        let client = base.join("bin").join("mariadb.exe");
        std::fs::write(&client, skrip).expect("tulis klien");
        std::fs::set_permissions(&client, std::fs::Permissions::from_mode(0o755))
            .expect("izin eksekusi");
        client
    }

    #[cfg(unix)]
    #[test]
    fn penanda_yang_tidak_cocok_dengan_koneksi_dicoba_ulang() {
        // Penanda ada, tetapi user larasan tidak bisa masuk: penanda itu tidak
        // boleh dipercaya, SQL harus dijalankan sekali lagi.
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        let client = klien_tiruan(
            &base,
            "#!/bin/sh\ncase \"$*\" in\n  *\"-u larasan\"*) echo \"ERROR 1045 (28000): Access denied for user 'larasan'@'localhost'\" >&2; exit 1;;\nesac\ncat >> \"$0.sql\"\n",
        );
        secret::write(&password_path(&layout), "abc\n").expect("sandi");
        let marker = marker_path(&layout);
        std::fs::create_dir_all(marker.parent().expect("folder")).expect("mkdir");
        std::fs::write(&marker, "ok\n").expect("penanda");

        let hasil = ensure(&layout, &base, 3306).expect("percobaan kedua harus berhasil");
        assert!(hasil.ready);
        assert!(
            marker.is_file(),
            "penanda harus ditulis lagi setelah berhasil"
        );
        let diterima = std::fs::read_to_string(client.with_extension("exe.sql"))
            .expect("SQL harus dijalankan ulang");
        assert!(
            diterima.contains("CREATE DATABASE IF NOT EXISTS `larasan`"),
            "SQL tidak dijalankan ulang: {diterima:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn penanda_yang_cocok_tidak_menjalankan_sql_lagi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        let client = klien_tiruan(
            &base,
            "#!/bin/sh\ncase \"$*\" in\n  *\"-u larasan\"*) exit 0;;\nesac\ncat >> \"$0.sql\"\n",
        );
        secret::write(&password_path(&layout), "abc\n").expect("sandi");
        let marker = marker_path(&layout);
        std::fs::create_dir_all(marker.parent().expect("folder")).expect("mkdir");
        std::fs::write(&marker, "ok\n").expect("penanda");

        let hasil = ensure(&layout, &base, 3306).expect("sudah siap");
        assert!(hasil.ready);
        assert!(
            !client.with_extension("exe.sql").exists(),
            "kalau koneksi berhasil, SQL tidak perlu dijalankan lagi"
        );
    }

    #[cfg(unix)]
    #[test]
    fn kata_sandi_root_mariadb_dibuat_dan_dipakai_di_sql() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        let client = klien_tiruan(&base, "#!/bin/sh\ncat >> \"$0.sql\"\n");

        ensure(&layout, &base, 3306).expect("harus berhasil");
        let root = secret::read(&mysql_root_password_path(&layout))
            .expect("kata sandi root harus tersimpan");
        assert_eq!(root.len(), 64, "kata sandi root harus 32 byte hex");
        let diterima = std::fs::read_to_string(client.with_extension("exe.sql")).expect("SQL");
        assert!(
            diterima.contains(&format!(
                "ALTER USER 'root'@'localhost' IDENTIFIED BY '{root}'"
            )),
            "kata sandi yang disimpan harus yang dipakai di SQL: {diterima:?}"
        );
        // Perintah backup memakai kata sandi yang sama lewat environment.
        let env = crate::backup::mysql_env(&layout);
        assert_eq!(
            env,
            vec![("MYSQL_PWD".to_string(), root)],
            "mysqldump dan restore harus memakai kata sandi root"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sql_mysql_sampai_ke_klien_lewat_stdin() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        std::fs::create_dir_all(base.join("bin")).expect("bin");
        // Klien tiruan: menyalin stdin ke berkas di sebelah dirinya sendiri.
        let client = base.join("bin").join("mariadb.exe");
        std::fs::write(&client, "#!/bin/sh\ncat > \"$0.sql\"\n").expect("tulis klien");
        std::fs::set_permissions(&client, std::fs::Permissions::from_mode(0o755))
            .expect("izin eksekusi");

        let hasil = ensure(&layout, &base, 3306).expect("harus berhasil");
        assert!(
            hasil.ready,
            "penanda hanya boleh ditulis kalau SQL terkirim"
        );

        let diterima = std::fs::read_to_string(client.with_extension("exe.sql"))
            .expect("klien harus menerima SQL lewat stdin");
        assert!(
            diterima.contains("CREATE DATABASE IF NOT EXISTS `larasan`"),
            "SQL yang diterima klien: {diterima:?}"
        );
        assert!(
            diterima.contains("'larasan'@'localhost'"),
            "SQL harus membuat user: {diterima:?}"
        );
    }

    #[test]
    fn klien_yang_gagal_dijalankan_tidak_menulis_penanda() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        std::fs::create_dir_all(base.join("bin")).expect("bin");
        // Nama klien dibuat sebagai folder: menjalankannya pasti gagal, dan
        // penanda tidak boleh ditulis (berlaku di Windows maupun Linux).
        std::fs::create_dir_all(base.join("bin").join("mariadb.exe")).expect("folder klien");

        let hasil = ensure(&layout, &base, 3306);
        assert!(
            hasil.is_err(),
            "klien yang gagal dijalankan harus jadi galat"
        );
        assert!(
            !marker_path(&layout).exists(),
            "penanda tidak boleh ditulis kalau klien gagal"
        );
    }

    #[test]
    fn tanpa_klien_galatnya_menyebut_penyebabnya() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let base = dir.path().join("komponen");
        std::fs::create_dir_all(base.join("bin")).expect("mkdir");

        let err = ensure(&layout, &base, 3306)
            .expect_err("tanpa klien harus gagal")
            .to_string();
        assert!(
            err.contains("mariadb.exe"),
            "pesan harus menyebut klien yang dicari: {err}"
        );
        assert!(
            !marker_path(&layout).exists(),
            "penanda tidak boleh ditulis kalau gagal"
        );
        assert!(
            !layout.tmp().join("mysql-app-user.sql").exists(),
            "berkas SQL sementara harus dihapus"
        );
    }
}
