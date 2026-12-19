//! Pemeriksaan port dan pencarian pemilik port.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

/// Keadaan sebuah port, dibedakan supaya pesan galatnya benar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortState {
    Free,
    InUse,
    /// Bind ditolak karena hak akses (port < 1024 tanpa Administrator/root).
    NeedsPrivilege,
}

/// Memeriksa port. Kegagalan bind karena izin tidak otomatis berarti "butuh
/// Administrator": di Windows WSAEACCES (10013) muncul untuk dua keadaan,
/// port yang butuh hak DAN port yang sudah dipegang socket lain dengan
/// SO_EXCLUSIVEADDRUSE (mis. http.sys milik IIS). Pemilik port diperiksa lebih
/// dulu, dan NeedsPrivilege hanya dipakai kalau tidak ada pemilik yang bisa
/// ditemukan.
pub fn state(port: u16) -> PortState {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            drop(listener);
            PortState::Free
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            if port_owner(port).is_some() || is_listening(port) {
                PortState::InUse
            } else {
                PortState::NeedsPrivilege
            }
        }
        Err(_) => PortState::InUse,
    }
}

/// True kalau port bisa di-bind di 127.0.0.1 (artinya belum dipakai).
pub fn is_free(port: u16) -> bool {
    state(port) == PortState::Free
}

/// True kalau ada yang menerima koneksi di port tersebut.
pub fn is_listening(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

pub fn wait_until_listening(port: u16, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if is_listening(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

pub fn wait_until_free(port: u16, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if is_free(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

/// PID pemilik port, kalau bisa diketahui. Dipakai untuk pesan error yang
/// berguna ("port 3306 dipakai PID 1234"), bukan untuk menghentikan proses
/// orang lain tanpa izin.
pub fn port_owner(port: u16) -> Option<u32> {
    let text = listen_table()?;
    parse_owner(&text, port)
}

fn listen_table() -> Option<String> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("netstat");
        cmd.args(["-ano", "-p", "tcp"]);
        crate::platform::hide_console(&mut cmd);
        let out = cmd.output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("ss");
        cmd.args(["-ltnp"]);
        let out = cmd.output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

/// Membaca tabel socket dari `netstat -ano` (Windows) atau `ss -ltnp` (Linux).
pub fn parse_owner(text: &str, port: u16) -> Option<u32> {
    let suffix = format!(":{port}");
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // Hanya baris yang benar-benar mendengarkan di port itu. Kolom alamat
        // tujuan (Foreign/Peer) juga bisa berakhiran ":<port>" pada koneksi
        // keluar, dan PID di baris itu milik klien, bukan pemilik port: pesan
        // galatnya akan menunjuk program yang salah.
        let lokal = if tokens
            .first()
            .map(|token| token.eq_ignore_ascii_case("LISTEN"))
            .unwrap_or(false)
        {
            // ss -ltnp: State Recv-Q Send-Q Local:Port Peer:Port Process
            tokens.get(3).copied()
        } else if tokens
            .iter()
            .any(|token| token.eq_ignore_ascii_case("LISTENING"))
        {
            // netstat -ano: Proto Local Foreign State PID
            tokens.get(1).copied()
        } else {
            None
        };
        let Some(lokal) = lokal else {
            continue;
        };
        if !lokal.ends_with(&suffix) {
            continue;
        }
        if let Some(idx) = line.find("pid=") {
            let digits: String = line[idx + 4..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(pid) = digits.parse::<u32>() {
                return Some(pid);
            }
        }
        if let Some(last) = tokens.last() {
            if let Ok(pid) = last.parse::<u32>() {
                return Some(pid);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_yang_dipakai_dikenali_sebagai_in_use() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        assert_eq!(state(port), PortState::InUse);
        drop(listener);
        assert_eq!(state(port), PortState::Free);
    }

    #[test]
    fn port_yang_dipakai_tidak_dianggap_bebas() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        assert!(!is_free(port));
        assert!(is_listening(port));
    }

    #[test]
    fn port_yang_baru_dilepas_jadi_bebas() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        assert!(wait_until_free(port, Duration::from_secs(2)));
    }

    #[test]
    fn parse_owner_netstat_windows() {
        let text = "Active Connections\n\n  Proto  Local Address          Foreign Address        State           PID\n  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       4321\n  TCP    127.0.0.1:5432         0.0.0.0:0              LISTENING       998\n";
        assert_eq!(parse_owner(text, 8080), Some(4321));
        assert_eq!(parse_owner(text, 5432), Some(998));
        assert_eq!(parse_owner(text, 9999), None);
    }

    #[test]
    fn parse_owner_ss_linux() {
        let text = "State  Recv-Q Send-Q Local Address:Port Peer Address:Port Process\nLISTEN 0      511          0.0.0.0:8080      0.0.0.0:*     users:((\"nginx\",pid=1234,fd=6))\n";
        assert_eq!(parse_owner(text, 8080), Some(1234));
    }

    /// Baris koneksi keluar (ESTABLISHED) menyebut port tujuan di kolom
    /// Foreign Address. Port itu bukan milik proses klien, jadi PID-nya tidak
    /// boleh dilaporkan sebagai pemilik port: pesan galatnya akan menunjuk
    /// program yang salah.
    #[test]
    fn parse_owner_mengabaikan_koneksi_keluar() {
        let text = "Active Connections\n\n  Proto  Local Address          Foreign Address        State           PID\n  TCP    127.0.0.1:52000        127.0.0.1:8080         ESTABLISHED     5555\n  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       4321\n";
        assert_eq!(
            parse_owner(text, 8080),
            Some(4321),
            "pemilik port adalah pendengar, bukan klien yang terhubung ke sana"
        );
    }

    /// Port yang hanya muncul sebagai tujuan koneksi tidak punya pemilik yang
    /// bisa dilaporkan.
    #[test]
    fn parse_owner_tanpa_baris_listening_tidak_menebak() {
        let text = "  TCP    127.0.0.1:52000        127.0.0.1:8080         ESTABLISHED     5555\n";
        assert_eq!(parse_owner(text, 8080), None);
    }
}
