//! Pembuatan user dan database awal untuk MariaDB dan PostgreSQL.
//!
//! Menyiapkan data directory saja tidak cukup: server menyala, tetapi pengguna
//! baru tidak punya database dan tidak punya user selain superuser, sehingga
//! aplikasi apa pun yang mau dipasang langsung gagal tersambung. Langkah ini
//! membuat satu database `larasan` dan satu user `larasan` dengan kata sandi
//! acak yang disimpan di `data/secrets`.
//!
//! Idempoten: setelah berhasil, penanda di folder data membuat langkah ini
//! tidak dijalankan lagi.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;
use crate::secret;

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

pub fn access(layout: &Layout, engine: &str, port: u16) -> Access {
    Access {
        engine: engine.to_string(),
        host: "127.0.0.1".to_string(),
        port,
        database: DATABASE.to_string(),
        user: USER.to_string(),
        password_path: password_path(layout, engine),
        ready: ready(layout, engine),
    }
}

fn password_path(layout: &Layout, engine: &str) -> PathBuf {
    layout.secrets().join(format!("{engine}-app-password.txt"))
}

fn marker_path(layout: &Layout, engine: &str) -> PathBuf {
    layout.data().join(engine).join(".larasan-app-user-ok")
}

fn ready(layout: &Layout, engine: &str) -> bool {
    marker_path(layout, engine).is_file() && password_path(layout, engine).is_file()
}

/// SQL untuk MariaDB. Kata sandi hanya berisi huruf hex, jadi tidak ada tanda
/// kutip yang perlu di-escape.
pub fn mysql_sql(password: &str) -> String {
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
    out
}

/// SQL untuk PostgreSQL. `\gexec` dipakai karena `CREATE DATABASE` tidak bisa
/// berada di dalam blok `DO`.
pub fn postgres_sql(password: &str) -> String {
    format!(
        "DO $$\n\
         BEGIN\n\
         \x20 IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{USER}') THEN\n\
         \x20   ALTER ROLE {USER} WITH LOGIN PASSWORD '{password}';\n\
         \x20 ELSE\n\
         \x20   CREATE ROLE {USER} WITH LOGIN PASSWORD '{password}';\n\
         \x20 END IF;\n\
         END\n\
         $$;\n\
         SELECT 'CREATE DATABASE {DATABASE} OWNER {USER}'\n\
         WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = '{DATABASE}')\\gexec\n"
    )
}

