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

/// Memindahkan folder ke lokasi baru. `rename` dipakai lebih dulu karena
/// cepat dan atomik; kalau gagal karena beda volume, isinya disalin lalu
/// sumbernya dihapus. Salinan ganda tanpa pemberitahuan tidak boleh terjadi:
/// kegagalan apa pun dikembalikan sebagai galat.
fn pindahkan_folder(lama: &Path, baru: &Path) -> std::io::Result<()> {
    if let Some(parent) = baru.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(lama, baru) {
        Ok(()) => Ok(()),
        Err(_) => {
            // P2-1 audit: salinan dibuat di folder saudara sementara
            // (`<tujuan>.migrasi`) lalu di-rename ke tempat akhir hanya setelah
            // lengkap. Kegagalan di tengah tidak boleh meninggalkan folder
            // tujuan setengah isi yang kemudian dipakai aplikasi.
            let sementara = {
                let mut nama = baru.as_os_str().to_os_string();
                nama.push(".migrasi");
                PathBuf::from(nama)
            };
            if sementara.exists() {
                std::fs::remove_dir_all(&sementara)?;
            }
            if let Err(err) = salin_folder(lama, &sementara) {
                let _ = std::fs::remove_dir_all(&sementara);
                return Err(err);
            }
            if let Err(err) = std::fs::rename(&sementara, baru) {
                let _ = std::fs::remove_dir_all(&sementara);
                return Err(err);
            }
            std::fs::remove_dir_all(lama)
        }
    }
}

/// Membatasi izin folder hasil migrasi. `secrets` dan kunci privat sertifikat
/// hanya boleh dibaca pengguna sendiri; kegagalan dilaporkan, bukan diabaikan.
fn kunci_izin(folder: &Path, label: &str, catatan: &mut Vec<String>) {
    if label != "settings and data" && label != "site certificates" {
        return;
    }
    let rahasia = folder.join("secrets");
    let sasaran: Vec<PathBuf> = if label == "settings and data" {
        let mut daftar = vec![rahasia.clone()];
        if let Ok(isi) = std::fs::read_dir(&rahasia) {
            daftar.extend(isi.flatten().map(|item| item.path()));
        }
        daftar
    } else {
        // Sertifikat: hanya kunci privat yang dibatasi (berakhiran -key.pem),
        // sertifikat publiknya boleh dibaca siapa pun.
        let mut daftar = Vec::new();
        if let Ok(isi) = std::fs::read_dir(folder) {
            daftar.extend(isi.flatten().map(|item| item.path()).filter(|path| {
                path.file_name()
                    .map(|nama| nama.to_string_lossy().ends_with("-key.pem"))
                    .unwrap_or(false)
            }));
        }
        daftar
    };
    for path in sasaran {
        // Path yang tidak ada bukan kegagalan: folder `secrets` memang baru
        // dibuat saat rahasia pertama ditulis.
        if !path.exists() {
            continue;
        }
        if let Err(err) = crate::secret::restrict_acl(&path) {
            catatan.push(format!(
                "the permissions of {} could not be restricted ({err}); check that only your user can read it",
                path.display()
            ));
        }
    }
}

/// Nama isi sebuah folder (maksimal delapan), untuk menyebut apa yang
/// tertinggal saat pemindahan gagal.
fn daftar_isi(folder: &Path) -> Vec<String> {
    let Ok(isi) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut nama: Vec<String> = isi
        .flatten()
        .map(|item| item.file_name().to_string_lossy().to_string())
        .collect();
    nama.sort();
    nama.truncate(8);
    nama
}

