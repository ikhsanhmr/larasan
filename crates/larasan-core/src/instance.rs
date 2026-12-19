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

/// Berbagi yang diizinkan pemegang kunci pada berkas kunci.
///
/// BACA dan DELETE dibagi, TULIS tidak. Instance kedua yang meminta baca+tulis
/// tetap gagal, jadi kunci tetap eksklusif; tetapi instance kedua bisa membuka
/// berkas untuk membaca saja, mendapat PID pemegang, dan memberi pesan
/// "Larasan is already running (process N)" yang benar. Tanpa FILE_SHARE_READ,
/// pesan itu hilang dan pengguna hanya melihat "dipegang program lain".
#[cfg(windows)]
const SHARE_KUNCI: u32 = 0x0000_0001 | 0x0000_0004; // FILE_SHARE_READ | FILE_SHARE_DELETE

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
    /// Berkas kunci tidak bisa dibuka, tetapi pemegang yang tercatat di
    /// dalamnya BUKAN Larasan yang hidup. K-02: dengan share_mode(0), berkas
    /// gagal dibuka bukan hanya karena Larasan, tapi karena program apa pun
    /// yang memegangnya (antivirus, alat backup, editor, pratinjau Explorer).
    /// Keadaan ini tidak boleh dilaporkan sebagai "Larasan sudah berjalan"
    /// dengan PID mati sebagai pelaku: pengguna jadi tidak punya jalan keluar.
    DitahanProgramLain {
        path: PathBuf,
        /// PID yang tercatat dan benar-benar hidup, kalau ada. PID mati tidak
        /// pernah dilaporkan sebagai pelaku.
        pid: Option<u32>,
    },
    Io(std::io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::AlreadyRunning(pid) => {
                // Nama dan jalur proses pemegang disebut supaya pengguna bisa
                // memutuskan sendiri, terutama kalau yang menahan adalah
                // program lain yang kebetulan bernama mengandung "larasan".
                let nama = crate::platform::process_name(*pid)
                    .unwrap_or_else(|| "unknown program".to_string());
                let exe = crate::platform::process_exe(*pid)
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "path not readable".to_string());
                write!(
                    f,
                    "Larasan is already running (process {pid}, {nama}, {exe})"
                )
            }
            LockError::DitahanProgramLain { path, pid } => {
                // Sebab yang berbeda, kalimat yang berbeda. PID mati tidak
                // disebut sebagai pelaku; yang disebut adalah berkasnya dan
                // jalan keluarnya.
                let pelaku = match pid {
                    Some(pid) => {
                        let nama = crate::platform::process_name(*pid)
                            .unwrap_or_else(|| "unknown program".to_string());
                        format!(" Process {pid} ({nama}) has it open.")
                    }
                    None => String::new(),
                };
                write!(
                    f,
                    "The instance lock is held open by another program, not by Larasan: {}. \
                     Larasan did not start because it could not take the lock.{pelaku} \
                     Close the program that has this file open (an antivirus scan, a backup tool, \
                     a text editor or an Explorer preview) and try again, or delete the lock file \
                     from this window if you are sure nothing else is using it.",
                    path.display()
                )
            }
            LockError::Io(err) => write!(f, "the instance lock could not be used: {err}"),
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
    /// Kunci tingkat sistem operasi yang dipegang selama aplikasi berjalan.
    /// Di Windows berkasnya dibuka dengan share_mode(0), jadi proses lain tidak
    /// bisa membukanya sama sekali selama kita hidup.
    _handle: Option<std::fs::File>,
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

        // Isi berkas kunci disiapkan di memori: PID dan jalur exe, supaya
        // instance berikutnya bisa membuktikan bahwa PID itu masih Larasan.
        // Nama proses saja tidak cukup: exe yang diganti nama tetap Larasan.
        let isi = format!("{pid}\n{}\n", exe_kita());

        for _ in 0..3 {
            match buat_kunci_baru(&path, &isi) {
                Ok(file) => {
                    remember(&path);
                    return Ok(Self {
                        path,
                        pid,
                        _handle: Some(file),
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = err;
                    // Satu handle saja untuk seluruh jalur pemulihan: berkas
                    // dibuka sekali secara eksklusif dengan FILE_SHARE_DELETE,
                    // PID dibaca lewat handle itu, lalu berkasnya dihapus
                    // selagi handle masih terbuka. Tidak ada pembukaan kedua
                    // untuk membaca: di Windows pembukaan kedua pada berkas
                    // yang sedang dipegang gagal dengan sharing violation, dan
                    // kegagalan itulah yang dulu dilaporkan sebagai "dipegang
                    // program lain" dengan PID kosong.
                    let mut handle = match buka_kunci_eksklusif(&path) {
                        Ok(handle) => handle,
                        // Berkas sedang dipegang proses lain. Bisa jadi itu
                        // Larasan lain, yang mengizinkan pembacaan: baca PID
                        // pemegangnya lewat pembukaan HANYA BACA supaya
                        // pesannya benar, bukan "dipegang program lain".
                        Err(err) if kunci_dipegang_proses_lain(&err) => {
                            let lain = baca_pid_saja(&path);
                            let exe = read_exe(&path);
                            let hidup = lain
                                .map(|pid_lain| {
                                    pid_lain != pid && crate::platform::pid_alive(pid_lain)
                                })
                                .unwrap_or(false);
                            let sah = lain
                                .map(|pid_lain| pemegang_sah(pid_lain, exe.as_deref()))
                                .unwrap_or(false);
                            return Err(penolakan_kunci(hidup, sah, lain, &path));
                        }
                        Err(err) => return Err(galat_tahap("open for reclaim", &path, err)),
                    };
                    let isi = match baca_handle(&mut handle) {
                        Ok(isi) => isi,
                        Err(err) => return Err(galat_tahap("read pid", &path, err)),
                    };
                    let lain = pid_dari_isi(&isi);
                    // H8: berkas kunci tanpa PID tidak pernah dianggap sisa.
                    // Versi lama menerbitkan berkas kosong lalu menulis PID
                    // sesudahnya, jadi proses kedua bisa membacanya sebagai
                    // sisa dan mengambil alih. Penulis sekarang menerbitkan
                    // berkas yang sudah lengkap, dan pembaca menolak berkas
                    // tanpa PID alih-alih membuangnya diam-diam.
                    if lain.is_none() {
                        return Err(penolakan_kunci(false, false, None, &path));
                    }
                    let exe = exe_dari_isi(&isi);
                    let hidup = lain
                        .map(|pid_lain| pid_lain != pid && crate::platform::pid_alive(pid_lain))
                        .unwrap_or(false);
                    let sah = lain
                        .map(|pid_lain| pemegang_sah(pid_lain, exe.as_deref()))
                        .unwrap_or(false);
                    if !kunci_boleh_dihapus(hidup, sah, true) {
                        return Err(penolakan_kunci(hidup, sah, lain, &path));
                    }
                    // Berkas dihapus selagi handle masih terbuka. Kalau isinya
                    // sudah berganti, proses lain memenangkan balapan ini dan
                    // kita tidak boleh menghapus kuncinya.
                    if pid_dari_isi(&baca_handle(&mut handle).unwrap_or_default()) != lain {
                        return Err(galat_tahap(
                            "read pid",
                            &path,
                            std::io::Error::other(
                                "the lock file changed while it was being reclaimed",
                            ),
                        ));
                    }
                    match std::fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) if kunci_dipegang_proses_lain(&err) => {
                            return Err(penolakan_kunci(hidup, sah, lain, &path));
                        }
                        Err(err) => return Err(galat_tahap("delete stale lock", &path, err)),
                    }
                    drop(handle);
                }
                Err(err) => return Err(LockError::Io(err)),
            }
        }

        // Setelah tiga percobaan berkasnya masih diperebutkan proses lain.
        // Keputusan yang sama dengan di atas: PID mati tidak dilaporkan
        // sebagai Larasan yang berjalan.
        let lain = read_pid(&path);
        let hidup = lain
            .map(|pid_lain| pid_lain != pid && crate::platform::pid_alive(pid_lain))
            .unwrap_or(false);
        let sah = lain
            .map(|pid_lain| pemegang_sah(pid_lain, read_exe(&path).as_deref()))
            .unwrap_or(false);
        Err(penolakan_kunci(hidup, sah, lain, &path))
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
        // B-28: handle kunci tingkat OS harus ditutup LEBIH DULU. Di Windows
        // berkas yang masih terbuka tidak bisa dihapus, jadi urutan yang lama
        // meninggalkan berkas kunci sesudah aplikasi ditutup dan aplikasi
        // berikutnya melihat "already running" selamanya.
        self._handle = None;
        if read_pid(&self.path) == Some(self.pid) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Keputusan boleh-tidaknya berkas kunci sisa dipakai ulang.
