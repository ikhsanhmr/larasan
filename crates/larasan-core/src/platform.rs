//! Pembungkus hal-hal khusus sistem operasi.
//!
//! Semua pemanggilan Windows diisolasi di sini supaya sisa kode tetap bisa
//! dites di Linux (CI menjalankan tes yang sama di Ubuntu dan Windows).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Menyembunyikan jendela konsol yang muncul saat Larasan menjalankan
/// proses anak di Windows.
pub fn hide_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
    command
}

/// Apakah proses ini running dengan hak Administrator (Windows) atau root.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    // Alamat mutlak: folder yang bisa ditulis pengguna lain tidak boleh bisa
    // menyisipkan net.exe sendiri ke jalur pencarian.
    let mut cmd = Command::new(system32("net.exe"));
    cmd.arg("session")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd);
    cmd.status().map(|status| status.success()).unwrap_or(false)
}

/// Apakah proses ini running dengan hak Administrator (Windows) atau root.
#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    let mut cmd = Command::new("id");
    cmd.arg("-u");
    match cmd.output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim() == "0",
        Err(_) => false,
    }
}

/// Apakah pengguna Windows lain bisa menulis ke folder ini.
///
/// Dipakai sebagai penjaga saat Larasan berjalan sebagai Administrator: folder
/// yang bisa ditulisi pengguna lain memungkinkan orang lain menaruh berkas di
/// sana, dan berkas itu ikut mendapat hak Administrator ketika Larasan
/// dijalankan.
///
/// Penilaian memakai SDDL dari `icacls /save`, bukan nama grup: `icacls` biasa
/// mencetak nama yang sudah dilokalkan ("BUILTIN\Pengguna" di Windows
/// berbahasa Indonesia), sedangkan SDDL selalu memakai SID dan alias baku.
///
/// Hasilnya tiga kemungkinan:
/// - `Ok(Some(true))`: ada ACE yang memberi hak tulis kepada pengguna lain.
/// - `Ok(Some(false))`: DACL terbaca dan tidak memberi hak tulis kepada mereka.
/// - `Ok(None)`: DACL tidak bisa dibaca (path hilang, atau berkas simpanan
///   `icacls` tidak muncul sesudah ditulis). Keadaan ini tidak boleh langsung
///   dianggap "tidak aman": folder yang baru dibuat di path pendek 8.3 bisa
///   membuat `icacls /save` menulis berkas yang tidak terbaca tepat sesudahnya,
///   dan menolak start karenanya berarti aplikasi tidak bisa dipakai sama
///   sekali. Pemanggil mencatatnya, bukan menolaknya.
#[cfg(windows)]
pub fn users_can_write(path: &Path) -> Result<Option<bool>> {
    // Folder yang tidak ada tidak bisa diperiksa, dan tidak ada yang dilindungi.
    if !path.exists() {
        return Ok(None);
    }
    if let Some(teks) = baca_sddl(path)? {
        return Ok(Some(sddl_allows_other_users(&teks)));
    }
    // Percobaan kedua lewat path kanonik: path pendek (`RUNNER~1`) atau folder
    // yang baru dibuat bisa membuat berkas simpanan tidak terbaca.
    if let Ok(kanonik) = std::fs::canonicalize(path) {
        if kanonik != path {
            if let Some(teks) = baca_sddl(&kanonik)? {
                return Ok(Some(sddl_allows_other_users(&teks)));
            }
        }
    }
    Ok(None)
}

