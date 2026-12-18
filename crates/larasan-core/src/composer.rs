//! Menjalankan Composer untuk satu situs.
//!
//! Hanya atas perintah: tidak ada jalur yang menjalankan Composer sendiri,
//! karena `composer install` menulis ke folder situs dan mengunduh paket.
//!
//! Keluaran Composer ditulis apa adanya ke `logs/<situs>.log`. Pesan galat
//! Composer panjang dan spesifik (paket yang bentrok, versi PHP yang tidak
//! cocok, ekstensi yang hilang); meringkasnya justru menghilangkan penyebabnya.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;

/// Perintah Composer yang bisa dijalankan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aksi {
    Install,
    Update,
}

impl Aksi {
    pub fn dari_teks(teks: &str) -> Result<Self> {
        match teks.trim().to_ascii_lowercase().as_str() {
            "install" => Ok(Aksi::Install),
            "update" => Ok(Aksi::Update),
            lain => Err(Error::config(format!(
                "{lain} is not a Composer action; use install or update"
            ))),
        }
    }

    fn nama(self) -> &'static str {
        match self {
            Aksi::Install => "install",
            Aksi::Update => "update",
        }
    }
}

/// Hasil satu kali menjalankan Composer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComposerReport {
    pub site: String,
    pub action: String,
    pub success: bool,
    /// Kode keluar proses, kalau ada.
    pub exit_code: Option<i32>,
    /// Berkas log yang menerima seluruh keluaran.
    pub log_path: String,
}

/// Perintah yang akan dijalankan: php.exe dari versi PHP aktif, dengan
/// composer.phar dan aksinya.
///
/// Menolak lebih dulu dengan pesan yang jelas kalau Composer belum terpasang
/// atau situsnya tidak punya composer.json; menjalankan php tanpa keduanya
/// hanya menghasilkan keluaran mentah yang membingungkan.
pub fn perintah(layout: &Layout, situs: &Path, aksi: Aksi) -> Result<(PathBuf, Vec<String>)> {
    let composer = crate::version::installed_versions(layout, "composer")
        .unwrap_or_default()
        .pop()
        .map(|versi| {
            layout
                .component_version_dir("composer", &versi)
                .join("composer.phar")
        })
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            Error::config("Composer is not installed. Install it from Quick Add first.".to_string())
        })?;
    if !situs.join("composer.json").is_file() {
        return Err(Error::config(format!(
            "{} has no composer.json, so there is nothing to {}",
            situs.display(),
            aksi.nama()
        )));
    }
    let php = layout
        .component_dir("php")
        .join(php_aktif(layout)?)
        .join("php.exe");
    let php = if php.is_file() {
        php
    } else {
        return Err(Error::config(
            "PHP is not installed, so Composer cannot run. Install PHP first.".to_string(),
        ));
    };
    Ok((
        php,
        vec![
            composer.to_string_lossy().to_string(),
            aksi.nama().to_string(),
            "--no-interaction".to_string(),
        ],
    ))
}

fn php_aktif(layout: &Layout) -> Result<String> {
    crate::version::installed_versions(layout, "php")?
        .pop()
        .ok_or_else(|| Error::config("PHP is not installed, so Composer cannot run.".to_string()))
}

