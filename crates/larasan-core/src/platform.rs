//! Pembungkus hal-hal khusus sistem operasi.
//!
//! Semua pemanggilan Windows diisolasi di sini supaya sisa kode tetap bisa
//! dites di Linux (CI menjalankan tes yang sama di Ubuntu dan Windows).

use std::path::PathBuf;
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
pub fn validate_url(url: &str) -> Result<()> {
    let lowered = url.trim().to_ascii_lowercase();
    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        if url
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
        {
            return Err(Error::config(format!("invalid URL: {url}")));
        }
        Ok(())
    } else {
        Err(Error::config(format!(
            "only http and https URLs can be opened, got: {url}"
        )))
    }
}

/// Membuka URL di browser default.
pub fn open_url(url: &str) -> Result<()> {
    validate_url(url)?;
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", ""]).arg(url);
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

/// Membuka terminal di folder tertentu.
pub fn open_terminal(dir: &std::path::Path) -> Result<()> {
    let text = dir.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "cmd.exe", "/K"])
            .arg(format!("cd /d {text}"));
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
}