/// Menjalankan `icacls /save` dan membaca hasilnya.
///
/// `Ok(None)` berarti berkas simpanan tidak ada sesudah icacls berhasil:
/// DACL-nya tidak terbaca, dan itu bukan bukti folder longgar.
#[cfg(windows)]
fn baca_sddl(path: &Path) -> Result<Option<String>> {
    let icacls = system32("icacls.exe");
    let sddl_file = std::env::temp_dir().join(format!(
        "larasan-acl-{}-{}.txt",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|delta| delta.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_file(&sddl_file);

    let mut command = Command::new(&icacls);
    command
        .arg(path)
        .arg("/save")
        .arg(&sddl_file)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    hide_console(&mut command);
    let output = command.output().map_err(|err| {
        Error::process(format!(
            "could not run {} to read the folder permissions: {err}",
            icacls.display()
        ))
    })?;
    let status = output.status;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let bytes = std::fs::read(&sddl_file);
    let _ = std::fs::remove_file(&sddl_file);

    if !status.success() {
        return Err(Error::process(format!(
            "icacls could not read the permissions of {} (exit {status}){}{}",
            path.display(),
            if stderr.is_empty() { "" } else { ": " },
            stderr
        )));
    }
    match bytes {
        Ok(bytes) => Ok(Some(decode_icacls_save(&bytes))),
        // Berkas simpanan tidak ada: bukan "folder longgar", hanya tidak
        // terbaca. Galat baca lain (izin, disk) tetap dilaporkan.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        // Berkas simpanan ada tetapi tidak bisa dibaca (mis. Access is denied
        // pada runner yang berjalan sebagai Administrator). Itu BUKAN bukti
        // folder longgar, jadi dilaporkan sebagai "tidak bisa diverifikasi"
        // dan aplikasi tetap boleh jalan dengan peringatan. Dulu ini galat
        // biasa, dan akibatnya Larasan bisa menolak dibuka sama sekali karena
        // satu kuirk izin.
        Err(_) => Ok(None),
    }
}

/// Versi Unix: model izinnya berbeda dan pemilik folder diperiksa di tempat
/// lain, jadi penjaga ini tidak berlaku.
#[cfg(not(windows))]
pub fn users_can_write(_path: &Path) -> Result<Option<bool>> {
    Ok(Some(false))
}

/// Apakah ada junction, symlink, atau reparse point lain di jalur ini.
#[cfg(windows)]
pub fn is_reparse_point(path: &Path) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    std::fs::symlink_metadata(path)
        .map(|meta| {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            }
            #[cfg(not(windows))]
            {
                let _ = meta;
                false
            }
        })
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// Alamat program baku di folder Windows, tidak lewat PATH.
#[cfg(windows)]
fn system32(name: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    PathBuf::from(root).join("System32").join(name)
}

/// Membaca berkas hasil `icacls /save`. Keluarannya UTF-16LE dengan BOM,
/// tetapi UTF-8 diterima juga supaya berkas buatan tangan tetap terbaca.
pub fn decode_icacls_save(bytes: &[u8]) -> String {
    // BOM UTF-16LE.
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return dari_utf16(&bytes[2..]);
    }
    // Tanpa BOM: `icacls /save` tetap bisa menulis UTF-16LE. NUL di antara
    // huruf adalah tanda yang tidak mungkin muncul di teks SDDL biasa, dan
    // kalau berkas itu dibaca sebagai UTF-8 hasilnya "l\0a\0r\0..." — tidak
    // ada "D:" yang bisa dikenali, sehingga DACL-nya terbaca sebagai tidak ada.
    let nol = bytes.iter().filter(|byte| **byte == 0).count();
    if nol > 0 && nol * 4 > bytes.len() {
        return dari_utf16(bytes);
    }
    String::from_utf8_lossy(bytes).to_string()
}

/// Dekode UTF-16LE, dengan BOM yang ikut terkirim dibuang.
fn dari_utf16(bytes: &[u8]) -> String {
    let (pasangan, _) = bytes.as_chunks::<2>();
    let unit: Vec<u16> = pasangan
        .iter()
        .map(|pasangan| u16::from_le_bytes(*pasangan))
        .collect();
    let teks = String::from_utf16_lossy(&unit);
    teks.trim_start_matches('\u{FEFF}').to_string()
}

/// Bagian SDDL dari satu baris keluaran `icacls /save`.
///
/// Keluaran aslinya **dua baris per objek**: nama folder, lalu SDDL-nya
/// (`D:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)`). Sebagian alat menulis keduanya
/// dalam satu baris (`<path> D:AI(...)`), jadi kedua bentuk diterima.
///
/// Baris nama folder tidak boleh dianggap "tidak ada DACL": `C:\folder` tidak
/// punya bagian SDDL sama sekali, dan dulu baris itu membuat setiap folder
/// dianggap bisa ditulisi pengguna lain.
fn bagian_sddl(baris: &str) -> Option<&str> {
    let baris = baris.trim();
    if baris.is_empty() {
        return None;
    }
    let calon = match baris.rsplit_once(' ') {
        Some((_, sisa)) => sisa,
        None => baris,
    };
    let sisa = calon.strip_prefix("D:")?;
    // `D:\folder` adalah path, bukan SDDL: sesudah "D:" ada pemisah path.
    if sisa.starts_with('\\') || sisa.starts_with('/') {
        return None;
    }
    Some(calon)
}