///
/// Murni, tanpa menyentuh sistem, supaya bisa diuji tanpa proses sungguhan.
/// Pemegang sah selalu dihormati; berkas sisa hanya boleh dibuang kalau kunci
/// tingkat sistem operasi benar-benar berhasil diambil.
pub fn kunci_boleh_dihapus(pid_hidup: bool, pemegang_sah: bool, kunci_terbuka: bool) -> bool {
    if pid_hidup && pemegang_sah {
        return false;
    }
    kunci_terbuka
}

/// Kalimat penolakan yang tepat untuk keadaan yang sebenarnya.
///
/// Murni, tanpa menyentuh sistem, supaya bisa diuji tanpa proses sungguhan.
/// Hanya pemegang sah yang hidup yang boleh disebut "Larasan sudah berjalan";
/// selain itu berkasnya sedang dipegang program lain, dan pengguna diberi
/// kalimat yang menyebut berkas serta jalan keluarnya.
pub fn penolakan_kunci(
    pid_hidup: bool,
    pemegang_sah: bool,
    pid_tercatat: Option<u32>,
    path: &Path,
) -> LockError {
    if pid_hidup && pemegang_sah {
        return LockError::AlreadyRunning(pid_tercatat.unwrap_or(0));
    }
    LockError::DitahanProgramLain {
        path: path.to_path_buf(),
        // PID yang hidup tapi bukan Larasan boleh disebut sebagai pemegang
        // yang mungkin; PID mati tidak pernah disebut.
        pid: if pid_hidup { pid_tercatat } else { None },
    }
}

