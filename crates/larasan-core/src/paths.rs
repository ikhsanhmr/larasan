//! Tata letak folder portable.
//!
//! Semua yang dibutuhkan Larasan berada di dalam satu folder (root). Path
//! selalu dibentuk dari root, tidak pernah dari path absolut sistem, supaya
//! folder bisa dipindah atau disalin ke USB dan tetap jalan.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};

pub const ROOT_ENV: &str = "LARASAN_ROOT";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Menulis berkas lewat berkas sementara di folder yang sama, lalu rename.
/// Kalau penulisan gagal, berkas lama tidak tersentuh dan berkas sementara
/// dibersihkan. Galat selalu menunjuk path tujuan, bukan path sementara, supaya
/// pesan ke pengguna menyebut berkas yang mereka kenal.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::config(format!("{} has no parent folder", path.display())))?;
    let name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    // N-23: nama sementara bisa bentrok dengan sisa proses yang dibunuh
    // sebelum rename, terutama karena PID bisa dipakai ulang. Coba beberapa
    // nama, dan laporkan galat atas nama berkas sementara yang benar-benar
    // bentrok, bukan nama tujuan.
    let mut berkas = None;
    let mut last_error = None;
    for _ in 0..3 {
        let urut = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut nama = name.clone();
        nama.push(format!(".larasan-{}-{urut}.tmp", std::process::id()));
        let calon = dir.join(nama);
        // create_new, bukan create: symlink yang ditanam di nama berkas
        // sementara tidak boleh diikuti dan ditulisi.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&calon)
        {
            Ok(file) => {
                berkas = Some((file, calon));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                // Sisa berkas sementara milik kita sendiri: buang lalu coba
                // nama berikutnya.
                let _ = std::fs::remove_file(&calon);
                last_error = Some(Error::io(&calon, err));
            }
            Err(err) => {
                last_error = Some(Error::io(&calon, err));
                break;
            }
        }
    }
    let Some((file, temp)) = berkas else {
        return Err(last_error.unwrap_or_else(|| {
            Error::config(format!(
                "could not create a temporary file next to {}",
                path.display()
            ))
        }));
    };

    let hasil = (|| -> Result<()> {
        let mut file = file;
        file.write_all(contents).map_err(|e| Error::io(path, e))?;
        file.sync_all().map_err(|e| Error::io(path, e))?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| Error::io(path, e))
    })();
    if hasil.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    hasil
}

