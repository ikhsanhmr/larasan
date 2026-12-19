//! Berkas rahasia: kata sandi database dan token.
//!
//! Rahasia ditulis lewat berkas sementara yang izinnya dipasang lebih dulu,
//! lalu diganti nama. Hasil pemasangan izin diperiksa: kalau gagal, berkasnya
//! tidak pernah ditulisi dan pemanggilnya mendapat galat. Rahasia yang
//! tersimpan tanpa proteksi lebih buruk daripada init yang gagal.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Kata sandi acak: 32 byte dari CSPRNG sistem operasi, ditulis sebagai hex.
pub fn generate_password() -> Result<String> {
    let mut buffer = [0u8; 32];
    getrandom::getrandom(&mut buffer)
        .map_err(|err| Error::process(format!("the system random generator failed: {err}")))?;
    Ok(buffer.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Membaca rahasia dari berkas. `None` kalau berkasnya tidak ada atau kosong.
pub fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Menulis berkas rahasia secara atomik, dengan izin hanya untuk pemilik.
///
/// Izin dipasang pada berkas sementara sebelum isinya ditulis, jadi tidak ada
/// saat di mana rahasianya ada di disk tanpa proteksi.
pub fn write(path: &Path, contents: &str) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::config(format!("{} has no parent folder", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    // N-23: nama sementara memakai penghitung, bukan hanya PID. PID bisa
    // dipakai ulang, dan dua penulisan bersamaan tidak boleh bertabrakan di
    // nama yang sama.
    static URUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let urut = URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut nama = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    nama.push(format!(".larasan-{}-{urut}.tmp", std::process::id()));
    let temp = dir.join(nama);

    let tulis = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| Error::io(&temp, e))?;
        restrict_acl(&temp)?;
        file.write_all(contents.as_bytes())
            .map_err(|e| Error::io(&temp, e))?;
        file.sync_all().map_err(|e| Error::io(&temp, e))
    })();
    if let Err(err) = tulis {
        // Berkas sementara tidak boleh tertinggal walau penulisan gagal.
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(Error::io(path, err));
    }
    Ok(())
}

/// Berkas sementara yang dihapus saat nilainya dilepas.
///
/// Dipakai untuk berkas yang memuat rahasia (mis. `--pwfile` initdb): kalau
/// pemanggilnya keluar lebih awal karena galat, berkasnya tetap dibersihkan.
pub struct TempFile(PathBuf);

impl TempFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Membatasi izin berkas ke pemilik saja.
///
/// Di Windows, `icacls` dipanggil lewat alamat mutlak di folder Windows, bukan
/// lewat PATH: folder yang bisa ditulis pengguna lain tidak boleh bisa
/// menyisipkan `icacls.exe` sendiri ke jalur pencarian.
#[cfg(windows)]
pub fn restrict_acl(path: &Path) -> Result<()> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.is_empty() {
        return Err(Error::config(
            "could not determine the current Windows user for the file permissions".to_string(),
        ));
    }
    let icacls = icacls_path();
    let mut command = std::process::Command::new(&icacls);
    command
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("{user}:F"))
        .args(["/grant:r", "SYSTEM:F", "/grant:r", "Administrators:F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::platform::hide_console(&mut command);
    let status = command
        .status()
        .map_err(|err| Error::process(format!("could not run {}: {err}", icacls.display())))?;
    if !status.success() {
        return Err(Error::process(format!(
            "icacls failed ({status}), so the file was left without protection"
        )));
    }
    Ok(())
}

/// Alamat `icacls.exe` yang tidak bergantung pada isi PATH.
#[cfg(windows)]
fn icacls_path() -> std::path::PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    std::path::PathBuf::from(root)
        .join("System32")
        .join("icacls.exe")
}

#[cfg(unix)]
pub fn restrict_acl(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|err| Error::io(path, err))
}

/// Membatasi izin FOLDER ke pemilik saja.
///
/// M-3: folder tidak boleh memakai izin berkas. Di Unix 0600 pada folder
/// menghapus izin menelusuri, sehingga berkas di dalamnya tidak bisa dibuka
/// siapa pun, termasuk pemiliknya sendiri. Folder memakai 0700; berkas di
/// dalamnya tetap 0600.
#[cfg(unix)]
pub fn restrict_acl_folder(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|err| Error::io(path, err))
}

/// Di Windows folder dan berkas memakai jalur yang sama: icacls memberi
/// pemilik kendali penuh tanpa menghilangkan izin menelusuri folder.
#[cfg(windows)]
pub fn restrict_acl_folder(path: &Path) -> Result<()> {
    restrict_acl(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kata_sandi_acak_punya_32_byte_hex() {
        let password = generate_password().expect("acak");
        assert_eq!(
            password.len(),
            64,
            "32 byte ditulis sebagai 64 karakter hex"
        );
        assert!(password.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(password, generate_password().expect("acak kedua"));
    }

    /// M-3: folder rahasia memakai 0700, bukan 0600. Dengan 0600 berkas di
    /// dalamnya tidak bisa dibuka siapa pun, termasuk pemiliknya.
    #[cfg(unix)]
    #[test]
    fn folder_rahasia_tetap_bisa_ditelusuri_pemiliknya() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("secrets");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("db.txt"), "rahasia\n").expect("isi");
        restrict_acl_folder(&folder).expect("izin folder");
        let mode = std::fs::metadata(&folder)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "folder harus 0700, bukan 0600");
        // Buktinya: berkas di dalamnya masih bisa dibaca pemiliknya.
        assert_eq!(
            std::fs::read_to_string(folder.join("db.txt")).expect("baca"),
            "rahasia\n"
        );
    }

    #[test]
    fn berkas_rahasia_ditulis_dan_dibaca() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("secrets").join("db.txt");
        write(&path, "rahasia\n").expect("tulis");
        assert_eq!(read(&path).as_deref(), Some("rahasia"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "hanya pemilik yang boleh membaca");
        }
    }

    #[test]
    fn menulis_ulang_tidak_meninggalkan_berkas_sementara() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token.txt");
        write(&path, "satu\n").expect("tulis 1");
        write(&path, "dua\n").expect("tulis 2");
        assert_eq!(read(&path).as_deref(), Some("dua"));
        let sisa: Vec<String> = std::fs::read_dir(dir.path())
            .expect("baca folder")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(
            sisa.is_empty(),
            "berkas sementara harus dibersihkan: {sisa:?}"
        );
    }
}