/// Menghapus berkas kunci atas permintaan pengguna dari jendela terblokir.
///
/// Ini jalan keluar K-02 untuk berkas yang tertinggal dan tidak lagi dipegang
/// siapa pun. Kalau program lain masih memegangnya, penghapusan gagal dan
/// pengguna diberi tahu apa yang harus ditutup lebih dulu.
pub fn hapus_kunci(path: &Path) -> std::result::Result<(), String> {
    // Kunci tingkat OS diambil dulu supaya penghapusan hanya terjadi kalau
    // memang tidak ada proses lain yang memegang berkas ini.
    match buka_kunci_eksklusif(path) {
        Ok(handle) => drop(handle),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) if kunci_dipegang_proses_lain(&err) => {
            return Err(
                "The lock file is still open in another program. Close it, then try again."
                    .to_string(),
            )
        }
        // Galat lain (hak akses, disk) ditampilkan apa adanya, bukan
        // disamarkan sebagai "masih dipegang program lain".
        Err(err) => return Err(format!("could not open the lock file: {err}")),
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("could not delete the lock file: {err}")),
    }
}

/// Membuat berkas kunci baru yang isinya sudah lengkap sejak terlihat.
///
/// H8: isi ditulis ke berkas sementara lebih dulu, di-sync, lalu ditautkan ke
/// nama kunci. Berkas kunci tidak pernah ada dalam keadaan kosong, jadi proses
/// lain tidak bisa membacanya sebagai "berkas sisa" lalu mengambil alih di
/// antara pembuatan dan penulisan PID.
fn buat_kunci_baru(path: &Path, isi: &str) -> std::io::Result<std::fs::File> {
    // Nama sementara memuat cap waktu: berkas sementara yang baru dihapus di
    // Windows bisa masih dalam keadaan "delete pending", dan memakai nama yang
    // sama untuk percobaan berikutnya bisa gagal dengan access denied.
    let cap = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    let sementara = path.with_file_name(format!(
        "{}.{}.{}.tmp",
        path.file_name()
            .map(|nama| nama.to_string_lossy().to_string())
            .unwrap_or_else(|| "larasan.lock".to_string()),
        std::process::id(),
        cap
    ));
    let _ = std::fs::remove_file(&sementara);

    // SATU handle saja, dari pembuatan sampai aplikasi ditutup. Handle berkas
    // sementara dipakai juga sebagai kunci: hard link membuat nama kedua untuk
    // berkas yang sama, jadi selama handle ini terbuka, berkas kunci juga
    // terkunci eksklusif. Versi sebelumnya membuka berkas kunci sekali lagi
    // sesudah hard link; di Windows pembukaan kedua itu gagal atau meninggalkan
    // handle yang tidak pernah ditutup, dan kegagalannya salah dilaporkan
    // sebagai "dipegang program lain".
    let mut berkas = buat_berkas_sementara(&sementara)?;
    berkas.write_all(isi.as_bytes())?;
    berkas.sync_all()?;
    match std::fs::hard_link(&sementara, path) {
        Ok(()) => {
            // Nama sementara dihapus; berkasnya tetap hidup karena handle kita
            // masih terbuka, dan nama kunci menunjuk berkas yang sama.
            let _ = std::fs::remove_file(&sementara);
            Ok(berkas)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&sementara);
            Err(err)
        }
        Err(_) => {
            // Sistem berkas tanpa hard link (mis. FAT32): berkas kunci dibuat
            // langsung, dan isinya ditulis sebelum handle ditutup.
            drop(berkas);
            let _ = std::fs::remove_file(&sementara);
            let mut berkas = buat_berkas_eksklusif(path)?;
            berkas.write_all(isi.as_bytes())?;
            berkas.sync_all()?;
            Ok(berkas)
        }
    }
}

