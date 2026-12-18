//! Quick App: membuat proyek baru di folder `www`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::vhost::validate_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuickAppKind {
    /// Proyek kosong dengan index.php. Tidak butuh internet.
    Blank,
    /// Laravel lewat Composer. Butuh Composer dan koneksi internet.
    Laravel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuickAppPlan {
    pub name: String,
    pub dir: PathBuf,
    pub files: Vec<(PathBuf, String)>,
    pub commands: Vec<Vec<String>>,
    pub download: Option<String>,
    pub notes: Vec<String>,
}

impl QuickAppKind {
    /// Memetakan nama jenis dari UI ke jenis yang dikenal. Nama yang tidak
    /// dikenal ditolak, supaya jenis yang sudah dihapus (mis. "wordpress")
    /// tidak diam-diam dianggap proyek kosong.
    pub fn from_id(id: &str) -> Result<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "blank" => Ok(QuickAppKind::Blank),
            "laravel" => Ok(QuickAppKind::Laravel),
            other => Err(Error::config(format!("unknown application type: {other}"))),
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            QuickAppKind::Blank => "blank",
            QuickAppKind::Laravel => "laravel",
        }
    }
}

const BLANK_INDEX: &str = "<?php\n// Proyek baru dari Larasan\ndeclare(strict_types=1);\n\n$judul = 'Proyek baru siap';\n?>\n<!doctype html>\n<html lang=\"id\">\n<head>\n  <meta charset=\"utf-8\">\n  <title><?= htmlspecialchars($judul) ?></title>\n</head>\n<body>\n  <h1><?= htmlspecialchars($judul) ?></h1>\n  <p>Ubah berkas ini di folder proyek. PHP versi <?= PHP_VERSION ?>.</p>\n</body>\n</html>\n";

pub fn plan(
    kind: QuickAppKind,
    name: &str,
    www: &Path,
    php_exe: &Path,
    composer_phar: &Path,
) -> Result<QuickAppPlan> {
    let name = validate_name(name)?;
    let dir = www.join(&name);
    if dir.exists() {
        return Err(Error::config(format!(
            "folder {} already exists, choose another name",
            dir.display()
        )));
    }

    let mut files = Vec::new();
    let mut commands = Vec::new();
    let mut notes = Vec::new();
    let download = None;

    match kind {
        QuickAppKind::Blank => {
            files.push((dir.join("index.php"), BLANK_INDEX.to_string()));
            notes.push("The blank project is created without an internet connection.".to_string());
        }
        QuickAppKind::Laravel => {
            commands.push(vec![
                php_exe.to_string_lossy().to_string(),
                composer_phar.to_string_lossy().to_string(),
                "create-project".to_string(),
                "laravel/laravel".to_string(),
                dir.to_string_lossy().to_string(),
            ]);
            notes.push(
                "Laravel is downloaded through Composer, so it needs an internet connection."
                    .to_string(),
            );
        }
    }

    Ok(QuickAppPlan {
        name,
        dir,
        files,
        commands,
        download,
        notes,
    })
}

/// Menulis berkas proyek. Perintah eksternal (Composer) dijalankan pemanggil.
pub fn scaffold(plan: &QuickAppPlan) -> Result<()> {
    std::fs::create_dir_all(&plan.dir).map_err(|e| Error::io(&plan.dir, e))?;
    for (path, content) in &plan.files {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        std::fs::write(path, content).map_err(|e| Error::io(path, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proyek_kosong_tanpa_internet() {
        let dir = tempfile::tempdir().expect("tempdir");
        // nama dengan spasi ditolak karena dipakai sebagai nama host
        let dengan_spasi = plan(
            QuickAppKind::Blank,
            "Toko Baru",
            dir.path(),
            Path::new("php.exe"),
            Path::new("composer.phar"),
        );
        assert!(dengan_spasi.is_err());

        let plan = plan(
            QuickAppKind::Blank,
            "toko-baru",
            dir.path(),
            Path::new("php.exe"),
            Path::new("composer.phar"),
        )
        .expect("plan");
        scaffold(&plan).expect("scaffold");
        assert!(plan.dir.join("index.php").exists());
        assert!(plan.commands.is_empty());
    }

    #[test]
    fn folder_yang_sudah_ada_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("blog")).expect("mkdir");
        let result = plan(
            QuickAppKind::Blank,
            "blog",
            dir.path(),
            Path::new("php.exe"),
            Path::new("composer.phar"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn laravel_memakai_composer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = plan(
            QuickAppKind::Laravel,
            "app-baru",
            dir.path(),
            Path::new("php.exe"),
            Path::new("composer.phar"),
        )
        .expect("plan");
        assert_eq!(plan.commands.len(), 1);
        assert!(plan.commands[0].contains(&"create-project".to_string()));
        assert!(plan.commands[0].contains(&"laravel/laravel".to_string()));
    }

    #[test]
    fn jenis_quick_app_yang_tidak_dikenal_ditolak() {
        assert_eq!(
            QuickAppKind::from_id("blank").expect("blank"),
            QuickAppKind::Blank
        );
        assert_eq!(
            QuickAppKind::from_id("Laravel").expect("laravel"),
            QuickAppKind::Laravel
        );
        // WordPress sudah dihapus dari aplikasi; namanya tidak boleh diterima.
        assert!(QuickAppKind::from_id("wordpress").is_err());
        assert!(QuickAppKind::from_id("drupal").is_err());
        assert!(QuickAppKind::from_id("").is_err());
    }
}