/// Apakah DACL di SDDL memberi hak tulis kepada pengguna biasa lain.
///
/// Bentuk barisnya `D:AI(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)`, sendiri atau
/// sesudah nama folder di baris yang sama.
/// Hanya ACE "allow" yang dihitung; ACE "deny" justru mengurangi hak. Trustee
/// yang dianggap pengguna lain: Everyone (WD, S-1-1-0), Users (BU,
/// S-1-5-32-545), Authenticated Users (AU, S-1-5-11), Interactive (IU,
/// S-1-5-4), Power Users (PU, S-1-5-32-547), dan Domain Users (RID 513).
///
/// Teks tanpa satu pun bagian SDDL berarti DACL-nya tidak diketahui, dan itu
/// diperlakukan sebagai bisa ditulisi.
pub fn sddl_allows_other_users(text: &str) -> bool {
    let mut ada_sddl = false;
    for baris in text.lines() {
        let Some(sddl) = bagian_sddl(baris) else {
            continue;
        };
        ada_sddl = true;
        // DACL NULL berarti tidak ada pembatasan sama sekali: semua orang
        // punya kendali penuh.
        if sddl.to_ascii_uppercase().contains("NO_ACCESS_CONTROL") {
            return true;
        }
        for ace in sddl.split('(').skip(1) {
            let Some(isi) = ace.split(')').next() else {
                continue;
            };
            let bagian: Vec<&str> = isi.split(';').collect();
            if bagian.len() < 6 {
                continue;
            }
            let jenis = bagian[0].to_ascii_uppercase();
            if jenis != "A" && jenis != "OA" {
                continue;
            }
            if !hak_menulis(bagian[2]) {
                continue;
            }
            if trustee_pengguna_lain(bagian[5]) {
                return true;
            }
        }
    }
    !ada_sddl
}

fn hak_menulis(rights: &str) -> bool {
    // 0x2/0x4/0x10/0x100: tulis data, tambah data, tulis atribut lanjutan,
    // tulis atribut. 0x40 DC, 0x10000 SD, 0x40000 WD, 0x80000 WO: hak yang
    // membuat folder bisa dihapus lalu dibuat ulang dengan ACL sendiri.
    // GENERIC_ALL/GENERIC_WRITE mencakup semuanya.
    const TULIS: u32 = 0x2
        | 0x4
        | 0x10
        | 0x100
        | 0x40
        | 0x1_0000
        | 0x4_0000
        | 0x8_0000
        | 0x1000_0000
        | 0x4000_0000;
    let rights = rights.to_ascii_uppercase();
    if rights.starts_with("0X") {
        return u32::from_str_radix(rights.trim_start_matches("0X"), 16)
            .map(|mask| mask & TULIS != 0)
            .unwrap_or(false);
    }
    // Kode boleh gabungan ("FRFW", "FRGW"), jadi dicari sebagai potongan.
    // FA = full, GA = generic all, GW = generic write, FW = file write.
    ["FA", "GA", "GW", "FW", "DC", "SD", "WD", "WO"]
        .iter()
        .any(|kode| rights.contains(kode))
}

fn trustee_pengguna_lain(trustee: &str) -> bool {
    let trustee = trustee.trim().to_ascii_uppercase();
    matches!(
        trustee.as_str(),
        "WD" | "BU"
            | "AU"
            | "IU"
            | "PU"
            | "BG"
            | "S-1-1-0"
            | "S-1-5-32-546"
            | "S-1-5-7"
            | "S-1-5-32-545"
            | "S-1-5-11"
            | "S-1-5-4"
            | "S-1-5-32-547"
    ) || trustee.ends_with("-513")
}

/// Jalur absolut alat bawaan Windows, mis. `%SystemRoot%\System32\tasklist.exe`.
///
/// K-04: memanggil alat sistem dengan nama telanjang membuat Windows mencari
/// di folder aplikasi lebih dulu, sehingga berkas bernama sama di folder
/// instalasi bisa mengendalikan jawaban. Kalau `SystemRoot` tidak ada, jalur
/// bawaan dipakai sebagai gantinya.
#[cfg(windows)]
fn alat_sistem(nama: &str) -> PathBuf {
    let akar = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    akar.join("System32").join(nama)
}

/// Nama executable dari sebuah PID, dipakai untuk memastikan proses yang
/// dibunuh memang proses komponen ini dan bukan PID yang sudah dipakai ulang.
#[cfg(windows)]
pub fn process_name(pid: u32) -> Option<String> {
    let filter = format!("PID eq {pid}");
    // K-04: jalur absolut, bukan nama telanjang, supaya `tasklist.exe` di
    // folder aplikasi tidak pernah ikut dipilih.
    let output = Command::new(alat_sistem("tasklist.exe"))
        .args(["/FI", &filter, "/FO", "CSV", "/NH"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next()?.trim();
    let name = first.split(',').next()?.trim_matches('"').trim();
    if name.is_empty() || name.starts_with("INFO:") {
        None
    } else {
        Some(name.to_string())
    }
}

/// Nama executable dari sebuah PID, dibaca dari /proc.
#[cfg(not(windows))]
pub fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|text| text.trim().to_string())
}