/// Berkas sementara yang namanya boleh dihapus walau handle-nya masih terbuka.
///
/// Hanya berbagi DELETE, tidak berbagi baca dan tulis: proses lain tetap tidak
/// bisa membuka berkas ini, dan karena hard link menunjuk berkas yang sama,
/// berkas kunci juga tetap terkunci eksklusif.
#[cfg(windows)]
fn buat_berkas_sementara(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(SHARE_KUNCI)
        .open(path)
}

#[cfg(not(windows))]
fn buat_berkas_sementara(path: &Path) -> std::io::Result<std::fs::File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Membuat berkas baru dan langsung memegangnya secara eksklusif. Di Windows
/// berkasnya dibuka dengan share_mode(0), jadi tidak ada celah antara membuat
/// dan mengunci.
fn buat_berkas_eksklusif(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(SHARE_KUNCI);
    }
    options.open(path)
}

/// Membuka berkas kunci yang sudah ada secara eksklusif. Di Windows ini
/// gagal kalau ada proses lain yang memegangnya, dan itulah yang membuat
/// pemeriksaan PID tidak bisa dibohongi.
fn buka_kunci_eksklusif(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACA dan DELETE dibagi, TULIS tidak: berkas tetap terkunci untuk
        // proses lain, tetapi berkasnya bisa dihapus selama handle ini terbuka
        // dan instance lain bisa membaca PID pemegangnya.
        options.share_mode(SHARE_KUNCI);
    }
    options.open(path)
}

/// Apakah kegagalan membuka atau menghapus berkas kunci berasal dari proses
/// lain yang memegangnya.
///
/// Hanya kode sharing/lock violation Windows yang dianggap begitu. Galat lain
/// (hak akses, disk penuh, berkas hilang) adalah galat sungguhan dan dilaporkan
/// apa adanya, bukan disamarkan menjadi "ditahan program lain".
fn kunci_dipegang_proses_lain(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // 32 = ERROR_SHARING_VIOLATION, 33 = ERROR_LOCK_VIOLATION.
        matches!(err.raw_os_error(), Some(32) | Some(33))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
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
    let nama = crate::platform::process_name(pid);
    let exe = crate::platform::process_exe(pid);
    pemegang_kunci_dari(nama.as_deref(), exe.as_deref(), exe_tercatat)
}

/// Keputusan pemegang kunci, tanpa membaca apa pun dari sistem, supaya bisa
/// diuji tanpa proses sungguhan.
///
/// B-27: kunci ini melindungi FOLDER DATA, bukan satu program. Dua salinan
/// Larasan dari folder berbeda tetap berbahaya kalau memakai folder data yang
/// sama, jadi proses yang hidup dan namanya MENGANDUNG "larasan" dianggap
/// memegang kunci walau jalur exe-nya berbeda. "Mengandung", bukan "dimulai
/// dengan", karena exe yang diganti nama (mylarasan.exe) tetap Larasan.
pub(crate) fn pemegang_kunci_dari(
    nama: Option<&str>,
    exe_sekarang: Option<&Path>,
    tercatat: Option<&Path>,
) -> bool {
    if nama_proses_larasan(nama) {
        return true;
    }
    putuskan_pemegang(nama, exe_sekarang, tercatat)
}

