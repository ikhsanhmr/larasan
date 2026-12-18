//! Kunci satu instance.
//!
//! Larasan menyimpan satu state, satu daftar vhost, dan satu blok hosts. Kalau
//! dua jendela berjalan bersamaan, jendela kedua membaca state yang sama lalu
//! menimpa pekerjaan jendela pertama, dan pembersihan proses sisa di jendela
//! kedua justru mematikan service yang sedang dipakai jendela pertama.
//!
//! Kunci ini berupa berkas berisi PID yang dibuat dengan `create_new`, jadi
//! pembuatannya atomik di Windows maupun Linux. Berkas sisa dari sesi yang
//! crash tidak memblokir aplikasi: PID di dalamnya diperiksa dulu, dan kalau
//! prosesnya sudah tidak ada, berkas itu dipakai ulang.

use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Kunci yang sedang dipegang proses ini. Dipakai supaya pemanggilan kedua di
/// proses yang sama juga ditolak, tanpa membuat berkas sisa dari sesi lama
/// (yang kebetulan memakai PID yang sama setelah reboot) ikut memblokir.
fn held() -> &'static Mutex<Vec<PathBuf>> {
    static HELD: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(Vec::new()))
}

fn is_held_by_this_process(path: &Path) -> bool {
    held()
        .lock()
        .map(|list| list.iter().any(|item| item == path))
        .unwrap_or(false)
}

fn remember(path: &Path) {
    if let Ok(mut list) = held().lock() {
        if !list.iter().any(|item| item == path) {
            list.push(path.to_path_buf());
        }
    }
}

fn forget(path: &Path) {
    if let Ok(mut list) = held().lock() {
        list.retain(|item| item != path);
    }
}

/// Kegagalan mengambil kunci satu instance.
#[derive(Debug)]
pub enum LockError {
    /// Instance lain masih hidup dan memegang kunci.
    AlreadyRunning(u32),
    Io(std::io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::AlreadyRunning(pid) => {
                write!(f, "Larasan is already running (process {pid})")
            }
            LockError::Io(err) => write!(f, "could not create the instance lock: {err}"),
        }
    }
}

impl std::error::Error for LockError {}

impl From<std::io::Error> for LockError {
    fn from(err: std::io::Error) -> Self {
        LockError::Io(err)
    }
}

/// Kunci yang hidup selama aplikasi berjalan. Berkasnya dihapus saat kunci
/// dilepas, dan hanya kalau isinya masih PID kita sendiri.
#[derive(Debug)]
pub struct InstanceLock {
    path: PathBuf,
    pid: u32,
}

impl InstanceLock {
    /// Mengambil kunci di `path`.
    pub fn acquire(path: impl Into<PathBuf>) -> Result<Self, LockError> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let pid = std::process::id();

        if is_held_by_this_process(&path) {
            return Err(LockError::AlreadyRunning(pid));
        }

        for _ in 0..3 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    // PID ditulis supaya instance berikutnya bisa memeriksa
                    // apakah pemegang kunci masih hidup.
                    writeln!(file, "{pid}")?;
                    file.sync_all()?;
                    remember(&path);
                    return Ok(Self { path, pid });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    match read_pid(&path) {
                        // Pemegang kunci masih hidup: tolak. Ini inti B-02,
                        // jendela kedua tidak boleh jalan.
                        Some(other) if other != pid && holds_larasan(other) => {
                            return Err(LockError::AlreadyRunning(other));
                        }
                        // Berkas sisa: prosesnya sudah mati, isinya bukan PID
                        // yang hidup, atau PID kita sendiri dari sesi lama.
                        // Buang lalu coba lagi.
                        _ => {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
                Err(err) => return Err(LockError::Io(err)),
            }
        }

        // Setelah tiga percobaan berkasnya masih diperebutkan proses lain.
        Err(LockError::AlreadyRunning(read_pid(&path).unwrap_or(0)))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Hanya hapus kalau berkasnya masih milik kita; jangan sampai
        // menghapus kunci instance lain yang kebetulan sudah menggantikannya.
        forget(&self.path);
        if read_pid(&self.path) == Some(self.pid) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Apakah PID itu benar-benar Larasan. PID yang sudah dipakai ulang proses
/// lain tidak boleh membuat aplikasi menolak start selamanya.
fn holds_larasan(pid: u32) -> bool {
    if !crate::platform::pid_alive(pid) {
        return false;
    }
    match crate::platform::process_name(pid) {
        Some(name) => {
            let name = name.to_ascii_lowercase();
            name.starts_with("larasan")
        }
        // Nama proses tidak bisa dibaca: anggap pemegang kunci masih hidup,
        // karena menolak start lebih aman daripada dua instance menimpa state.
        None => true,
    }
}

fn read_pid(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("larasan-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn instance_kedua_ditolak_selama_yang_pertama_hidup() {
        let dir = temp_dir("hidup");
        let path = dir.join("larasan.lock");
        let first = InstanceLock::acquire(&path).expect("kunci pertama");
        match InstanceLock::acquire(&path) {
            Err(LockError::AlreadyRunning(pid)) => assert_eq!(pid, std::process::id()),
            other => panic!("kunci kedua seharusnya ditolak, dapat {other:?}"),
        }
        drop(first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kunci_bisa_diambil_lagi_setelah_dilepas() {
        let dir = temp_dir("lepas");
        let path = dir.join("larasan.lock");
        {
            let _first = InstanceLock::acquire(&path).expect("kunci pertama");
            assert!(path.exists());
        }
        assert!(!path.exists(), "berkas kunci harus dihapus saat dilepas");
        let _second = InstanceLock::acquire(&path).expect("kunci setelah dilepas");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn berkas_sisa_dari_proses_mati_tidak_memblokir() {
        let dir = temp_dir("basi");
        let path = dir.join("larasan.lock");
        // PID 0 tidak pernah dipakai proses pengguna, jadi dianggap mati.
        std::fs::write(&path, "0\n").expect("tulis kunci basi");
        let lock = InstanceLock::acquire(&path).expect("kunci harus bisa diambil");
        assert_eq!(read_pid(&path), Some(std::process::id()));
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn berkas_kunci_yang_rusak_diabaikan() {
        let dir = temp_dir("rusak");
        let path = dir.join("larasan.lock");
        std::fs::write(&path, "bukan angka").expect("tulis kunci rusak");
        let _lock = InstanceLock::acquire(&path).expect("kunci harus bisa diambil");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pid_proses_lain_tidak_memblokir_kunci() {
        // PID 1 hampir selalu ada di Linux dengan nama "systemd"/"init", jadi
        // bukan Larasan dan kuncinya harus dianggap sisa.
        let dir = temp_dir("pidlain");
        let path = dir.join("larasan.lock");
        std::fs::write(&path, "1\n").expect("tulis kunci");
        let _lock = InstanceLock::acquire(&path).expect("kunci harus bisa diambil");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
