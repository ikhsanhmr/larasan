//! Share ke internet lewat ngrok.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;

pub fn token_path(layout: &Layout) -> PathBuf {
    layout.secrets().join("ngrok.authtoken")
}

/// Menyimpan authtoken dan membatasi siapa yang boleh membacanya.
///
/// Di Unix izinnya 0600. Di Windows ACL folder diwarisi apa adanya, jadi ACL
/// diperketat eksplisit dengan `icacls`: hanya pengguna saat ini dan
/// Administrator yang boleh membaca.
pub fn save_token(layout: &Layout, token: &str) -> Result<PathBuf> {
    let token = token.trim();
    if token.is_empty() {
        return Err(Error::config("ngrok authtoken is empty"));
    }
    let dir = layout.secrets();
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    let path = token_path(layout);
    std::fs::write(&path, token).map_err(|e| Error::io(&path, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        restrict_acl(&path)?;
    }
    Ok(path)
}

/// Mencabut warisan ACL dan hanya menyisakan pengguna saat ini, SYSTEM, dan
/// Administrator. Kalau `icacls` gagal, berkasnya dihapus lagi: lebih baik
/// token tidak tersimpan daripada tersimpan tanpa proteksi.
#[cfg(windows)]
fn restrict_acl(path: &Path) -> Result<()> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.is_empty() {
        let _ = std::fs::remove_file(path);
        return Err(Error::config(
            "could not determine the current Windows user for the ngrok token ACL".to_string(),
        ));
    }
    let status = std::process::Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("{user}:F"))
        .args(["/grant:r", "SYSTEM:F", "/grant:r", "Administrators:F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|err| Error::process(format!("could not run icacls: {err}")))?;
    if !status.success() {
        let _ = std::fs::remove_file(path);
        return Err(Error::process(format!(
            "icacls failed ({status}), the ngrok token was not stored"
        )));
    }
    Ok(())
}

pub fn load_token(layout: &Layout) -> Option<String> {
    std::fs::read_to_string(token_path(layout))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

pub fn has_token(layout: &Layout) -> bool {
    load_token(layout).is_some()
}

pub fn clear_token(layout: &Layout) -> Result<()> {
    let path = token_path(layout);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Error::io(&path, err)),
    }
}

pub fn plan(ngrok_exe: &Path, port: u16, domain: Option<&str>) -> Result<Vec<String>> {
    if !ngrok_exe.exists() {
        return Err(Error::process(format!(
            "ngrok is not installed ({} is missing)",
            ngrok_exe.display()
        )));
    }
    let mut args = vec![
        ngrok_exe.to_string_lossy().to_string(),
        "http".to_string(),
        port.to_string(),
        "--log".to_string(),
        "stdout".to_string(),
        "--log-format".to_string(),
        "json".to_string(),
    ];
    if let Some(domain) = domain {
        args.push(format!("--domain={domain}"));
    }
    Ok(args)
}

/// Mengambil URL publik dari satu baris log JSON ngrok.
pub fn parse_public_url(line: &str) -> Option<String> {
    let marker = "\"url\":\"";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    let url = &rest[..end];
    if url.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

pub fn ngrok_exe(layout: &Layout, version: &str) -> PathBuf {
    layout
        .component_version_dir("ngrok", version)
        .join(platform::exe_name("ngrok"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_disimpan_dan_dibaca() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        assert!(!has_token(&layout));
        save_token(&layout, "  abc123  ").expect("simpan");
        assert_eq!(load_token(&layout).as_deref(), Some("abc123"));
        clear_token(&layout).expect("hapus");
        assert!(!has_token(&layout));
    }

    #[test]
    fn token_kosong_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        assert!(save_token(&layout, "   ").is_err());
    }

    #[test]
    fn rencana_tunnel_memakai_port() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("ngrok.exe");
        std::fs::write(&exe, "x").expect("tulis");
        let args = plan(&exe, 80, None).expect("plan");
        assert!(args.contains(&"80".to_string()));
        assert!(args.contains(&"http".to_string()));
    }

    #[test]
    fn url_publik_dibaca_dari_log() {
        let line = r#"{"t":"2026-12-17T21:00:00Z","msg":"started tunnel","url":"https://abc123.ngrok-free.app"}"#;
        assert_eq!(
            parse_public_url(line).as_deref(),
            Some("https://abc123.ngrok-free.app")
        );
        assert_eq!(parse_public_url("{\"t\":\"x\"}"), None);
    }
}