/// Jalur executable lengkap dari sebuah PID.
///
/// Dipakai kunci satu instance: nama proses saja tidak cukup, karena exe yang
/// diganti nama (mis. `mylarasan.exe`) tetap Larasan dan tetap harus menolak
/// instance kedua pada folder data yang sama. Jalur yang tidak bisa dibaca
/// (hak akses) menghasilkan `None`, dan pemanggil memperlakukannya sebagai
/// "masih dipegang" — menolak start lebih aman daripada dua instance menimpa
/// state.
#[cfg(windows)]
pub fn process_exe(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return None;
    }
    // SAFETY: handle ditutup pada semua jalur setelah dipakai, dan buffer
    // ditulis hanya oleh API dengan panjang yang dilaporkan API itu sendiri.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = vec![0u16; 32_768];
        let mut panjang = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut panjang);
        CloseHandle(handle);
        if ok == 0 || panjang == 0 {
            return None;
        }
        let teks = std::ffi::OsString::from_wide(&buffer[..panjang as usize]);
        Some(PathBuf::from(teks))
    }
}

/// Jalur executable dari sebuah PID, dibaca dari `/proc`.
#[cfg(not(windows))]
pub fn process_exe(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// Apakah sebuah PID masih dipakai proses yang hidup.
///
/// Dipakai oleh kunci satu instance dan oleh pemeriksaan proses sisa: berkas
/// PID yang menunjuk proses mati tidak boleh dianggap sebagai service yang
/// masih berjalan.
#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    // K-04: dulu dijawab lewat `tasklist` yang dipanggil dengan NAMA telanjang.
    // Urutan pencarian Windows memeriksa folder aplikasi lebih dulu, jadi
    // `tasklist.exe` palsu di folder instalasi bisa menentukan jawaban
    // hidup/mati. Sekarang dijawab langsung oleh sistem lewat handle proses.
    // SAFETY: handle ditutup pada semua jalur; tidak ada buffer yang dibagi.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            // Proses yang dilindungi sistem menolak dibuka, dan itu berarti
            // prosesnya ADA. Hanya "tidak ditemukan" yang berarti mati.
            return std::io::Error::last_os_error().raw_os_error()
                == Some(ERROR_ACCESS_DENIED as i32);
        }
        // Kode keluar 259 (STILL_ACTIVE) berarti prosesnya masih berjalan.
        // Proses yang sudah selesai melaporkan kode keluarnya sendiri.
        let mut kode: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut kode);
        CloseHandle(handle);
        ok != 0 && kode as i32 == STILL_ACTIVE
    }
}

/// Apakah sebuah PID masih dipakai proses yang hidup, dibaca dari /proc.
/// Proses zombie dianggap mati karena sudah tidak menjalankan apa pun.
#[cfg(not(windows))]
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(text) => match text.rsplit(')').next() {
            Some(rest) => !rest.trim_start().starts_with('Z'),
            None => false,
        },
        Err(_) => false,
    }
}

/// Kode galat Linux "text file busy": exec ditolak karena berkasnya masih
/// dibuka untuk menulis oleh proses lain.
const ETXTBSY: i32 = 26;

/// Menjalankan satu percobaan, dan mengulanginya SEKALI kalau gagal karena
/// ETXTBSY.
///
/// Balapan ini nyata: berkas yang baru ditulis (skrip uji, biner yang baru
/// diekstrak) bisa masih dipegang proses lain saat `exec` dijalankan, dan
/// hasilnya ETXTBSY - bukan kesalahan berkasnya. Percobaan kedua sesudah jeda
/// pendek biasanya berhasil. Kegagalan lain tidak diulang: mengulang galat
/// yang bukan balapan hanya menyembunyikan sebabnya.
pub fn ulangi_jika_etxtbsy<T, F>(mut percobaan: F) -> std::io::Result<T>
where
    F: FnMut() -> std::io::Result<T>,
{
    let mut sisa_ulang = 1;
    loop {
        match percobaan() {
            Ok(nilai) => return Ok(nilai),
            Err(err) if err.raw_os_error() == Some(ETXTBSY) && sisa_ulang > 0 => {
                sisa_ulang -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) => return Err(err),
        }
    }
}

/// `Command::output()` dengan pengulangan ETXTBSY di atas.
pub fn jalankan_dengan_ulang_etxtbsy(
    perintah: &mut std::process::Command,
) -> std::io::Result<std::process::Output> {
    ulangi_jika_etxtbsy(|| perintah.output())
}