/// Apakah nama proses ini Larasan. Dipakai bersama oleh aturan kunci instance
/// dan aturan pembersihan proses sisa, supaya keduanya tidak berbeda diam-diam.
pub(crate) fn nama_proses_larasan(nama: Option<&str>) -> bool {
    match nama {
        Some(nama) => nama.to_ascii_lowercase().contains("larasan"),
        None => false,
    }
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
        Some(nama) => nama_proses_larasan(Some(nama)),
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

/// Membaca PID pemegang kunci lewat pembukaan HANYA BACA.
///
/// Dipakai saat kunci sedang dipegang proses lain: pemegangnya membagi BACA,
/// jadi cara ini berhasil untuk Larasan lain dan memberi pesan yang benar.
/// Tidak meminta akses tulis, karena permintaan baca+tulis justru yang ditolak.
fn baca_pid_saja(path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut berkas = std::fs::File::open(path).ok()?;
    let mut isi = String::new();
    berkas.read_to_string(&mut isi).ok()?;
    pid_dari_isi(&isi)
}

/// Membaca seluruh isi berkas kunci lewat handle yang sudah dipegang.
///
/// Tidak membuka berkas lagi: di Windows pembukaan kedua pada berkas yang
/// sedang dipegang eksklusif gagal dengan sharing violation.
fn baca_handle(berkas: &mut std::fs::File) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    berkas.seek(SeekFrom::Start(0))?;
    let mut isi = String::new();
    berkas.read_to_string(&mut isi)?;
    Ok(isi)
}

fn pid_dari_isi(isi: &str) -> Option<u32> {
    isi.lines().next()?.trim().parse::<u32>().ok()
}

fn exe_dari_isi(isi: &str) -> Option<PathBuf> {
    let baris = isi.lines().nth(1)?.trim();
    if baris.is_empty() {
        None
    } else {
        Some(PathBuf::from(baris))
    }
}