/// Membuat user dan database awal kalau belum pernah berhasil.
///
/// `base` adalah folder versi komponen yang aktif (berisi `bin/`). Server harus
/// sudah menyala: perintah klien dijalankan ke `127.0.0.1:<port>`.
pub fn ensure(layout: &Layout, engine: &str, base: &Path, port: u16) -> Result<Access> {
    let mut hasil = access(layout, engine, port);
    if hasil.ready {
        return Ok(hasil);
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

    let sql = match engine {
        "mysql" => mysql_sql(&password),
        "postgres" => postgres_sql(&password),
        other => {
            return Err(Error::config(format!(
                "no default database user for {other}"
            )))
        }
    };
    // Berkas SQL memuat kata sandi, jadi ditulis dengan izin ketat dan dihapus
    // setelah dipakai. Kata sandi tidak pernah masuk ke argumen perintah, yang
    // bisa dibaca proses lain di mesin yang sama.
    let sql_file = layout.tmp().join(format!("{engine}-app-user.sql"));
    secret::write(&sql_file, &sql)?;
    let run = run_client(layout, engine, base, port, &sql_file);
    let _ = std::fs::remove_file(&sql_file);
    run?;

    let marker = marker_path(layout, engine);
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    std::fs::write(&marker, "ok\n").map_err(|e| Error::io(&marker, e))?;
    hasil.ready = true;
    Ok(hasil)
}

fn run_client(
    layout: &Layout,
    engine: &str,
    base: &Path,
    port: u16,
    sql_file: &Path,
) -> Result<()> {
    let mut command = match engine {
        "mysql" => {
            let client = ["mariadb.exe", "mysql.exe"]
                .iter()
                .map(|name| base.join("bin").join(name))
                .find(|path| path.exists())
                .ok_or_else(|| {
                    Error::process(
                        "the MariaDB client (mariadb.exe or mysql.exe) was not found, so the default database and user could not be created".to_string(),
                    )
                })?;
            let mut command = Command::new(client);
            // SQL dikirim lewat stdin, bukan --execute: argumen perintah bisa
            // dibaca proses lain, dan isi berkas ini memuat kata sandi.
            let sql = std::fs::File::open(sql_file).map_err(|err| Error::io(sql_file, err))?;
            command
                .args(["--protocol=TCP", "-h", "127.0.0.1", "-P"])
                .arg(port.to_string())
                .args(["-u", "root"])
                .stdin(Stdio::from(sql));
            command
        }
        _ => {
            let client = base.join("bin").join("psql.exe");
            if !client.exists() {
                return Err(Error::process(
                    "the PostgreSQL client (psql.exe) was not found, so the default database and user could not be created".to_string(),
                ));
            }
            let superuser = secret::read(&layout.secrets().join("postgres-password.txt"))
                .ok_or_else(|| {
                    Error::config(
                        "the PostgreSQL superuser password is missing, so the default database and user could not be created".to_string(),
                    )
                })?;
            let mut command = Command::new(client);
            command
                .args(["-h", "127.0.0.1", "-p"])
                .arg(port.to_string())
                .args(["-U", "postgres", "-d", "postgres"])
                .args(["-v", "ON_ERROR_STOP=1", "-q", "-f"])
                .arg(sql_file)
                .stdin(Stdio::null())
                // Kata sandi lewat environment, bukan argumen perintah.
                .env("PGPASSWORD", superuser);
            command
        }
    };
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(base);
    platform::hide_console(&mut command);
    let output = command.output().map_err(|err| {
        Error::process(format!(
            "the {engine} client could not be started, so the default database and user could not be created: {err}"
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
        "the default database and user for {engine} could not be created (exit {}): {detail}",
        output.status
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_mysql_membuat_database_dan_user_untuk_dua_host() {
        let sql = mysql_sql("abc123");
        assert!(sql.contains("CREATE DATABASE IF NOT EXISTS `larasan`"));
        assert!(sql.contains("'larasan'@'localhost'"));
        assert!(sql.contains("'larasan'@'127.0.0.1'"));
        assert!(sql.contains("IDENTIFIED BY 'abc123'"));
        assert!(sql.contains("GRANT ALL PRIVILEGES ON `larasan`.*"));
    }

    #[test]
    fn sql_postgres_memakai_gexec_untuk_database() {
        let sql = postgres_sql("abc123");
        assert!(sql.contains("CREATE ROLE larasan WITH LOGIN PASSWORD 'abc123'"));
        assert!(sql.contains("ALTER ROLE larasan WITH LOGIN PASSWORD 'abc123'"));
        assert!(sql.contains("CREATE DATABASE larasan OWNER larasan"));
        assert!(sql.contains("\\gexec"), "CREATE DATABASE butuh \\gexec");
    }

    #[test]
    fn penanda_dan_berkas_sandi_berarti_sudah_siap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let engine = "mysql";
        assert!(!access(&layout, engine, 3306).ready);

        secret::write(&password_path(&layout, engine), "abc\n").expect("sandi");
        let marker = marker_path(&layout, engine);
        std::fs::create_dir_all(marker.parent().expect("folder")).expect("mkdir");
        std::fs::write(&marker, "ok\n").expect("penanda");

        let hasil = access(&layout, engine, 3306);
        assert!(hasil.ready);
        assert_eq!(hasil.database, "larasan");
        assert_eq!(hasil.user, "larasan");
        assert_eq!(hasil.host, "127.0.0.1");
        assert_eq!(hasil.port, 3306);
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

        let hasil = ensure(&layout, "mysql", &base, 3306).expect("harus berhasil");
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

        let hasil = ensure(&layout, "mysql", &base, 3306);
        assert!(
            hasil.is_err(),
            "klien yang gagal dijalankan harus jadi galat"
        );
        assert!(
            !marker_path(&layout, "mysql").exists(),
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

        let err = ensure(&layout, "mysql", &base, 3306)
            .expect_err("tanpa klien harus gagal")
            .to_string();
        assert!(
            err.contains("mariadb.exe"),
            "pesan harus menyebut klien yang dicari: {err}"
        );
        assert!(
            !marker_path(&layout, "mysql").exists(),
            "penanda tidak boleh ditulis kalau gagal"
        );
        assert!(
            !layout.tmp().join("mysql-app-user.sql").exists(),
            "berkas SQL sementara harus dihapus"
        );
    }
}
