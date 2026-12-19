//! Share ke internet lewat ngrok.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;

/// Variabel lingkungan yang dibaca ngrok untuk authtoken. Token dikirim lewat
/// environment supaya tidak terbaca di daftar proses.
pub const AUTHTOKEN_ENV: &str = "NGROK_AUTHTOKEN";
/// Level log ngrok. `warn` menahan baris per permintaan (path dan query
/// string) yang dulu ikut tertulis ke berkas log yang bisa dibuka dari UI.
pub const LOG_LEVEL: &str = "warn";
/// Alamat API lokal ngrok (web inspection interface).
pub const API_ADDR: &str = "127.0.0.1:4040";

pub fn token_path(layout: &Layout) -> PathBuf {
    layout.secrets().join("ngrok.authtoken")
}

/// Menyimpan authtoken dan membatasi siapa yang boleh membacanya.
///
/// Proteksi dipasang sebelum token ditulis: di Unix berkas dibuat dengan mode
/// 0600, di Windows ACL diperketat dulu baru isinya ditulis. Kalau proteksinya
/// gagal, berkas tidak pernah berisi token.
pub fn save_token(layout: &Layout, token: &str) -> Result<PathBuf> {
    let token = token.trim();
    if token.is_empty() {
        return Err(Error::config("ngrok authtoken is empty"));
    }
    let dir = layout.secrets();
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    let path = token_path(layout);
    let mut file = create_private(&path)?;
    file.write_all(token.as_bytes())
        .map_err(|e| Error::io(&path, e))?;
    file.sync_all().map_err(|e| Error::io(&path, e))?;
    Ok(path)
}

/// Membuat berkas kosong yang hanya boleh dibaca pengguna saat ini, lalu
/// mengembalikan handle tulisnya.
fn create_private(path: &Path) -> Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| Error::io(path, e))?;
        // mode() hanya berlaku untuk berkas baru; berkas yang sudah ada
        // diperketat di sini, tetap sebelum isinya ditulis.
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| Error::io(path, e))?;
        Ok(file)
    }
    #[cfg(windows)]
    {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|e| Error::io(path, e))?;
        // ACL dipasang sebelum satu byte token pun ditulis.
        restrict_acl(path)?;
        Ok(file)
    }
}