/// Galat yang menyebut tahap mana yang gagal, supaya laporan dari mesin lain
/// tidak perlu ditebak.
fn galat_tahap(tahap: &str, path: &Path, err: std::io::Error) -> LockError {
    LockError::Io(std::io::Error::new(
        err.kind(),
        format!("{tahap} ({}) failed: {err}", path.display()),
    ))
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
        // PID diperiksa lewat kunci yang dikembalikan, bukan dengan membaca
        // berkasnya: pemegang kunci tidak membagi akses TULIS, dan di Windows
        // pembacaan dari handle lain gagal. Isi berkas tetap diuji di luar
        // Windows.
        assert_eq!(lock.pid(), std::process::id());
        #[cfg(not(windows))]
        assert_eq!(read_pid(&path), Some(std::process::id()));
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn berkas_kunci_tanpa_pid_tidak_diambil_alih() {
        // H8: berkas kunci yang belum berisi PID TIDAK boleh dianggap sisa dan
        // dihapus. Versi lama membuat berkas kosong lebih dulu lalu menulis PID
        // sesudahnya, jadi proses kedua yang datang di antara kedua langkah itu
        // menghapus kunci proses pertama dan ikut memegangnya. Uji ini gagal
        // pada versi lama: kuncinya berhasil diambil alih.
        for isi in ["", "bukan angka"] {
            let dir = temp_dir("rusak");
            let path = dir.join("larasan.lock");
            std::fs::write(&path, isi).expect("tulis kunci tanpa pid");
            let hasil = InstanceLock::acquire(&path);
            match hasil {
                Err(LockError::DitahanProgramLain { .. }) => {}
                other => panic!("berkas kunci tanpa PID tidak boleh diambil alih: {other:?}"),
            }
            assert!(
                path.exists(),
                "berkas kunci yang tidak bisa dibaca tidak boleh dihapus diam-diam"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Berkas yang benar-benar dipegang program lain (menolak semua pembukaan)
    /// harus tetap dilaporkan sebagai DitahanProgramLain, bukan
    /// AlreadyRunning dengan PID karangan.
    #[cfg(windows)]
    #[test]
    fn kunci_yang_dipegang_program_lain_tetap_ditahan_program_lain() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir("programlain");
        let path = dir.join("larasan.lock");
        std::fs::write(&path, "999999\n").expect("tulis kunci");
        // Meniru program lain yang membuka berkas tanpa membagi apa pun.
        let pegangan = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .expect("pegang berkas");
        match InstanceLock::acquire(&path) {
            Err(LockError::DitahanProgramLain { .. }) => {}
            other => {
                panic!("berkas yang dipegang program lain harus ditolak sebagai itu: {other:?}")
            }
        }
        drop(pegangan);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// H8 sisi penulis: berkas kunci yang terbit sudah lengkap, dan tidak ada
    /// berkas sementara yang tertinggal.
    #[test]
    fn kunci_baru_terbit_dengan_isi_lengkap() {
        let dir = temp_dir("lengkap");
        let path = dir.join("larasan.lock");
        let kunci = InstanceLock::acquire(&path).expect("kunci baru");
        // Berkas kunci sengaja TIDAK dibaca di sini: pemegangnya membukanya
        // dengan share_mode(0), jadi membacanya dari proses yang sama pun gagal
        // di Windows (os error 32). Yang dibuktikan: tidak ada berkas sementara
        // yang tertinggal, dan acquire kedua mengenali pemegang sah.
        let sisa: Vec<String> = std::fs::read_dir(&dir)
            .expect("baca folder")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|nama| nama.ends_with(".tmp"))
            .collect();
        assert!(
            sisa.is_empty(),
            "tidak boleh ada berkas sementara: {sisa:?}"
        );
        match InstanceLock::acquire(&path) {
            Err(LockError::AlreadyRunning(pid)) => {
                assert_eq!(pid, kunci.pid(), "PID pemegang sah harus disebut");
            }
            other => panic!("acquire kedua harus AlreadyRunning, bukan {other:?}"),
        }
        // Di luar Windows tidak ada share_mode, jadi isinya bisa dibaca.
        #[cfg(not(windows))]
        assert_eq!(read_pid(&path), Some(kunci.pid()));
        drop(kunci);
        assert!(!path.exists(), "berkas kunci harus hilang saat dilepas");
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

    /// B-28: keputusan boleh-tidaknya berkas sisa dipakai ulang. Uji ini merah
    /// kalau pemegang sah diabaikan, atau kalau berkas dibuang tanpa kunci
    /// tingkat sistem operasi.
    #[test]
    fn kunci_hanya_dibuang_kalau_pemegangnya_bukan_larasan_dan_kunci_didapat() {
        // Pemegang sah: tidak pernah dibuang, walau kunci OS bisa diambil.
        assert!(!kunci_boleh_dihapus(true, true, true));
        assert!(!kunci_boleh_dihapus(true, true, false));
        // Proses mati dan kunci OS didapat: boleh dibuang.
        assert!(kunci_boleh_dihapus(false, false, true));
        // Proses mati tetapi kunci OS tidak didapat: jangan disentuh, karena
        // bisa jadi salinan lain sedang memakainya.
        assert!(!kunci_boleh_dihapus(false, false, false));
        // Proses hidup tetapi bukan Larasan, kunci OS didapat: boleh dibuang.
        assert!(kunci_boleh_dihapus(true, false, true));
    }

    #[test]
    fn kunci_dari_proses_yang_sudah_keluar_tidak_memblokir() {
        // Berkas kunci menyebut PID yang sudah mati DAN jalur exe Larasan,
        // jadi aturan nama maupun jalur tidak bisa menyelamatkannya: satu-
        // satunya alasan kunci boleh diambil adalah prosesnya benar-benar
        // sudah tidak ada.
        let dir = temp_dir("keluar");
        let path = dir.join("larasan.lock");
        tulis_kunci(&path, anak_yang_langsung_keluar(), Some(&exe_kita()));
        let lock = InstanceLock::acquire(&path).expect("kunci proses mati harus bisa diambil");
        assert_eq!(lock.pid(), std::process::id());
        #[cfg(not(windows))]
        assert_eq!(read_pid(&path), Some(std::process::id()));
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kunci_dari_pid_tanpa_proses_tidak_memblokir() {
        let dir = temp_dir("tanpaproses");
        let path = dir.join("larasan.lock");
        tulis_kunci(&path, pid_mati(), Some(&exe_kita()));
        let lock = InstanceLock::acquire(&path).expect("kunci PID tanpa proses harus bisa diambil");
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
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
        // Uji murni, tanpa bergantung pada proses uji itu sendiri: nama biner
        // crate uji juga mengandung "larasan", jadi memakai pid proses sendiri
        // membuat uji lulus karena alasan yang salah.
        let tercatat = Path::new("C:\\Larasan\\Larasan.exe");
        // Nama bukan Larasan dan jalur exe berbeda: bukan pemegang kunci.
        assert!(!pemegang_kunci_dari(
            Some("explorer.exe"),
            Some(Path::new("C:\\Windows\\explorer.exe")),
            Some(tercatat)
        ));
        // Jalur exe sama: pemegang, walaupun nama prosesnya sudah diganti.
        assert!(pemegang_kunci_dari(
            Some("mylarasan.exe"),
            Some(Path::new("C:/Larasan/Larasan.exe")),
            Some(tercatat)
        ));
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
        // Exe yang diganti nama tetap Larasan: "mengandung", bukan "dimulai
        // dengan". Inilah kasus yang dulu gagal (penguji: proses mylarasan).
        assert!(pemegang_kunci_dari(
            Some("mylarasan.exe"),
            Some(Path::new("D:\\lain\\mylarasan.exe")),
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

    /// K-02: hanya pemegang sah yang hidup yang boleh disebut "Larasan sudah
    /// berjalan". Berkas yang dipegang program lain tidak boleh menampilkan
    /// PID mati sebagai pelaku.
    #[test]
    fn penolakan_kunci_membedakan_larasan_hidup_dari_program_lain() {
        let path = Path::new("C:\\Data\\larasan.lock");

        // Pemegang sah dan hidup: Larasan sudah berjalan, PID-nya disebut.
        match penolakan_kunci(true, true, Some(4321), path) {
            LockError::AlreadyRunning(pid) => assert_eq!(pid, 4321),
            other => panic!("pemegang sah harus dilaporkan sebagai sudah berjalan: {other:?}"),
        }

        // PID tercatat mati: yang benar adalah "berkas dipegang program lain",
        // dan PID mati itu tidak boleh ikut disebut.
        let mati = penolakan_kunci(false, false, Some(4321), path);
        match &mati {
            LockError::DitahanProgramLain { path: jalur, pid } => {
                assert_eq!(jalur, path);
                assert_eq!(*pid, None, "PID mati tidak boleh disebut sebagai pelaku");
            }
            other => panic!("berkas yang dipegang program lain bukan AlreadyRunning: {other:?}"),
        }
        let teks = mati.to_string();
        assert!(
            !teks.contains("already running"),
            "kalimatnya tidak boleh menyebut Larasan sudah berjalan: {teks}"
        );
        assert!(
            teks.contains("another program"),
            "kalimatnya harus menyebut program lain: {teks}"
        );
        assert!(
            teks.contains("delete the lock file"),
            "kalimatnya harus menyebut jalan keluarnya: {teks}"
        );
        assert!(
            teks.contains("larasan.lock"),
            "berkasnya harus disebut: {teks}"
        );

        // PID hidup tapi bukan Larasan: boleh disebut sebagai pemegang, tapi
        // tetap bukan "Larasan sudah berjalan".
        match penolakan_kunci(true, false, Some(777), path) {
            LockError::DitahanProgramLain { pid, .. } => assert_eq!(pid, Some(777)),
            other => panic!("pemegang bukan Larasan tidak boleh jadi AlreadyRunning: {other:?}"),
        }
    }

    /// Jalan keluar K-02 benar-benar bekerja: berkas sisa yang tidak dipegang
    /// siapa pun terhapus, dan berkas yang tidak ada dianggap beres.
    #[test]
    fn hapus_kunci_menghapus_berkas_sisa_dan_aman_kalau_tidak_ada() {
        let folder = tempfile::tempdir().expect("tempdir");
        let path = folder.path().join("larasan.lock");
        std::fs::write(&path, "123\n").expect("tulis kunci");
        hapus_kunci(&path).expect("berkas sisa harus bisa dihapus");
        assert!(!path.exists(), "berkas kunci harus hilang");
        hapus_kunci(&path).expect("berkas yang tidak ada bukan kegagalan");
    }
}