/// Menjalankan Composer untuk satu situs dan menulis seluruh keluarannya ke
/// `logs/<situs>.log`.
pub fn jalankan(layout: &Layout, situs: &str, root: &Path, aksi: Aksi) -> Result<ComposerReport> {
    let (program, args) = perintah(layout, root, aksi)?;
    let log_path = layout.logs().join(format!("{situs}.log"));
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let keluaran = std::process::Command::new(&program)
        .args(&args)
        .current_dir(root)
        .output()
        .map_err(|err| Error::process(format!("Composer could not be started: {err}")))?;

    // Seluruh keluaran, apa adanya: pesan Composer menyebut paket dan versi
    // yang bentrok, dan ringkasan akan menghilangkan justru bagian itu.
    let mut isi = Vec::new();
    isi.extend_from_slice(&keluaran.stdout);
    isi.extend_from_slice(&keluaran.stderr);
    {
        use std::io::Write;
        if let Ok(mut berkas) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(
                berkas,
                "=== composer {} ({}) ===",
                aksi.nama(),
                if keluaran.status.success() {
                    "ok"
                } else {
                    "failed"
                }
            );
            let _ = berkas.write_all(&isi);
            if !isi.ends_with(b"\n") {
                let _ = writeln!(berkas);
            }
        }
    }

    let report = ComposerReport {
        site: situs.to_string(),
        action: aksi.nama().to_string(),
        success: keluaran.status.success(),
        exit_code: keluaran.status.code(),
        log_path: log_path.to_string_lossy().to_string(),
    };
    if report.success {
        Ok(report)
    } else {
        Err(Error::process(format!(
            "composer {} failed (exit {}). The full output is in {}",
            aksi.nama(),
            report
                .exit_code
                .map(|kode| kode.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            report.log_path
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tempdir_aman;

    fn siapkan(dir: &Path) -> Layout {
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        layout
    }

    fn pasang_php(layout: &Layout) -> PathBuf {
        let dir = layout.component_dir("php").join("8.3.14");
        std::fs::create_dir_all(&dir).expect("php");
        let exe = dir.join("php.exe");
        std::fs::write(&exe, "").expect("exe");
        exe
    }

    fn pasang_composer(layout: &Layout) -> PathBuf {
        let dir = layout.component_dir("composer").join("2.7.0");
        std::fs::create_dir_all(&dir).expect("composer");
        let phar = dir.join("composer.phar");
        std::fs::write(&phar, "").expect("phar");
        phar
    }

    #[test]
    fn aksi_dikenali_dari_teks() {
        assert_eq!(Aksi::dari_teks("install").expect("install"), Aksi::Install);
        assert_eq!(Aksi::dari_teks(" UPDATE ").expect("update"), Aksi::Update);
        let pesan = Aksi::dari_teks("hapus")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("install or update"), "{pesan}");
    }

    #[test]
    fn composer_belum_terpasang_ditolak_dengan_jelas() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");
        let pesan = perintah(&layout, &situs, Aksi::Install)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("Composer is not installed"), "{pesan}");
    }

    #[test]
    fn tanpa_composer_json_tidak_ada_yang_dijalankan() {
        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        pasang_php(&layout);
        pasang_composer(&layout);
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        let pesan = perintah(&layout, &situs, Aksi::Install)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("no composer.json"), "{pesan}");
        assert!(
            pesan.contains("install"),
            "pesan harus menyebut aksinya: {pesan}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn keluaran_composer_masuk_log_apa_adanya() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        // php tiruan: menulis galat Composer yang khas lalu keluar 1.
        std::fs::write(
            &php,
            "#!/bin/sh\necho 'Your requirements could not be resolved to an installable set of packages.'\necho '  - Root composer.json requires php ^8.4 but your php version (8.3.14) does not satisfy that requirement.' >&2\nexit 1\n",
        )
        .expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");

        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");

        let pesan = jalankan(&layout, "blog", &situs, Aksi::Install)
            .expect_err("harus dilaporkan gagal")
            .to_string();
        assert!(pesan.contains("exit 1"), "{pesan}");
        let log = std::fs::read_to_string(layout.logs().join("blog.log")).expect("log");
        assert!(
            log.contains("could not be resolved"),
            "keluaran Composer harus utuh di log: {log}"
        );
        assert!(
            log.contains("does not satisfy that requirement"),
            "stderr juga harus masuk log: {log}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn composer_yang_berhasil_mengembalikan_laporan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir_aman();
        let layout = siapkan(dir.path());
        let php = pasang_php(&layout);
        pasang_composer(&layout);
        std::fs::write(
            &php,
            "#!/bin/sh\necho 'Nothing to install, update or remove'\nexit 0\n",
        )
        .expect("skrip");
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).expect("izin");
        let situs = dir.path().join("www").join("blog");
        std::fs::create_dir_all(&situs).expect("situs");
        std::fs::write(situs.join("composer.json"), "{}").expect("json");

        let report = jalankan(&layout, "blog", &situs, Aksi::Update).expect("berhasil");
        assert!(report.success);
        assert_eq!(report.action, "update");
        assert_eq!(report.exit_code, Some(0));
        let log = std::fs::read_to_string(layout.logs().join("blog.log")).expect("log");
        assert!(log.contains("Nothing to install"), "{log}");
    }
}
