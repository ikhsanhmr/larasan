//! Backup database dan pembersihan berkas lama.
//!
//! Data tidak pernah dihapus otomatis saat update atau ganti versi. Satu-
//! satunya penghapusan adalah rotasi backup sesuai jumlah yang disimpan
//! pengguna, dan itu hanya menyentuh file di folder backup.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;
use crate::state::Settings;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dest: PathBuf,
    pub database: String,
}

fn timestamp() -> String {
    // Waktu lokal dari std tidak tersedia tanpa crate tambahan; format nama
    // file memakai UNIX detik supaya urutan tetap benar dan tidak butuh
    // dependensi.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

pub fn backup_file(layout: &Layout, database: &str, engine: &str) -> PathBuf {
    layout
        .backups()
        .join(format!("{engine}-{database}-{}.sql", timestamp()))
}

pub fn mysql_dump(
    layout: &Layout,
    settings: &Settings,
    mysql_root: &Path,
    database: &str,
) -> BackupCommand {
    let program = mysql_root.join("bin").join(platform::exe_name("mysqldump"));
    let dest = backup_file(layout, database, "mysql");
    BackupCommand {
        program,
        args: vec![
            "--host=127.0.0.1".to_string(),
            format!("--port={}", settings.mysql_port),
            "--user=root".to_string(),
            "--single-transaction".to_string(),
            "--routines".to_string(),
            format!("--result-file={}", dest.to_string_lossy()),
            database.to_string(),
        ],
        dest,
        database: database.to_string(),
    }
}

pub fn pg_dump(
    layout: &Layout,
    settings: &Settings,
    postgres_root: &Path,
    database: &str,
) -> BackupCommand {
    let program = postgres_root
        .join("bin")
        .join(platform::exe_name("pg_dump"));
    let dest = backup_file(layout, database, "postgres");
    BackupCommand {
        program,
        args: vec![
            "--host=127.0.0.1".to_string(),
            format!("--port={}", settings.postgres_port),
            "--username=postgres".to_string(),
            "--format=custom".to_string(),
            format!("--file={}", dest.to_string_lossy()),
            database.to_string(),
        ],
        dest,
        database: database.to_string(),
    }
}

/// Menjalankan perintah dump dan memastikan hasilnya benar-benar berisi.
pub fn run(command: &BackupCommand) -> Result<PathBuf> {
    if !command.program.exists() {
        return Err(Error::process(format!(
            "program dump not found: {}",
            command.program.display()
        )));
    }
    if let Some(parent) = command.dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let mut process = Command::new(&command.program);
    process
        .args(&command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform::hide_console(&mut process);
    let output = process
        .output()
        .map_err(|e| Error::process(format!("could not run the dump: {e}")))?;
    if !output.status.success() {
        return Err(Error::process(format!(
            "dump of database {} failed ({}): {}",
            command.database,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let size = std::fs::metadata(&command.dest)
        .map_err(|e| Error::io(&command.dest, e))?
        .len();
    if size == 0 {
        return Err(Error::process(format!(
            "backup file {} is empty, treated as a failure",
            command.dest.display()
        )));
    }
    Ok(command.dest.clone())
}

/// Menyisakan `keep` backup terbaru, sisanya dihapus.
pub fn prune(dir: &Path, keep: usize) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Error::io(dir, err)),
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".sql") && !name.ends_with(".dump") && !name.ends_with(".backup") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        files.push((modified, path));
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut removed = Vec::new();
    for (_, path) in files.into_iter().skip(keep) {
        std::fs::remove_file(&path).map_err(|e| Error::io(&path, e))?;
        removed.push(path);
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_menyisakan_yang_terbaru() {
        let dir = tempfile::tempdir().expect("tempdir");
        for index in 0..5 {
            let path = dir.path().join(format!("db-{index}.sql"));
            std::fs::write(&path, "isi").expect("tulis");
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let removed = prune(dir.path(), 2).expect("prune");
        assert_eq!(removed.len(), 3);
        let left = std::fs::read_dir(dir.path()).expect("baca").count();
        assert_eq!(left, 2);
    }

    #[test]
    fn prune_mengabaikan_file_lain() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("catatan.txt"), "x").expect("tulis");
        let removed = prune(dir.path(), 0).expect("prune");
        assert!(removed.is_empty());
        assert!(dir.path().join("catatan.txt").exists());
    }

    #[test]
    fn dump_dengan_program_hilang_error_jelas() {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = BackupCommand {
            program: dir.path().join("missing.exe"),
            args: vec![],
            dest: dir.path().join("hasil.sql"),
            database: "uji".to_string(),
        };
        let result = run(&command);
        assert!(matches!(result, Err(Error::Process(_))));
    }

    #[cfg(unix)]
    #[test]
    fn run_memeriksa_hasil_tidak_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("hasil.sql");
        let command = BackupCommand {
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".to_string(),
                format!("printf 'CREATE TABLE x();' > {}", dest.display()),
            ],
            dest: dest.clone(),
            database: "uji".to_string(),
        };
        let path = run(&command).expect("jalan");
        assert!(path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn run_menolak_hasil_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("kosong.sql");
        let command = BackupCommand {
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), format!(": > {}", dest.display())],
            dest: dest.clone(),
            database: "uji".to_string(),
        };
        let result = run(&command);
        assert!(matches!(result, Err(Error::Process(_))));
    }

    fn path_dari_args(command: &BackupCommand) -> String {
        for arg in &command.args {
            if let Some(rest) = arg.strip_prefix("--result-file=") {
                return rest.to_string();
            }
            if let Some(rest) = arg.strip_prefix("--file=") {
                return rest.to_string();
            }
        }
        panic!("perintah dump tidak punya path keluaran");
    }

    #[test]
    fn dump_mysql_menulis_ke_berkas_part() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let command = mysql_dump(&layout, &Settings::default(), dir.path(), "blog");
        let out = path_dari_args(&command);
        assert!(out.ends_with(".part"), "dump harus ditulis ke berkas .part: {out}");
        assert_eq!(command.dest, layout.backups().join(command.dest.file_name().expect("nama")));
        assert!(command
            .dest
            .file_name()
            .expect("nama")
            .to_string_lossy()
            .ends_with(".sql"));
    }

    #[cfg(unix)]
    #[test]
    fn run_menolak_dump_terpotong_di_tengah() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut command = mysql_dump(&layout, &Settings::default(), dir.path(), "blog");
        let out = path_dari_args(&command);
        command.program = PathBuf::from("/bin/sh");
        command.args = vec![
            "-c".to_string(),
            format!("printf 'INSERT INTO t VALUES (1,2' > {out}"),
        ];

        let result = run(&command);
        assert!(
            matches!(result, Err(Error::Process(_))),
            "dump yang berhenti di tengah pernyataan harus ditolak"
        );
        assert!(!command.dest.exists(), "dump rusak tidak boleh memakai nama akhir");
        assert!(
            !PathBuf::from(format!("{}.part", command.dest.display())).exists(),
            "berkas .part harus dibersihkan"
        );
    }

    #[test]
    fn nama_berkas_backup_unik_dan_aman() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let pertama = backup_file(&layout, "blog", "mysql");
        let kedua = backup_file(&layout, "blog", "mysql");
        assert_ne!(
            pertama, kedua,
            "dua backup dalam detik yang sama tidak boleh saling menimpa"
        );

        let aneh = backup_file(&layout, "db*?|name", "mysql");
        let nama = aneh
            .file_name()
            .expect("nama")
            .to_string_lossy()
            .to_string();
        for karakter in ['*', '?', '|', '<', '>', ':', '"', '/', '\\'] {
            assert!(
                !nama.contains(karakter),
                "nama berkas masih memuat {karakter}: {nama}"
            );
        }
        assert!(nama.starts_with("mysql-"));
        assert!(nama.ends_with(".sql"));
    }

    fn berkas_backup(dir: &Path, nama: &str) {
        std::fs::write(dir.join(nama), "isi").expect("tulis");
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    #[test]
    fn prune_tidak_menghapus_berkas_pengguna() {
        let dir = tempfile::tempdir().expect("tempdir");
        for nama in ["catatan.sql", "manual.dump", "arsip.backup", "db-lama.sql"] {
            std::fs::write(dir.path().join(nama), "milik pengguna").expect("tulis");
        }
        for detik in 0..4 {
            berkas_backup(dir.path(), &format!("mysql-blog-17000000{detik:02}.sql"));
        }

        let removed = prune(dir.path(), 1).expect("prune");
        for nama in ["catatan.sql", "manual.dump", "arsip.backup", "db-lama.sql"] {
            assert!(
                dir.path().join(nama).exists(),
                "berkas pengguna {nama} tidak boleh dihapus"
            );
        }
        assert_eq!(removed.len(), 3);
        assert!(removed
            .iter()
            .all(|path| path.to_string_lossy().starts_with("mysql-blog-")));
    }

    #[test]
    fn prune_selalu_menyisakan_yang_terbaru() {
        let dir = tempfile::tempdir().expect("tempdir");
        for detik in 0..3 {
            berkas_backup(dir.path(), &format!("postgres-toko-17000000{detik:02}.sql"));
        }
        let terbaru = dir.path().join("postgres-toko-1700000002.sql");

        let removed = prune(dir.path(), 0).expect("prune");
        assert_eq!(removed.len(), 2);
        assert!(terbaru.exists(), "backup terbaru tidak boleh ikut terhapus");
    }
}