/// Menentukan root folder aplikasi dari nilai `LARASAN_ROOT`. Root relatif
/// tidak dipakai apa adanya: kalau dibiarkan, `data` dan `www` mengikuti folder
/// kerja proses dan Apache menerima DocumentRoot relatif. Root relatif
/// diabsolutkan terhadap folder executable.
pub fn resolve_root(value: Option<PathBuf>, exe_dir: Option<&Path>) -> Result<PathBuf> {
    let Some(path) = value else {
        let dir =
            exe_dir.ok_or_else(|| Error::config("could not determine the application folder"))?;
        return Ok(dir.to_path_buf());
    };
    if path.as_os_str().is_empty() {
        return Err(Error::config("LARASAN_ROOT is empty"));
    }
    let absolut = if path.is_absolute() {
        path
    } else {
        let dir = exe_dir.ok_or_else(|| {
            Error::config(format!(
                "LARASAN_ROOT must be an absolute path; got '{}'",
                path.display()
            ))
        })?;
        dir.join(path)
    };
    let mut bersih = PathBuf::new();
    for komponen in absolut.components() {
        match komponen {
            std::path::Component::CurDir => {}
            other => bersih.push(other.as_os_str()),
        }
    }
    if !bersih.is_absolute() {
        return Err(Error::config(format!(
            "LARASAN_ROOT must be an absolute path; got '{}'",
            bersih.display()
        )));
    }
    Ok(bersih)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Root folder aplikasi: `LARASAN_ROOT` kalau diset (dipakai tes dan
    /// pemakaian portabel), kalau tidak folder tempat larasan.exe berada.
    pub fn discover() -> Result<Self> {
        let value = std::env::var_os(ROOT_ENV).map(PathBuf::from);
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        let root = resolve_root(value, exe_dir)?;
        Ok(Self::new(root))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn www(&self) -> PathBuf {
        self.root.join("www")
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn etc(&self) -> PathBuf {
        self.root.join("etc")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub fn backups(&self) -> PathBuf {
        self.data().join("backups")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.data().join("run")
    }

    pub fn secrets(&self) -> PathBuf {
        self.data().join("secrets")
    }

    /// Berkas kunci satu instance.
    pub fn lock_file(&self) -> PathBuf {
        self.data().join("larasan.lock")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data().join("state.json")
    }

    pub fn vhost_dir(&self) -> PathBuf {
        self.etc().join("vhosts")
    }

    pub fn cert_dir(&self) -> PathBuf {
        self.etc().join("certs")
    }

    pub fn component_dir(&self, id: &str) -> PathBuf {
        self.bin().join(id)
    }

    pub fn component_version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.component_dir(id).join(version)
    }

    /// Membuat semua folder dasar. Aman dipanggil berulang.
    pub fn ensure(&self) -> Result<()> {
        let dirs = [
            self.bin(),
            self.www(),
            self.data(),
            self.etc(),
            self.logs(),
            self.tmp(),
            self.backups(),
            self.run_dir(),
            self.secrets(),
            self.vhost_dir(),
            self.cert_dir(),
        ];
        for dir in dirs {
            std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        }
        Ok(())
    }

    /// Path relatif terhadap root, untuk ditampilkan di UI dan di config.
    pub fn relative(&self, path: &Path) -> Option<PathBuf> {
        path.strip_prefix(&self.root).ok().map(Path::to_path_buf)
    }

    /// Path dengan pemisah `/`, karena Apache dan Nginx di Windows menerima
    /// forward slash dan ini menghindari escaping backslash di config.
    pub fn config_path(&self, path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn susunan_folder_mengikuti_root() {
        let layout = Layout::new("/srv/larasan");
        assert_eq!(layout.bin(), PathBuf::from("/srv/larasan/bin"));
        assert_eq!(
            layout.state_file(),
            PathBuf::from("/srv/larasan/data/state.json")
        );
        assert_eq!(
            layout.component_version_dir("php", "8.3.14"),
            PathBuf::from("/srv/larasan/bin/php/8.3.14")
        );
    }

    #[test]
    fn ensure_membuat_semua_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        assert!(layout.www().is_dir());
        assert!(layout.logs().is_dir());
        assert!(layout.vhost_dir().is_dir());
        assert!(layout.cert_dir().is_dir());
    }

    #[test]
    fn relative_hanya_untuk_path_di_dalam_root() {
        let layout = Layout::new("/srv/larasan");
        assert_eq!(
            layout.relative(Path::new("/srv/larasan/www/blog")),
            Some(PathBuf::from("www/blog"))
        );
        assert_eq!(layout.relative(Path::new("/opt/lain")), None);
    }

    #[test]
    fn config_path_memakai_forward_slash() {
        let layout = Layout::new("/srv/larasan");
        let rendered = layout.config_path(&PathBuf::from(r"C:\larasan\www\blog"));
        assert_eq!(rendered, "C:/larasan/www/blog");
    }

    #[test]
    fn root_relatif_diabsolutkan_terhadap_folder_exe() {
        // Satu-satunya tes yang menyentuh variabel lingkungan ini.
        std::env::set_var(ROOT_ENV, "data");
        let hasil = Layout::discover();
        std::env::remove_var(ROOT_ENV);

        let layout = hasil.expect("discover");
        let exe = std::env::current_exe().expect("exe");
        let folder = exe.parent().expect("folder exe");
        assert!(
            layout.root().is_absolute(),
            "root relatif harus diabsolutkan, bukan dipakai apa adanya: {:?}",
            layout.root()
        );
        assert!(
            crate::testutil::sama_path(layout.root(), &folder.join("data")),
            "root {:?} harus menunjuk {:?}",
            layout.root(),
            folder.join("data")
        );
    }
}
