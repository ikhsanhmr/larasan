//! Tata letak folder portable.
//!
//! Semua yang dibutuhkan Larasan berada di dalam satu folder (root). Path
//! selalu dibentuk dari root, tidak pernah dari path absolut sistem, supaya
//! folder bisa dipindah atau disalin ke USB dan tetap jalan.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

pub const ROOT_ENV: &str = "LARASAN_ROOT";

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
        if let Some(value) = std::env::var_os(ROOT_ENV) {
            let path = PathBuf::from(value);
            if path.as_os_str().is_empty() {
                return Err(Error::config("LARASAN_ROOT is empty"));
            }
            return Ok(Self::new(path));
        }
        let exe = std::env::current_exe().map_err(|e| Error::io("<exe>", e))?;
        let dir = exe
            .parent()
            .ok_or_else(|| Error::config("could not determine the application folder"))?;
        Ok(Self::new(dir.to_path_buf()))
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
        assert_eq!(layout.root(), folder.join("data"));
    }
}