fn salin_folder(lama: &Path, baru: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(baru)?;
    for item in std::fs::read_dir(lama)? {
        let item = item?;
        let tujuan = baru.join(item.file_name());
        if item.file_type()?.is_dir() {
            salin_folder(&item.path(), &tujuan)?;
        } else {
            std::fs::copy(item.path(), &tujuan)?;
        }
    }
    Ok(())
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

/// Folder data dan proyek pengguna di luar folder pemasangan.
///
/// Windows: data di `%APPDATA%\Larasan`, proyek di
/// `%USERPROFILE%\Documents\Larasan\www` supaya terlihat di Explorer dan
/// ikut tercadang. Sistem lain memakai XDG/HOME untuk tes di Linux.
fn lokasi_pengguna() -> (PathBuf, PathBuf) {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let profil = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| appdata.clone());
        (
            appdata.join("Larasan"),
            profil.join("Documents").join("Larasan").join("www"),
        )
    }
    #[cfg(not(windows))]
    {
        let dasar = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(std::env::temp_dir);
        let dokumen = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Documents"))
            .unwrap_or_else(std::env::temp_dir);
        (dasar.join("larasan"), dokumen.join("Larasan").join("www"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
    /// Folder data pengguna di luar folder pemasangan (`%APPDATA%\Larasan`).
    /// `None` berarti mode portabel: semuanya di dalam root.
    home: Option<PathBuf>,
    /// Folder proyek pengguna di luar folder pemasangan
    /// (`Documents\Larasan\www`). `None` berarti mode portabel.
    projects: Option<PathBuf>,
}

impl Layout {
    /// Mode portabel: seluruh isi di dalam satu folder. Dipakai tes dan
    /// pemakaian dari USB.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            home: None,
            projects: None,
        }
    }

    /// Mode terpasang: data dan proyek di luar folder pemasangan, karena
    /// uninstaller menghapus folder pemasangan.
    pub fn with_home(
        root: impl Into<PathBuf>,
        home: impl Into<PathBuf>,
        projects: impl Into<PathBuf>,
    ) -> Self {
        Self {
            root: root.into(),
            home: Some(home.into()),
            projects: Some(projects.into()),
        }
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub fn projects(&self) -> Option<&Path> {
        self.projects.as_deref()
    }

    /// Root folder aplikasi: `LARASAN_ROOT` kalau diset (dipakai tes dan
    /// pemakaian portabel), kalau tidak folder tempat larasan.exe berada.
    pub fn discover() -> Result<Self> {
        let value = std::env::var_os(ROOT_ENV).map(PathBuf::from);
        let portabel = value.is_some();
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        let root = resolve_root(value, exe_dir)?;
        if portabel {
            // LARASAN_ROOT berarti pengguna memilih mode portabel: semua di
            // dalam satu folder, termasuk data dan proyek.
            return Ok(Self::new(root));
        }
        let (home, projects) = lokasi_pengguna();
        Ok(Self::with_home(root, home, projects))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn www(&self) -> PathBuf {
        match &self.projects {
            Some(projects) => projects.clone(),
            None => self.root.join("www"),
        }
    }

    pub fn data(&self) -> PathBuf {
        match &self.home {
            Some(home) => home.join("data"),
            None => self.root.join("data"),
        }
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
        match &self.home {
            // Sertifikat ikut data: pembaruan atau pemasangan ulang aplikasi
            // tidak boleh membuat pengguna membuat ulang sertifikat situsnya.
            Some(home) => home.join("certs"),
            None => self.etc().join("certs"),
        }
    }

    pub fn component_dir(&self, id: &str) -> PathBuf {
        self.bin().join(id)
    }

    pub fn component_version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.component_dir(id).join(version)
    }

    /// Apakah folder proyek masih di dalam folder pemasangan. Kalau ya, proyek
    /// pengguna akan hilang saat aplikasi dicopot, jadi UI harus memperingatkan
    /// terus, bukan sekali.
    pub fn proyek_di_folder_aplikasi(&self) -> bool {
        self.home.is_some() && self.www().starts_with(&self.root)
    }

    /// Memindahkan folder lama dari dalam folder pemasangan ke lokasi pengguna.
    /// Hanya untuk pemasangan yang sudah ada: folder tujuan yang sudah berisi
    /// tidak ditimpa, dan folder lama yang tidak bisa dipindah dilaporkan
    /// apa adanya, bukan dibiarkan tanpa catatan.
    pub fn migrasi_sekali(&self) -> Vec<String> {
        let mut catatan = Vec::new();
        if self.home.is_none() {
            return catatan;
        }
        let pasangan = [
            (self.root.join("www"), self.www(), "projects"),
            (self.root.join("data"), self.data(), "settings and data"),
            (
                self.etc().join("certs"),
                self.cert_dir(),
                "site certificates",
            ),
        ];
        for (lama, baru, label) in pasangan {
            if lama == baru || !lama.exists() {
                continue;
            }
            // P1 audit: tujuan hanya dianggap sudah terisi kalau benar-benar
            // memuat keadaan yang dipakai. Folder kosong (mis. dibuat percobaan
            // migrasi sebelumnya) tidak boleh membuat state lama diabaikan,
            // karena aplikasi lalu memakai pengaturan bawaan selamanya.
            let tujuan_terisi = if label == "settings and data" {
                baru.join("state.json").is_file()
            } else if label == "site certificates" {
                baru.exists()
                    && std::fs::read_dir(&baru)
                        .map(|isi| isi.flatten().next().is_some())
                        .unwrap_or(false)
            } else {
                baru.exists()
            };
            if tujuan_terisi {
                catatan.push(format!(
                    "{label} were left in {} because {} already exists; whatever is still in the app folder will be lost if Larasan is uninstalled",
                    lama.display(),
                    baru.display()
                ));
                continue;
            }
            match pindahkan_folder(&lama, &baru) {
                Ok(()) => {
                    // P3-1/P3-2 audit: jangan bergantung pada ACL warisan
                    // folder tujuan. Rahasia dan kunci privat sertifikat sama
                    // sensitifnya dengan kata sandi database.
                    kunci_izin(&baru, label, &mut catatan);
                    catatan.push(format!(
                        "moved {label} from {} to {}",
                        lama.display(),
                        baru.display()
                    ));
                }
                Err(err) => {
                    // Sebut berkas yang tertinggal, bukan hanya "gagal":
                    // pengguna yang melihat folder lama masih ada perlu tahu
                    // isinya apa.
                    let sisa = daftar_isi(&lama);
                    let rincian = if sisa.is_empty() {
                        String::new()
                    } else {
                        format!(" The files still there: {}.", sisa.join(", "))
                    };
                    catatan.push(format!(
                        "{label} could not be moved from {} to {} ({err}), so they stay in the app folder and will be lost if Larasan is uninstalled.{rincian}",
                        lama.display(),
                        baru.display()
                    ))
                }
            }
        }
        catatan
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

    #[test]
    fn u1_proyek_dan_data_di_luar_folder_pemasangan() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("Program Files/Larasan");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        let layout = Layout::with_home(&root, &home, &projects);
        assert_eq!(layout.www(), projects);
        assert_eq!(layout.data(), home.join("data"));
        assert_eq!(layout.cert_dir(), home.join("certs"));
        // Yang bisa diunduh ulang tetap di folder pemasangan.
        assert_eq!(layout.bin(), root.join("bin"));
        assert_eq!(layout.etc(), root.join("etc"));
        assert!(!layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn u1_portabel_tetap_di_dalam_satu_folder() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        assert_eq!(layout.www(), dir.path().join("www"));
        assert_eq!(layout.data(), dir.path().join("data"));
        assert_eq!(layout.cert_dir(), dir.path().join("etc/certs"));
        // Mode portabel tidak punya uninstaller, jadi tidak ada peringatan.
        assert!(!layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn u1_migrasi_memindahkan_proyek_data_dan_sertifikat() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/blog")).expect("www");
        std::fs::write(root.join("www/blog/index.php"), "<?php").expect("index");
        std::fs::create_dir_all(root.join("data")).expect("data");
        std::fs::write(root.join("data/state.json"), "{}").expect("state");
        std::fs::create_dir_all(root.join("etc/certs")).expect("certs");
        std::fs::write(root.join("etc/certs/blog.pem"), "pem").expect("pem");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert_eq!(catatan.len(), 3, "{catatan:?}");
        assert!(
            catatan.iter().all(|baris| baris.starts_with("moved")),
            "{catatan:?}"
        );
        assert!(projects.join("blog/index.php").is_file());
        assert!(home.join("data/state.json").is_file());
        assert!(home.join("certs/blog.pem").is_file());
        // Tidak ada salinan ganda.
        assert!(!root.join("www").exists());
        assert!(!root.join("data").exists());
        assert!(!root.join("etc/certs").exists());
        // Sekali jalan: pemanggilan kedua tidak melakukan apa pun.
        assert!(layout.migrasi_sekali().is_empty());
    }

    #[test]
    fn u1_migrasi_tidak_menimpa_dan_melaporkannya() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/lama")).expect("www");
        std::fs::create_dir_all(&projects).expect("tujuan");
        std::fs::write(projects.join("baru.txt"), "baru").expect("isi");
        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan.iter().any(|baris| baris.contains("left in")
                && baris.contains("lost if Larasan is uninstalled")),
            "{catatan:?}"
        );
        assert!(
            root.join("www/lama").is_dir(),
            "folder lama tidak boleh dihapus"
        );
        assert!(
            projects.join("baru.txt").is_file(),
            "folder tujuan tidak boleh ditimpa"
        );
    }

    #[test]
    fn u1_peringatan_tetap_kalau_proyek_masih_di_folder_aplikasi() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let layout = Layout::with_home(&root, dir.path().join("AppData/Larasan"), root.join("www"));
        assert!(layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn p1_folder_tujuan_kosong_tidak_menghalangi_migrasi_state() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        // Folder tujuan sudah ada dan kosong, seperti sisa percobaan sebelumnya.
        std::fs::create_dir_all(home.join("data")).expect("tujuan kosong");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan.iter().any(|baris| baris.starts_with("moved")),
            "{catatan:?}"
        );
        let baru = std::fs::read_to_string(home.join("data/state.json")).expect("state baru");
        assert!(
            baru.contains("8080"),
            "state lama harus terbaca di lokasi baru: {baru}"
        );
        assert!(
            !root.join("data/state.json").exists(),
            "tidak boleh ada salinan ganda"
        );
    }

    #[test]
    fn p1_tujuan_yang_sudah_punya_state_tidak_ditimpa() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        std::fs::create_dir_all(home.join("data")).expect("tujuan");
        std::fs::write(home.join("data/state.json"), "{\"http_port\":9090}").expect("state baru");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan.iter().any(|baris| baris.contains("left in")),
            "{catatan:?}"
        );
        let isi = std::fs::read_to_string(home.join("data/state.json")).expect("state");
        assert!(
            isi.contains("9090"),
            "state di lokasi baru tidak boleh ditimpa: {isi}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn p2_1_salinan_yang_gagal_tidak_meninggalkan_folder_tujuan() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let sumber = dir.path().join("www");
        std::fs::create_dir_all(sumber.join("situs-a")).expect("a");
        std::fs::write(sumber.join("situs-a/index.php"), "<?php").expect("a");
        std::fs::create_dir_all(sumber.join("situs-b")).expect("b");
        // Tujuan di "volume lain": rename tidak mungkin, jadi jalur salin
        // dipakai. Folder induk dibuat hanya-baca supaya salinan gagal.
        let induk = dir.path().join("Documents/Larasan");
        std::fs::create_dir_all(&induk).expect("induk");
        let tujuan = induk.join("www");
        let mut perms = std::fs::metadata(&induk).expect("meta").permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&induk, perms).expect("kunci induk");

        let hasil = pindahkan_folder(&sumber, &tujuan);
        let mut perms = std::fs::metadata(&induk).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&induk, perms).expect("buka induk");

        assert!(hasil.is_err(), "salinan harus gagal pada folder hanya-baca");
        assert!(
            !tujuan.exists(),
            "folder tujuan tidak boleh ada setelah gagal"
        );
        assert!(
            !induk.join("www.migrasi").exists(),
            "folder sementara harus dibersihkan"
        );
        assert!(
            sumber.join("situs-a/index.php").is_file(),
            "sumber tetap utuh"
        );
        assert!(sumber.join("situs-b").is_dir(), "sumber tetap utuh");
    }
}