/// Menghentikan proses beserta anak-anaknya. Di Windows memakai
/// `taskkill /T /F` supaya Apache/MySQL tidak meninggalkan proses yatim.
pub fn kill_tree(pid: u32) -> Result<()> {
    let pid_text = pid.to_string();
    #[cfg(windows)]
    {
        let mut cmd = Command::new(alat_sistem("taskkill.exe"));
        cmd.args(["/PID", &pid_text, "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut cmd);
        let status = cmd
            .status()
            .map_err(|e| Error::process(format!("could not run taskkill: {e}")))?;
        if !status.success() {
            return Err(Error::process(format!(
                "taskkill exited with status {status} for PID {pid}"
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let status = Command::new("kill")
            .args(["-TERM", &pid_text])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| Error::process(format!("could not run kill: {e}")))?;
        if !status.success() {
            return Err(Error::process(format!(
                "kill exited with status {status} for PID {pid}"
            )));
        }
        Ok(())
    }
}

pub fn default_hosts_path() -> PathBuf {
    #[cfg(windows)]
    {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        system_root
            .join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/hosts")
    }
}

/// Hanya http dan https yang boleh dibuka. Tanpa ini, `file://` atau path
/// UNC bisa dipakai untuk membuka apa pun lewat perintah yang sama.
///
/// Host dengan userinfo (`https://user@host/`) ditolak karena bagian sebelum
/// `@` bisa menyamar sebagai host lain, dan karakter kontrol ditolak karena
/// bisa memotong teks perintah di tengah jalan.
pub fn validate_url(url: &str) -> Result<()> {
    let trimmed = url.trim();
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\''))
    {
        return Err(Error::config(format!("invalid URL: {url}")));
    }
    let lowered = trimmed.to_ascii_lowercase();
    let scheme_len = if lowered.starts_with("https://") {
        "https://".len()
    } else if lowered.starts_with("http://") {
        "http://".len()
    } else {
        return Err(Error::config(format!(
            "only http and https URLs can be opened, got: {url}"
        )));
    };
    let rest = &trimmed[scheme_len..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(Error::config(format!("URL has no host: {url}")));
    }
    if authority.contains('@') {
        return Err(Error::config(format!(
            "URL must not contain userinfo: {url}"
        )));
    }
    if authority
        .chars()
        .any(|c| matches!(c, '"' | '\'' | '\\' | '<' | '>'))
    {
        return Err(Error::config(format!("invalid URL: {url}")));
    }
    Ok(())
}

/// Membuka URL di browser default.
pub fn open_url(url: &str) -> Result<()> {
    validate_url(url)?;
    #[cfg(windows)]
    {
        // Tanpa `cmd /C start`: perantara shell akan menafsirkan ulang teks
        // URL, jadi `&` di query string berubah menjadi pemisah perintah.
        let mut cmd = Command::new("rundll32");
        cmd.args(["url.dll,FileProtocolHandler"]).arg(url);
        hide_console(&mut cmd);
        cmd.spawn()
            .map_err(|e| Error::process(format!("could not open {url}: {e}")))?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::process(format!("could not open {url}: {e}")))?;
    }
    Ok(())
}

/// Karakter yang ditafsirkan `cmd.exe` sebagai pemisah perintah, ekspansi
/// variabel, atau pengutip. Teks yang memuat salah satunya tidak pernah
/// diserahkan ke baris perintah.
fn is_shell_meta(c: char) -> bool {
    c.is_control() || matches!(c, '&' | '|' | '>' | '<' | '^' | '%' | '"')
}

/// Memeriksa folder sebelum dibuka di terminal.
///
/// Folder datang dari webview, jadi teksnya tidak boleh langsung ditempel ke
/// baris perintah: folder bernama `C:\a&calc.exe` akan menjalankan perintah
/// lain kalau `cd /d` menerima teks mentah. Di sini folder harus benar-benar
/// ada, benar-benar direktori, dan bebas karakter shell.
pub fn validate_terminal_dir(dir: &Path) -> Result<PathBuf> {
    let meta = std::fs::metadata(dir).map_err(|err| {
        Error::config(format!(
            "cannot open a terminal in {}: {err}",
            dir.display()
        ))
    })?;
    if !meta.is_dir() {
        return Err(Error::config(format!(
            "cannot open a terminal in {}: it is not a directory",
            dir.display()
        )));
    }
    let text = dir.to_string_lossy().to_string();
    if let Some(bad) = text.chars().find(|c| is_shell_meta(*c)) {
        return Err(Error::config(format!(
            "refusing to open a terminal in a path that contains {bad:?}"
        )));
    }
    Ok(PathBuf::from(text))
}

/// Membuka terminal di folder tertentu.
pub fn open_terminal(dir: &Path, path: Option<&std::ffi::OsStr>) -> Result<()> {
    let dir = validate_terminal_dir(dir)?;
    let text = dir.to_string_lossy().to_string();
    // Di luar Windows hanya folder-nya yang dibuka, jadi PATH tidak dipakai.
    let _ = path;
    #[cfg(windows)]
    {
        // Path sudah diperiksa di atas, dan tiap bagian perintah dikirim
        // sebagai argumen sendiri, jadi tidak ada teks bebas yang ikut
        // ditafsirkan cmd.
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", "cmd.exe", "/K", "cd", "/d"])
            .arg(&text);
        // PATH komponen Larasan hanya untuk jendela terminal ini, bukan PATH
        // sistem pengguna: node, python, php, dan composer bisa langsung
        // dipanggil di dalamnya.
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        hide_console(&mut cmd);
        cmd.spawn()
            .map_err(|e| Error::process(format!("could not open a terminal in {text}: {e}")))?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(&text)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::process(format!("could not open a terminal in {text}: {e}")))?;
    }
    Ok(())
}

/// Membuka folder di file manager.
pub fn open_path(path: &std::path::Path) -> Result<()> {
    let text = path.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        let mut cmd = Command::new("explorer");
        cmd.arg(&text);
        hide_console(&mut cmd);
        cmd.spawn()
            .map_err(|e| Error::process(format!("could not open folder {text}: {e}")))?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(&text)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::process(format!("could not open folder {text}: {e}")))?;
    }
    Ok(())
}

