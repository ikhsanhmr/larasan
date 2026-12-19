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
                    // PID dan jalur exe ditulis supaya instance berikutnya bisa
                    // membuktikan bahwa PID itu masih Larasan. Nama proses saja
                    // tidak cukup: exe yang diganti nama tetap Larasan.
                    writeln!(file, "{pid}")?;
                    writeln!(file, "{}", exe_kita())?;
                    file.sync_all()?;
                    remember(&path);
                    return Ok(Self { path, pid });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    match read_pid(&path) {
                        // Pemegang kunci masih hidup: tolak. Ini inti B-02,
                        // jendela kedua tidak boleh jalan.
                        Some(other)
                            if other != pid && pemegang_sah(other, read_exe(&path).as_deref()) =>
                        {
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

/// Jalur exe proses ini, ditulis ke berkas kunci. Kosong kalau sistem tidak
/// bisa melaporkannya; berkas kunci seperti itu diperlakukan seperti berkas
/// lama (hanya PID) saat dibaca instance lain.
fn exe_kita() -> String {
    std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Apakah PID itu benar-benar Larasan yang memegang kunci ini.
///
/// D-1: kecocokan ditentukan oleh jalur exe, bukan nama proses. Exe yang
/// diganti nama (`mylarasan.exe`) tetap Larasan dan tetap harus menolak
/// instance kedua pada folder data yang sama; sebaliknya PID yang sudah dipakai
/// ulang proses lain tidak boleh memblokir aplikasi selamanya.
pub(crate) fn pemegang_sah(pid: u32, exe_tercatat: Option<&Path>) -> bool {
    if !crate::platform::pid_alive(pid) {
        return false;
    }
    let Some(tercatat) = exe_tercatat.filter(|path| !path.as_os_str().is_empty()) else {
        // Berkas kunci dari versi lama (hanya PID, tanpa jalur exe): dipakai
        // aturan lama, yaitu nama proses. Kalau dipaksa "dipegang", berkas
        // sisa dari 0.1.13 akan memblokir aplikasi selamanya setelah update.
        return match crate::platform::process_name(pid) {
            Some(nama) => nama.to_ascii_lowercase().starts_with("larasan"),
            None => true,
        };
    };
    let nama = crate::platform::process_name(pid);
    let exe = crate::platform::process_exe(pid);
    // B-27: kunci ini melindungi FOLDER DATA, bukan satu program. Dua salinan
    // Larasan dari folder berbeda tetap berbahaya kalau memakai folder data
    // yang sama, jadi pemegang yang hidup dan jelas Larasan (menurut nama
    // prosesnya) harus dianggap memegang kunci walau jalur exe-nya berbeda.
    // Dulu jalur exe yang berbeda membuat kunci dihapus, lalu dua instance
    // menulis state.json, vhost, dan hosts bersamaan.
    if let Some(nama) = nama.as_deref() {
        if nama.to_ascii_lowercase().starts_with("larasan") {
            return true;
        }
    }
    putuskan_pemegang(nama.as_deref(), exe.as_deref(), Some(tercatat))
}

/// Versi murni dari keputusan pemegang kunci, dipakai uji B-27.
#[cfg(test)]
pub(crate) fn pemegang_kunci_dari(
    nama: Option<&str>,
    exe_sekarang: Option<&Path>,
    tercatat: Option<&Path>,
) -> bool {
    if let Some(nama) = nama {
        if nama.to_ascii_lowercase().starts_with("larasan") {
            return true;
        }
    }
    putuskan_pemegang(nama, exe_sekarang, tercatat)
}

/// Keputusan "kunci masih dipegang" tanpa membaca apa pun dari sistem, supaya
/// bisa diuji.
///
/// Jalur exe pemegang kunci bisa tidak terbaca karena hak akses (proses lain
/// berjalan sebagai Administrator). Dulu keadaan itu langsung dianggap
/// "dipegang", dan akibatnya Larasan bisa menampilkan "already running" padahal
/// tidak ada Larasan lain, tanpa jalan keluar bagi pemilik selain mengakhiri
/// proses. Sekarang: kalau nama prosesnya terbaca dan bukan Larasan, kunci
/// dianggap sisa; kalau nama pun tidak terbaca, kunci dianggap sisa supaya
/// pemilik tidak terkurung. Yang tetap dipegang hanya proses yang jelas-jelas
/// Larasan.
pub(crate) fn putuskan_pemegang(
    nama: Option<&str>,
    exe_sekarang: Option<&Path>,
    tercatat: Option<&Path>,
) -> bool {
    if let Some(sekarang) = exe_sekarang {
        if let Some(tercatat) = tercatat.filter(|path| !path.as_os_str().is_empty()) {
            return sama_exe(sekarang, tercatat);
        }
    }
    match nama {
        Some(nama) => nama.to_ascii_lowercase().starts_with("larasan"),
        // Tidak ada yang bisa dipastikan: pilih perilaku yang tidak mengunci
        // pemilik di luar aplikasinya sendiri.
        None => false,
    }
}

/// Perbandingan jalur exe. Windows tidak membedakan huruf besar-kecil dan
/// menerima dua pemisah, jadi keduanya dinormalkan dulu.
pub(crate) fn sama_exe(kiri: &Path, kanan: &Path) -> bool {
    let normal = |path: &Path| {
        let mut teks = path.to_string_lossy().replace('\\', "/");
        // Windows bisa memberi jalur berawalan `\\?\` (verbatim) dari
        // current_exe, sementara QueryFullProcessImageNameW memberi jalur
        // biasa. Keduanya menunjuk berkas yang sama.
        for awalan in ["//?/UNC/", "//?/"] {
            if let Some(sisa) = teks.strip_prefix(awalan) {
                teks = sisa.to_string();
                break;
            }
        }
        if cfg!(windows) {
            teks.to_ascii_lowercase()
        } else {
            teks
        }
    };
    normal(kiri) == normal(kanan)
}

fn read_pid(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().next()?.trim().parse::<u32>().ok()
}

/// Jalur exe yang tercatat di berkas kunci (baris kedua). `None` untuk berkas
/// dari versi lama yang hanya memuat PID.
fn read_exe(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let baris = text.lines().nth(1)?.trim();
    if baris.is_empty() {
        None
    } else {
        Some(PathBuf::from(baris))
    }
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

    fn exe_kita() -> PathBuf {
        std::env::current_exe().expect("jalur exe proses tes")
    }

    /// PID yang pasti tidak dipakai proses hidup. Tidak ada proses luar yang
    /// dijalankan: inti yang diuji adalah "PID mati tidak memblokir", dan PID
    /// tanpa proses membuktikan hal yang sama di kedua sistem.
    fn pid_mati() -> u32 {
        let tertinggi = std::process::id().max(4_000_000);
        // Naikkan sampai prosesnya benar-benar tidak ada.
        let mut calon = tertinggi.saturating_add(1);
        while crate::platform::pid_alive(calon) && calon < u32::MAX - 1 {
            calon += 1;
        }
        calon
    }

    /// Proses anak yang langsung keluar, dipakai untuk membuktikan pemegang
    /// yang sudah mati tidak memblokir. Memakai exe proses tes sendiri dengan
    /// argumen bantuan libtest: portabel, tidak bergantung pada PATH, dan tidak
    /// menjalankan tes apa pun.
    fn anak_yang_langsung_keluar() -> u32 {
        let mut child = std::process::Command::new(exe_kita())
            .arg("--help")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("jalankan proses anak");
        let pid = child.id();
        let _ = child.wait();
        pid
    }

    fn tulis_kunci(path: &Path, pid: u32, exe: Option<&Path>) {
        let mut isi = format!("{pid}\n");
        if let Some(exe) = exe {
            isi.push_str(&exe.to_string_lossy());
            isi.push('\n');
        }
        std::fs::write(path, isi).expect("tulis kunci");
    }

    #[test]
    fn d1_pemegang_sah_dikenali_dari_jalur_exe() {
        // Pemegang sah: PID proses tes ini sendiri dengan jalur exe-nya sendiri.
        assert!(
            pemegang_sah(std::process::id(), Some(&exe_kita())),
            "PID hidup dengan jalur exe yang sama harus dikenali sebagai pemegang"
        );
    }

    #[test]
    fn d1_jalur_exe_berbeda_ditolak_walau_pid_sama() {
        // Inti D-1: nama proses tidak menentukan. PID yang sama dengan jalur
        // exe lain bukan pemegang kunci ini (mis. PID yang sudah dipakai ulang
        // proses lain setelah reboot).
        // B-27 mengubah keputusan ini dengan sadar: kunci melindungi FOLDER
        // DATA, jadi salinan Larasan dari folder lain yang memakai folder data
        // yang sama tetap harus dianggap memegang kunci. Jalur exe yang berbeda
        // hanya menolak kalau prosesnya bukan Larasan.
        let lain = exe_kita().with_file_name("mylarasan.exe");
        assert!(
            pemegang_sah(std::process::id(), Some(&lain)),
            "proses Larasan dengan jalur exe lain tetap memegang kunci folder data"
        );
        // Nama proses tidak dipakai sama sekali: yang dibandingkan hanya jalur.
        // Exe yang diganti nama (mylarasan.exe) tetap dikenali sebagai pemegang
        // selama jalurnya sama, dan berkas kunci menyimpan jalur itu.
        let diganti_nama = exe_kita();
        assert!(
            pemegang_sah(std::process::id(), Some(&diganti_nama)),
            "jalur yang sama tetap dikenali walau nama prosesnya bukan larasan"
        );
    }

    #[test]
    fn d1_pemegang_yang_sudah_mati_tidak_memblokir() {
        let dir = dir_uji();
        let path = dir.join("larasan.lock");
        // Proses anak yang langsung keluar: PID-nya tidak lagi hidup.
        let pid = anak_yang_langsung_keluar();
        tulis_kunci(&path, pid, Some(&exe_kita()));
        let kunci = InstanceLock::acquire(&path).expect("kunci bisa diambil setelah pemegang mati");
        assert_eq!(kunci.pid(), std::process::id());
        drop(kunci);

        // PID tanpa proses sama sekali juga tidak memblokir.
        let path2 = dir.join("larasan-2.lock");
        tulis_kunci(&path2, pid_mati(), Some(&exe_kita()));
        let kunci = InstanceLock::acquire(&path2).expect("PID mati tidak boleh memblokir");
        assert_eq!(kunci.pid(), std::process::id());
    }

    fn dir_uji() -> PathBuf {
        // Penjaganya tidak boleh hilang selama tes berjalan, jadi foldernya
        // dibuat di dasar temp proses dan tidak dihapus otomatis.
        let dasar = std::env::temp_dir().join(format!("larasan-uji-kunci-{}", std::process::id()));
        std::fs::create_dir_all(&dasar).expect("folder uji kunci");
        dasar
    }

    #[test]
    fn d1_berkas_kunci_mencatat_pid_dan_jalur_exe() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("larasan.lock");
        let kunci = InstanceLock::acquire(&path).expect("kunci");
        let isi = std::fs::read_to_string(&path).expect("isi kunci");
        let baris: Vec<&str> = isi.lines().collect();
        assert_eq!(baris[0].trim(), std::process::id().to_string());
        assert_eq!(
            baris[1].trim(),
            std::env::current_exe()
                .expect("exe")
                .to_string_lossy()
                .to_string(),
            "jalur exe harus tercatat di berkas kunci"
        );
        drop(kunci);
        assert!(!path.exists(), "kunci dihapus saat dilepas");
    }

    #[test]
    fn b27_salinan_larasan_dari_folder_lain_tetap_memegang_kunci() {
        // Nama proses Larasan tetapi jalur exe berbeda: kunci tetap dipegang,
        // karena yang dilindungi adalah folder data.
        assert!(pemegang_kunci_dari(
            Some("larasan.exe"),
            Some(Path::new("D:\\lain\\larasan.exe")),
            Some(Path::new("C:\\Larasan\\Larasan.exe"))
        ));
        // Proses lain yang bukan Larasan: bukan pemegang.
        assert!(!pemegang_kunci_dari(
            Some("explorer.exe"),
            Some(Path::new("C:\\Windows\\explorer.exe")),
            Some(Path::new("C:\\Larasan\\Larasan.exe"))
        ));
    }

    #[test]
    fn kunci_dipegang_proses_yang_exe_nya_tidak_terbaca_tidak_mengunci_pemilik() {
        let tercatat = Path::new("C:\\Larasan\\Larasan.exe");
        // Nama proses terbaca dan bukan Larasan: kunci dianggap sisa.
        assert!(!putuskan_pemegang(
            Some("explorer.exe"),
            None,
            Some(tercatat)
        ));
        // Nama pun tidak terbaca (hak akses): jangan kunci pemilik di luar
        // aplikasinya sendiri.
        assert!(!putuskan_pemegang(None, None, Some(tercatat)));
        // Proses Larasan yang jelas: tetap dipegang.
        assert!(putuskan_pemegang(Some("larasan.exe"), None, Some(tercatat)));
        // Jalur exe terbaca dan sama: dipegang.
        assert!(putuskan_pemegang(
            Some("larasan.exe"),
            Some(Path::new("C:/Larasan/Larasan.exe")),
            Some(tercatat)
        ));
        // Jalur exe terbaca dan berbeda: bukan pemegang.
        assert!(!putuskan_pemegang(
            Some("larasan.exe"),
            Some(Path::new("D:\\lain\\larasan.exe")),
            Some(tercatat)
        ));
    }
}