/// Mencabut warisan ACL dan hanya menyisakan pengguna saat ini, SYSTEM, dan
/// Administrator. Kalau `icacls` gagal, berkasnya dihapus lagi: lebih baik
/// token tidak tersimpan daripada tersimpan tanpa proteksi. Pemanggilan
/// `icacls` sendiri ada di `crate::secret` supaya alamatnya mutlak, bukan
/// diambil dari PATH.
#[cfg(windows)]
fn restrict_acl(path: &Path) -> Result<()> {
    if let Err(err) = crate::secret::restrict_acl(path) {
        let _ = std::fs::remove_file(path);
        return Err(err);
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

/// Perintah ngrok siap jalan: program, argumen, dan environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NgrokCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Menyiapkan perintah ngrok lengkap dengan authtoken lewat environment.
/// Ini yang dipakai saat benar-benar menjalankan ngrok.
pub fn command(
    layout: &Layout,
    ngrok_exe: &Path,
    port: u16,
    domain: Option<&str>,
) -> Result<NgrokCommand> {
    command_dengan_host(layout, ngrok_exe, port, domain, None)
}

/// Sama seperti [`command`], dengan host header yang dipakai ngrok.
///
/// Satu tunnel menunjuk ke port HTTP, dan port itu melayani semua situs. Tanpa
/// host header, permintaan dari internet sampai sebagai permintaan untuk
/// `127.0.0.1`, sehingga Apache menjawab dengan situs pertama, bukan situs yang
/// ingin dibuka. `--host-header=<situs>` membuat ngrok mengirim nama host situs
/// itu, jadi tautan publiknya benar-benar menunjuk situs tersebut.
pub fn command_dengan_host(
    layout: &Layout,
    ngrok_exe: &Path,
    port: u16,
    domain: Option<&str>,
    host_header: Option<&str>,
) -> Result<NgrokCommand> {
    if !ngrok_exe.exists() {
        return Err(Error::process(format!(
            "ngrok is not installed ({} is missing)",
            ngrok_exe.display()
        )));
    }
    let env = match load_token(layout) {
        Some(token) => vec![(AUTHTOKEN_ENV.to_string(), token)],
        None => Vec::new(),
    };
    Ok(NgrokCommand {
        program: ngrok_exe.to_string_lossy().to_string(),
        args: args_for(port, domain, host_header),
        env,
    })
}

/// Hanya program dan argumen, tanpa authtoken: ngrok akan ditolak server.
/// Pakai [`command`] untuk menjalankannya.
pub fn plan(ngrok_exe: &Path, port: u16, domain: Option<&str>) -> Result<Vec<String>> {
    plan_dengan_host(ngrok_exe, port, domain, None)
}

/// Sama seperti [`plan`], dengan host header untuk tunnel satu situs.
pub fn plan_dengan_host(
    ngrok_exe: &Path,
    port: u16,
    domain: Option<&str>,
    host_header: Option<&str>,
) -> Result<Vec<String>> {
    if !ngrok_exe.exists() {
        return Err(Error::process(format!(
            "ngrok is not installed ({} is missing)",
            ngrok_exe.display()
        )));
    }
    let mut args = vec![ngrok_exe.to_string_lossy().to_string()];
    args.extend(args_for(port, domain, host_header));
    Ok(args)
}

fn args_for(port: u16, domain: Option<&str>, host_header: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "http".to_string(),
        port.to_string(),
        "--log".to_string(),
        "stdout".to_string(),
        "--log-format".to_string(),
        "json".to_string(),
        "--log-level".to_string(),
        LOG_LEVEL.to_string(),
    ];
    if let Some(domain) = domain {
        args.push(format!("--domain={domain}"));
    }
    if let Some(host) = host_header.map(str::trim).filter(|host| !host.is_empty()) {
        args.push(format!("--host-header={host}"));
    }
    args
}

/// Menyensor authtoken dari teks yang akan dicatat.
///
/// ngrok bisa menggemakan token di keluarannya saat menolak, dan log Larasan
/// dibaca pengguna. Token yang tersimpan di berkas dibaca di sini, lalu setiap
/// kemunculannya di teks diganti penanda. Teks tanpa token tidak berubah.
pub fn sensor_token(layout: &Layout, teks: &str) -> String {
    let Some(token) = load_token(layout) else {
        return teks.to_string();
    };
    let token = token.trim();
    if token.len() < 8 {
        return teks.to_string();
    }
    teks.replace(token, "[ngrok token hidden]")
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

/// URL publik dari API lokal ngrok.
///
/// Log tidak lagi memuat baris tunnel pada level `warn`, jadi URL dibaca dari
/// `http://127.0.0.1:4040/api/endpoints`, dengan `/api/tunnels` sebagai
/// cadangan untuk versi yang belum punya endpoint itu.
pub fn public_url_from_api(addr: &str) -> Result<Option<String>> {
    let endpoints = http_get(addr, "/api/endpoints")?;
    if let Some(url) = first_https_url(&endpoints, "endpoints", "url") {
        return Ok(Some(url));
    }
    let tunnels = http_get(addr, "/api/tunnels")?;
    Ok(first_https_url(&tunnels, "tunnels", "public_url"))
}

fn http_get(addr: &str, path: &str) -> Result<String> {
    let socket = addr
        .to_socket_addrs()
        .map_err(|err| {
            Error::process(format!(
                "cannot resolve the ngrok API address {addr}: {err}"
            ))
        })?
        .next()
        .ok_or_else(|| Error::process(format!("cannot resolve the ngrok API address {addr}")))?;
    let mut stream =
        TcpStream::connect_timeout(&socket, Duration::from_secs(2)).map_err(|err| {
            Error::process(format!("the ngrok API is not reachable at {addr}: {err}"))
        })?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|err| Error::process(format!("cannot send a request to the ngrok API: {err}")))?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|err| Error::process(format!("cannot read the ngrok API response: {err}")))?;
    Ok(response)
}

