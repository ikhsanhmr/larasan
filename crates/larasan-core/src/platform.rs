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
    let mut cmd = Command::new("net");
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
#[cfg(windows)]
pub fn users_can_write(path: &Path) -> Result<bool> {
    let icacls = {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        PathBuf::from(root).join("System32").join("icacls.exe")
    };
    let mut command = Command::new(&icacls);
    command
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    hide_console(&mut command);
    let output = command.output().map_err(|err| {
        Error::process(format!(
            "could not run {} to read the folder permissions: {err}",
            icacls.display()
        ))
    })?;
    if !output.status.success() {
        return Err(Error::process(format!(
            "icacls could not read the permissions of {} (exit {})",
            path.display(),
            output.status
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(icacls_grants_write_to_other_users(&text))
}

/// Versi Unix: kepemilikan folder diperiksa di tempat lain, dan model izinnya
/// berbeda, jadi penjaga ini tidak berlaku.
#[cfg(not(windows))]
pub fn users_can_write(_path: &Path) -> Result<bool> {
    Ok(false)
}

/// Membaca keluaran `icacls` dan menjawab apakah ada grup pengguna biasa yang
/// mendapat hak tulis.
///
/// Baris berbentuk `BUILTIN\\Users:(OI)(CI)(RX)` atau `Everyone:(F)`. Hak
/// yang dianggap berbahaya: F (penuh), M (ubah), W (tulis), dan turunannya
/// WD/AD/DC. Grup yang diperiksa: Everyone, Users, Authenticated Users
/// (beserta SID-nya).
pub fn icacls_grants_write_to_other_users(text: &str) -> bool {
    const GRUP: [&str; 6] = [
        "everyone",
        "builtin\\users",
        "\\users",
        "authenticated users",
        "s-1-1-0",
        "s-1-5-32-545",
    ];
    for baris in text.lines() {
        // Nama berkas di depan baris bisa memuat titik dua (D:), jadi yang
        // dipakai pemisah terakhir sebelum daftar hak.
        let Some((nama, hak)) = baris.rsplit_once(':') else {
            continue;
        };
        let nama = nama.trim().to_lowercase();
        let grup = GRUP
            .iter()
            .any(|pola| nama == *pola || nama.ends_with(pola));
        if !grup {
            continue;
        }
        let hak = hak.to_uppercase();
        let menulis = ["(F)", "(M)", "(W)", "(WD)", "(AD)", "(DC)", "(GA)"]
            .iter()
            .any(|izin| hak.contains(izin));
        if menulis {
            return true;
        }
    }
    false
}

/// Nama executable dari sebuah PID, dipakai untuk memastikan proses yang
/// dibunuh memang proses komponen ini dan bukan PID yang sudah dipakai ulang.
#[cfg(windows)]
pub fn process_name(pid: u32) -> Option<String> {
    let filter = format!("PID eq {pid}");
    let output = Command::new("tasklist")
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

/// Apakah sebuah PID masih dipakai proses yang hidup.
///
/// Dipakai oleh kunci satu instance dan oleh pemeriksaan proses sisa: berkas
/// PID yang menunjuk proses mati tidak boleh dianggap sebagai service yang
/// masih berjalan.
#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    pid != 0 && process_name(pid).is_some()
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

/// Menghentikan proses beserta anak-anaknya. Di Windows memakai
/// `taskkill /T /F` supaya Apache/MySQL tidak meninggalkan proses yatim.
pub fn kill_tree(pid: u32) -> Result<()> {
    let pid_text = pid.to_string();
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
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
pub fn open_terminal(dir: &Path) -> Result<()> {
    let dir = validate_terminal_dir(dir)?;
    let text = dir.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        // Path sudah diperiksa di atas, dan tiap bagian perintah dikirim
        // sebagai argumen sendiri, jadi tidak ada teks bebas yang ikut
        // ditafsirkan cmd.
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", "cmd.exe", "/K", "cd", "/d"])
            .arg(&text);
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
mod tests_icacls {
    use super::*;

    #[test]
    fn users_dengan_hak_penuh_dikenali() {
        let teks = "C:\\Larasan BUILTIN\\Administrators:(OI)(CI)(F)\n                  BUILTIN\\Users:(OI)(CI)(RX)\n";
        assert!(
            !icacls_grants_write_to_other_users(teks),
            "Users hanya baca"
        );

        let teks = "C:\\Larasan BUILTIN\\Users:(OI)(CI)(F)\n";
        assert!(icacls_grants_write_to_other_users(teks));
    }

    #[test]
    fn everyone_dan_authenticated_users_dikenali() {
        assert!(icacls_grants_write_to_other_users(
            "D:\\portable Everyone:(OI)(CI)(M)\n"
        ));
        assert!(icacls_grants_write_to_other_users(
            "D:\\portable NT AUTHORITY\\Authenticated Users:(W)\n"
        ));
        assert!(icacls_grants_write_to_other_users(
            "D:\\portable S-1-5-32-545:(OI)(CI)(IO)(M)\n"
        ));
    }

    #[test]
    fn administrator_dan_pemilik_tidak_dihitung() {
        let teks = "C:\\Larasan BUILTIN\\Administrators:(F)\n                  NT AUTHORITY\\SYSTEM:(F)\n                  DESKTOP\\ikhsan:(F)\n";
        assert!(!icacls_grants_write_to_other_users(teks));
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
        assert!(open_terminal(&missing).is_err());
    }

    #[test]
    fn terminal_menolak_berkas_biasa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("berkas.txt");
        std::fs::write(&file, b"x").expect("tulis");
        assert!(validate_terminal_dir(&file).is_err());
        assert!(open_terminal(&file).is_err());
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
            assert!(open_terminal(&sub).is_err(), "{name:?} harus ditolak");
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
}