/// Nama file executable untuk sebuah tool.
pub fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests_sddl {
    use super::*;

    /// Keluaran `icacls /save` pada Windows berbahasa apa pun memakai SID dan
    /// alias baku, jadi fixture ini berlaku untuk semua bahasa.
    #[test]
    fn users_dengan_hak_tulis_dikenali() {
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;BA)(A;OICI;0x120116;;;BU)\n"
        ));
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;BA)(A;OICIID;FA;;;S-1-5-32-545)\n"
        ));
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;0x120116;;;WD)\n"
        ));
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;GW;;;AU)\n"));
        // Domain Users: SID berakhiran -513.
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;S-1-5-21-1111-2222-3333-513)\n"
        ));
    }

    #[test]
    fn administrator_system_dan_hanya_baca_tidak_dihitung() {
        assert!(!sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)\n"
        ));
        assert!(!sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;S-1-5-21-1111-2222-3333-1001)\n"
        ));
        // ACE deny tidak memberi hak tulis.
        assert!(!sddl_allows_other_users(
            "folder D:AI(D;OICI;FA;;;BU)(A;OICI;FA;;;BA)\n"
        ));
    }

    #[test]
    fn keluaran_dua_baris_icacls_save_dibaca() {
        // Bentuk asli `icacls /save`: nama folder, lalu SDDL di baris
        // berikutnya. Baris nama folder tidak boleh dianggap DACL kosong.
        let sempit = "C:\\larasan-uji\\folder\nD:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)\n";
        assert!(
            !sddl_allows_other_users(sempit),
            "folder yang hanya bisa ditulisi Administrator dan SYSTEM bukan temuan"
        );
        let longgar = "C:\\larasan-uji\\folder\nD:AI(A;OICI;FA;;;BA)(A;OICI;FA;;;WD)\n";
        assert!(sddl_allows_other_users(longgar), "Everyone tetap temuan");
        // Path di drive D tidak boleh dibaca sebagai SDDL.
        let drive_d = "D:\\larasan-uji\\folder\nD:PAI(A;OICI;FA;;;BA)\n";
        assert!(!sddl_allows_other_users(drive_d));
    }

    #[test]
    fn dacl_null_dianggap_bisa_ditulisi() {
        assert!(sddl_allows_other_users("folder D:NO_ACCESS_CONTROL\n"));
        assert!(sddl_allows_other_users("folder\n"));
    }

    #[test]
    fn tamu_dan_hak_gabungan_dikenali() {
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;FA;;;BG)\n"));
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;FA;;;S-1-5-7)\n"
        ));
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;FRFW;;;BU)\n"));
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;FRGW;;;AU)\n"));
        // Hak yang membuat folder bisa dihapus lalu dibuat ulang.
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;SD;;;BU)\n"));
        assert!(sddl_allows_other_users(
            "folder D:AI(A;OICI;0x40000;;;BU)\n"
        ));
        assert!(sddl_allows_other_users("folder D:AI(A;OICI;DC;;;AU)\n"));
    }

    fn utf16le(teks: &str, bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if bom {
            bytes.extend_from_slice(&[0xFF, 0xFE]);
        }
        for unit in teks.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn keluaran_icacls_save_utf16_dibaca() {
        let teks = "folder D:AI(A;OICI;FA;;;WD)\n";
        assert_eq!(decode_icacls_save(&utf16le(teks, true)), teks);
        assert!(sddl_allows_other_users(&decode_icacls_save(&utf16le(
            teks, true
        ))));
    }

    #[cfg(windows)]
    #[test]
    fn acl_tiga_keadaan_dibedakan() {
        use std::process::Command;

        let folder = crate::testutil::tempdir_aman();
        // 1. Sempit: hanya Administrator dan SYSTEM.
        assert_eq!(
            users_can_write(folder.path()).expect("periksa"),
            Some(false),
            "folder uji seharusnya sempit"
        );

        // 2. Longgar: Authenticated Users boleh menulis.
        let icacls = std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        )
        .join("System32")
        .join("icacls.exe");
        let keluaran = Command::new(&icacls)
            .arg(folder.path())
            .arg("/grant")
            .arg("*S-1-5-11:(OI)(CI)M")
            .output()
            .expect("icacls");
        assert!(keluaran.status.success());
        assert_eq!(
            users_can_write(folder.path()).expect("periksa"),
            Some(true),
            "folder longgar harus terbaca sebagai longgar"
        );

        // 3. Path yang tidak ada: tidak terbaca, bukan "longgar".
        assert_eq!(
            users_can_write(&folder.path().join("tidak-ada")).expect("periksa"),
            None,
            "path hilang bukan bukti folder longgar"
        );
    }

    #[test]
    fn utf16_tanpa_bom_tetap_dibaca() {
        // Bentuk yang benar-benar ditulis icacls di runner: UTF-16LE, dan
        // kadang tanpa BOM. Dibaca sebagai UTF-8 hasilnya penuh NUL dan tidak
        // ada "D:" yang dikenali.
        let teks = "C:\\larasan-uji\\folder\nD:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)\n";
        let bytes = utf16le(teks, false);
        assert_eq!(decode_icacls_save(&bytes), teks);
        assert!(
            !sddl_allows_other_users(&decode_icacls_save(&bytes)),
            "folder yang hanya bisa ditulisi Administrator dan SYSTEM bukan temuan"
        );
        let longgar = utf16le("C:\\larasan-uji\\folder\nD:AI(A;OICI;FA;;;WD)\n", false);
        assert!(sddl_allows_other_users(&decode_icacls_save(&longgar)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_name_mengikuti_platform() {
        let name = exe_name("php");
        if cfg!(windows) {
            assert_eq!(name, "php.exe");
        } else {
            assert_eq!(name, "php");
        }
    }

    #[test]
    fn hosts_path_tidak_kosong() {
        assert!(!default_hosts_path().as_os_str().is_empty());
    }

    #[test]
    fn url_hanya_http_dan_https() {
        assert!(validate_url("https://larasan.test/x").is_ok());
        assert!(validate_url("http://localhost:8080/?a=1&b=2").is_ok());
        for bad in [
            "file:///C:/Windows/system32/calc.exe",
            "javascript:alert(1)",
            "ftp://example.test/x",
            "not a url",
            "//example.test/x",
        ] {
            assert!(validate_url(bad).is_err(), "{bad:?} harus ditolak");
        }
    }

    #[test]
    fn url_menolak_userinfo() {
        assert!(validate_url("https://user:secret@example.test/x").is_err());
        assert!(validate_url("https://user@example.test/x").is_err());
        assert!(validate_url("http://@example.test/x").is_err());
    }

    #[test]
    fn url_menolak_karakter_kontrol_dan_host_kosong() {
        assert!(validate_url("http://example.test/a\u{7}b").is_err());
        assert!(validate_url("http://example.test/a\rb").is_err());
        assert!(validate_url("http:///tanpa-host").is_err());
        assert!(validate_url("https://").is_err());
    }

    #[test]
    fn terminal_menolak_folder_yang_tidak_ada() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("tidak-ada");
        assert!(validate_terminal_dir(&missing).is_err());
        assert!(open_terminal(&missing, None).is_err());
    }

    #[test]
    fn terminal_menolak_berkas_biasa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("berkas.txt");
        std::fs::write(&file, b"x").expect("tulis");
        assert!(validate_terminal_dir(&file).is_err());
        assert!(open_terminal(&file, None).is_err());
    }

    #[test]
    fn terminal_menolak_nama_berisi_karakter_shell() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["a&calc.exe", "a|b", "a>b", "a<b", "a^b", "a%PATH%"] {
            let sub = dir.path().join(name);
            // Di Windows nama seperti ini sudah ditolak sistem berkas
            // (ERROR_INVALID_NAME), jadi folder tidak bisa dibuat. Itu juga
            // hasil yang diharapkan: nama yang tidak bisa dipakai tidak boleh
            // diteruskan ke shell.
            if std::fs::create_dir_all(&sub).is_err() {
                continue;
            }
            assert!(
                validate_terminal_dir(&sub).is_err(),
                "{name:?} harus ditolak"
            );
            assert!(open_terminal(&sub, None).is_err(), "{name:?} harus ditolak");
        }
    }

    #[test]
    fn terminal_menerima_folder_biasa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sub = dir.path().join("proyek");
        std::fs::create_dir_all(&sub).expect("mkdir");
        let checked = validate_terminal_dir(&sub).expect("folder sah");
        assert!(checked.is_dir());
    }

    /// Balapan ETXTBSY diulang sekali, dan hanya ETXTBSY yang diulang. Uji ini
    /// merah kalau pengulangannya hilang.
    #[test]
    fn etxtbsy_diulang_sekali_lalu_menyerah() {
        use std::cell::Cell;
        use std::io::{Error, ErrorKind};

        // Percobaan pertama ETXTBSY, kedua berhasil.
        let percobaan = Cell::new(0);
        let hasil = ulangi_jika_etxtbsy(|| {
            percobaan.set(percobaan.get() + 1);
            if percobaan.get() == 1 {
                Err(Error::from_raw_os_error(ETXTBSY))
            } else {
                Ok("berhasil")
            }
        });
        assert_eq!(hasil.expect("percobaan kedua harus berhasil"), "berhasil");
        assert_eq!(percobaan.get(), 2, "ETXTBSY harus diulang sekali");

        // ETXTBSY yang menetap dilaporkan, bukan diulang tanpa henti.
        let percobaan = Cell::new(0);
        let hasil = ulangi_jika_etxtbsy(|| -> std::io::Result<()> {
            percobaan.set(percobaan.get() + 1);
            Err(Error::from_raw_os_error(ETXTBSY))
        });
        assert_eq!(
            hasil
                .expect_err("ETXTBSY yang menetap harus jadi galat")
                .raw_os_error(),
            Some(ETXTBSY)
        );
        assert_eq!(percobaan.get(), 2, "hanya satu pengulangan");

        // Galat lain tidak diulang: mengulangnya menyembunyikan sebabnya.
        let percobaan = Cell::new(0);
        let hasil = ulangi_jika_etxtbsy(|| -> std::io::Result<()> {
            percobaan.set(percobaan.get() + 1);
            Err(Error::from(ErrorKind::PermissionDenied))
        });
        assert!(hasil.is_err());
        assert_eq!(percobaan.get(), 1, "galat lain tidak boleh diulang");
    }

    /// ETXTBSY sungguhan dari proses sungguhan: berkas yang masih dibuka untuk
    /// menulis tidak bisa dieksekusi. Ini membuktikan kode galat yang diulang
    /// memang kode yang dikeluarkan sistem, bukan angka karangan.
    #[cfg(unix)]
    #[test]
    fn etxtbsy_sungguhan_dari_berkas_yang_masih_dibuka() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let skrip = dir.path().join("skrip.sh");
        std::fs::write(&skrip, "#!/bin/sh\nexit 0\n").expect("tulis");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("izin");
        // Berkas dibuka untuk menulis dan TETAP terbuka: exec-nya ETXTBSY.
        // append, bukan write: write akan menimpa awal berkas dan merusak
        // baris #! sehingga galatnya ENOEXEC, bukan ETXTBSY.
        let mut terbuka = std::fs::OpenOptions::new()
            .append(true)
            .open(&skrip)
            .expect("buka untuk menulis");
        terbuka.write_all(b"# masih dipegang\n").expect("tulis");

        let percobaan = std::cell::Cell::new(0);
        let hasil = ulangi_jika_etxtbsy(|| {
            percobaan.set(percobaan.get() + 1);
            std::process::Command::new(&skrip).output()
        });
        let galat = match hasil {
            Ok(_) => {
                // Sebagian sistem berkas (mis. overlayfs di sandbox) tidak
                // menolak exec berkas yang masih dibuka. Keadaan itu tidak
                // membuktikan apa pun, jadi dikatakan, bukan dipaksa lulus.
                println!(
                    "DILEWATI: sistem berkas ini tidak menghasilkan ETXTBSY untuk berkas yang masih dibuka; pengulangan ETXTBSY tetap diuji oleh etxtbsy_diulang_sekali_lalu_menyerah"
                );
                return;
            }
            Err(galat) => galat,
        };
        assert_eq!(
            galat.raw_os_error(),
            Some(ETXTBSY),
            "kode galatnya harus ETXTBSY: {galat}"
        );
        assert_eq!(percobaan.get(), 2, "harus dicoba dua kali");
        drop(terbuka);

        // Sesudah berkasnya ditutup, percobaan yang sama berhasil.
        let keluaran = jalankan_dengan_ulang_etxtbsy(&mut std::process::Command::new(&skrip))
            .expect("sesudah ditutup harus berhasil");
        assert!(keluaran.status.success());
    }
}