fn first_https_url(response: &str, list_key: &str, url_key: &str) -> Option<String> {
    let body = response.split("\r\n\r\n").nth(1)?;
    let value: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    value.get(list_key)?.as_array()?.iter().find_map(|item| {
        item.get(url_key)?
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string)
    })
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

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn log_ngrok_tidak_mencatat_permintaan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("ngrok.exe");
        std::fs::write(&exe, "x").expect("tulis");
        let args = plan(&exe, 8080, None).expect("plan");
        let level = args
            .iter()
            .position(|arg| arg == "--log-level")
            .and_then(|index| args.get(index + 1).cloned());
        assert_eq!(
            level.as_deref(),
            Some("warn"),
            "log ngrok harus level warn, dapat: {args:?}"
        );
    }

    #[test]
    fn token_dikirim_lewat_environment_bukan_argumen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let exe = dir.path().join("ngrok.exe");
        std::fs::write(&exe, "x").expect("tulis");
        save_token(&layout, "tok_abc123").expect("simpan");

        let command = command(&layout, &exe, 8080, None).expect("command");
        assert_eq!(command.program, exe.to_string_lossy().to_string());
        assert!(
            command
                .env
                .iter()
                .any(|(key, value)| key == AUTHTOKEN_ENV && value == "tok_abc123"),
            "token harus ikut lewat environment: {:?}",
            command.env
        );
        assert!(
            !command.args.iter().any(|arg| arg.contains("tok_abc123")),
            "token tidak boleh ada di argumen: {:?}",
            command.args
        );
        assert!(!command.args.iter().any(|arg| arg == "--authtoken"));
    }

    #[test]
    fn tanpa_token_tidak_ada_environment_authtoken() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let exe = dir.path().join("ngrok.exe");
        std::fs::write(&exe, "x").expect("tulis");
        let command = command(&layout, &exe, 8080, None).expect("command");
        assert!(command.env.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn berkas_token_privat_sejak_dibuat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        save_token(&layout, "tok_abc123").expect("simpan");
        let mode = std::fs::metadata(token_path(&layout))
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn berkas_token_lama_diperketat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        std::fs::create_dir_all(layout.secrets()).expect("dir");
        let path = token_path(&layout);
        std::fs::write(&path, "lama").expect("tulis");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");

        save_token(&layout, "baru").expect("simpan");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn url_publik_dibaca_dari_api_lokal() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 512];
                let _ = stream.read(&mut buffer);
                let body = r#"{"endpoints":[{"name":"command_line","url":"https://abc123.ngrok-free.app"}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let url = public_url_from_api(&addr).expect("api");
        server.join().expect("thread");
        assert_eq!(url.as_deref(), Some("https://abc123.ngrok-free.app"));
    }

    #[test]
    fn api_tanpa_tunnel_berarti_none() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = std::thread::spawn(move || {
            for body in [r#"{"endpoints":[]}"#, r#"{"tunnels":[]}"#] {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buffer = [0u8; 512];
                    let _ = stream.read(&mut buffer);
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            }
        });

        let url = public_url_from_api(&addr).expect("api");
        server.join().expect("thread");
        assert!(url.is_none());
    }
    #[test]
    fn token_disensor_dari_teks_yang_dicatat() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        save_token(&layout, "2abcDEF1234567890token").expect("simpan token");
        let teks = "ERR_NGROK_105 authtoken 2abcDEF1234567890token is invalid";
        let hasil = sensor_token(&layout, teks);
        assert!(!hasil.contains("2abcDEF1234567890token"), "{hasil}");
        assert!(hasil.contains("[ngrok token hidden]"), "{hasil}");
        assert!(
            hasil.contains("ERR_NGROK_105"),
            "sebabnya tetap terbaca: {hasil}"
        );

        // Tanpa token tersimpan, teks tidak berubah.
        let dir2 = crate::testutil::tempdir_aman();
        let layout2 = Layout::new(dir2.path());
        layout2.ensure().expect("layout");
        assert_eq!(sensor_token(&layout2, "tidak ada token"), "tidak ada token");
    }
}
