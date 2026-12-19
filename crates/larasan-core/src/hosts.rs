//! Blok terkelola di file hosts sistem.
//!
//! Larasan hanya menyentuh baris di antara penanda BEGIN dan END. Baris lain
//! milik pengguna dan tidak pernah diubah. Sebelum menulis, file hosts selalu
//! dicadangkan.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

pub const BEGIN: &str = "# >>> larasan: blok otomatis, jangan diedit manual >>>";
pub const END: &str = "# <<< larasan: akhir blok otomatis <<<";

pub fn render_block(entries: &[(String, String)]) -> String {
    let mut out = String::new();
    out.push_str(BEGIN);
    out.push('\n');
    for (ip, host) in entries {
        out.push_str(ip);
        out.push('\t');
        out.push_str(host);
        out.push('\n');
    }
    out.push_str(END);
    out.push('\n');
    out
}

fn is_marker(line: &str, marker: &str) -> bool {
    line.trim_end_matches('\r').trim() == marker
}

/// Membuang blok terkelola dari daftar baris. Blok yang tidak punya END hanya
/// kehilangan baris BEGIN-nya: tanpa END tidak ada cara membedakan baris
/// Larasan dari baris pengguna, jadi baris pengguna tidak boleh ikut hilang.
fn strip_lines<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if is_marker(lines[index], BEGIN) {
            let mut akhir = None;
            for (offset, line) in lines.iter().enumerate().skip(index + 1) {
                if is_marker(line, END) {
                    akhir = Some(offset);
                    break;
                }
                if is_marker(line, BEGIN) {
                    break;
                }
            }
            match akhir {
                Some(akhir) => index = akhir + 1,
                None => index += 1,
            }
            continue;
        }
        out.push(lines[index]);
        index += 1;
    }
    out
}

/// Mengganti blok lama dengan blok baru, atau menambahkannya di akhir file.
/// Kalau `entries` kosong, blok dihapus seluruhnya.
pub fn apply_block(text: &str, entries: &[(String, String)]) -> String {
    let separator = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mentah: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut lines: Vec<String> = strip_lines(&mentah)
        .into_iter()
        .map(|line| line.to_string())
        .collect();

    if entries.is_empty() {
        let mut joined = lines.join(separator);
        if !joined.is_empty() {
            joined.push_str(separator);
        }
        return joined;
    }

    let block = render_block(entries);
    while lines
        .last()
        .map(|item| item.trim().is_empty())
        .unwrap_or(false)
    {
        lines.pop();
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.extend(block.lines().map(|item| item.to_string()));

    let mut joined = lines.join(separator);
    joined.push_str(separator);
    joined
}

/// Membuang blok terkelola, menyisakan baris pengguna apa adanya.
pub fn strip_block(text: &str) -> String {
    let mentah: Vec<&str> = text.lines().collect();
    let lines = strip_lines(&mentah);
    let mut joined = lines.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// Baris milik pengguna yang menunjuk hostname yang sama dengan entri Larasan.
///
/// Baris di luar blok terkelola tidak pernah diubah Larasan. Tetapi kalau
/// baris itu memetakan `blog.test` ke alamat lain, situs Larasan bisa terbuka
/// di tempat yang salah atau tidak terbuka sama sekali, dan penyebabnya tidak
/// terlihat dari aplikasi. Karena itu baris seperti itu dilaporkan, bukan
/// dihapus.
pub fn conflicting_lines(text: &str, entries: &[(String, String)]) -> Vec<String> {
    let milik_kita: Vec<String> = entries
        .iter()
        .map(|(_, host)| host.to_ascii_lowercase())
        .collect();
    let mentah: Vec<&str> = text.lines().collect();
    let sisa = strip_lines(&mentah);
    let mut temuan = Vec::new();
    for baris in sisa {
        let bersih = baris.trim();
        if bersih.is_empty() || bersih.starts_with('#') {
            continue;
        }
        let mut bagian = bersih.split_whitespace();
        let Some(alamat) = bagian.next() else {
            continue;
        };
        // Komentar di ujung baris bukan bagian dari daftar host.
        for host in bagian {
            if host.starts_with('#') {
                break;
            }
            if milik_kita
                .iter()
                .any(|kita| host.to_ascii_lowercase() == *kita)
            {
                temuan.push(format!("{alamat} {host}"));
            }
        }
    }
    temuan
}

/// Membaca pasangan ip/host dari blok terkelola.
pub fn parse_block(text: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if is_marker(line, BEGIN) {
            inside = true;
            continue;
        }
        if inside && is_marker(line, END) {
            break;
        }
        if !inside {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(ip), Some(host)) = (parts.next(), parts.next()) {
            entries.push((ip.to_string(), host.to_string()));
        }
    }
    entries
}

pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".larasan.bak");
    path.with_file_name(name)
}

/// Menulis file hosts kalau isinya berubah. Mengembalikan true kalau ada
/// perubahan yang benar-benar ditulis.
///
/// Berkas dibaca sebagai BYTE, bukan teks: hosts Windows sering berisi byte
/// ANSI (mis. 0xE9 di komentar) kalau pernah disunting alat lama, dan membaca
/// sebagai UTF-8 membuat seluruh fitur hosts gagal dengan pesan teknis. Baris
/// di luar blok terkelola ditulis kembali byte-per-byte, jadi encoding dan
/// akhir baris berkas pengguna tidak pernah berubah.
pub fn sync_file(path: &Path, entries: &[(String, String)]) -> Result<bool> {
    let original: Vec<u8> = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(Error::io(path, err)),
    };

    let updated = apply_block_bytes(&original, entries);
    if updated == original {
        return Ok(false);
    }

    // Cadangan sekali sebelum perubahan pertama: kalau cadangan ditulis ulang
    // setiap kali, isi asli hosts hilang pada perubahan kedua.
    if !original.is_empty() {
        let backup = backup_path(path);
        if !backup.exists() {
            std::fs::write(&backup, &original).map_err(|err| elevation(path, err))?;
        }
    }

    // Tulis lewat berkas sementara lalu rename, supaya hosts tidak pernah
    // setengah tertulis kalau proses berhenti di tengah.
    crate::paths::write_atomic(path, &updated).map_err(|err| elevation_error(path, err))?;
    Ok(true)
}

/// Apakah satu baris (termasuk akhir barisnya) kosong.
fn baris_kosong(baris: &[u8]) -> bool {
    let isi = baris
        .strip_suffix(b"\n")
        .unwrap_or(baris)
        .strip_suffix(b"\r")
        .unwrap_or_else(|| baris.strip_suffix(b"\n").unwrap_or(baris));
    isi.iter().all(|b| *b == b' ' || *b == b'\t' || *b == b'\r')
}

fn penanda_cocok(baris: &[u8], penanda: &str) -> bool {
    // Penanda ditulis Larasan sendiri dan seluruhnya ASCII; perbandingan
    // dilakukan tanpa mengubah byte lain di berkas.
    let tanpa_akhir = baris
        .strip_suffix(b"\n")
        .unwrap_or(baris)
        .strip_suffix(b"\r")
        .unwrap_or_else(|| baris.strip_suffix(b"\n").unwrap_or(baris));
    let teks = String::from_utf8_lossy(tanpa_akhir);
    teks.trim() == penanda
}

fn render_block_bytes(entries: &[(String, String)], nl: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(BEGIN.as_bytes());
    out.extend_from_slice(nl);
    for (ip, host) in entries {
        out.extend_from_slice(ip.as_bytes());
        out.push(b'\t');
        out.extend_from_slice(host.as_bytes());
        out.extend_from_slice(nl);
    }
    out.extend_from_slice(END.as_bytes());
    out.extend_from_slice(nl);
    out
}

/// Versi byte dari `apply_block`: hanya baris di antara penanda yang diganti,
/// semua byte lain dipertahankan apa adanya.
pub fn apply_block_bytes(original: &[u8], entries: &[(String, String)]) -> Vec<u8> {
    let crlf = original.windows(2).any(|jendela| jendela == b"\r\n");
    let nl: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    // Pisahkan baris tanpa kehilangan satu byte pun (akhir baris ikut disimpan).
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut mulai = 0usize;
    for (posisi, byte) in original.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&original[mulai..posisi + 1]);
            mulai = posisi + 1;
        }
    }
    if mulai < original.len() {
        lines.push(&original[mulai..]);
    }

    let mut sisa: Vec<&[u8]> = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        if penanda_cocok(lines[index], BEGIN) {
            let mut akhir = None;
            for (offset, baris) in lines.iter().enumerate().skip(index + 1) {
                if penanda_cocok(baris, END) {
                    akhir = Some(offset);
                    break;
                }
                if penanda_cocok(baris, BEGIN) {
                    break;
                }
            }
            match akhir {
                Some(akhir) => {
                    // Baris kosong pemisah sebelum blok ikut dibuang, supaya
                    // berkas kembali persis seperti sebelum blok ditulis.
                    if sisa
                        .last()
                        .map(|baris| baris_kosong(baris))
                        .unwrap_or(false)
                    {
                        sisa.pop();
                    }
                    index = akhir + 1;
                }
                // Tanpa END, hanya baris BEGIN yang hilang: baris pengguna
                // tidak boleh ikut terbuang.
                None => index += 1,
            }
            continue;
        }
        sisa.push(lines[index]);
        index += 1;
    }

    if entries.is_empty() {
        let mut out: Vec<u8> = Vec::new();
        for baris in sisa {
            out.extend_from_slice(baris);
        }
        return out;
    }

    while sisa
        .last()
        .map(|baris| baris_kosong(baris))
        .unwrap_or(false)
    {
        sisa.pop();
    }
    let mut out: Vec<u8> = Vec::new();
    for baris in &sisa {
        out.extend_from_slice(baris);
    }
    if !out.is_empty() {
        if !out.ends_with(b"\n") {
            out.extend_from_slice(nl);
        }
        out.extend_from_slice(nl);
    }
    out.extend_from_slice(&render_block_bytes(entries, nl));
    out
}

fn elevation(path: &Path, err: std::io::Error) -> Error {
    if err.kind() == ErrorKind::PermissionDenied {
        Error::ElevationRequired(format!(
            "hosts file {} cannot be written without Administrator rights",
            path.display()
        ))
    } else {
        Error::io(path, err)
    }
}

fn elevation_error(path: &Path, err: Error) -> Error {
    match err {
        Error::Io { source, .. } if source.kind() == ErrorKind::PermissionDenied => {
            elevation(path, source)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<(String, String)> {
        vec![
            ("127.0.0.1".to_string(), "blog.test".to_string()),
            ("127.0.0.1".to_string(), "toko.test".to_string()),
        ]
    }

    #[test]
    fn menambah_blok_ke_file_kosong() {
        let result = apply_block("", &entries());
        assert!(result.contains(BEGIN));
        assert!(result.contains("127.0.0.1\tblog.test"));
        assert!(result.contains(END));
        assert_eq!(parse_block(&result).len(), 2);
    }

    #[test]
    fn baris_pengguna_tidak_hilang() {
        let existing = "127.0.0.1 localhost\n10.0.0.5 nas.local\n";
        let result = apply_block(existing, &entries());
        assert!(result.contains("127.0.0.1 localhost"));
        assert!(result.contains("10.0.0.5 nas.local"));
        assert_eq!(parse_block(&result).len(), 2);
    }

    #[test]
    fn baris_pengguna_untuk_host_yang_sama_dilaporkan() {
        // B-10: baris di luar blok tidak diubah, tetapi harus terlihat.
        let existing = "127.0.0.1 localhost\n10.0.0.5 blog.test # dari aplikasi lain\n# blog.test di komentar\n";
        let temuan = conflicting_lines(existing, &entries());
        assert_eq!(temuan, vec!["10.0.0.5 blog.test".to_string()]);
    }

    #[test]
    fn blok_terkelola_sendiri_bukan_temuan() {
        let teks = apply_block("127.0.0.1 localhost\n", &entries());
        assert!(
            conflicting_lines(&teks, &entries()).is_empty(),
            "entri di dalam blok terkelola bukan konflik"
        );
    }

    #[test]
    fn host_lain_di_luar_blok_bukan_temuan() {
        let teks = "10.0.0.5 nas.local\n";
        assert!(conflicting_lines(teks, &entries()).is_empty());
    }

    #[test]
    fn mengganti_blok_lama_tidak_menggandakan() {
        let first = apply_block("127.0.0.1 localhost\n", &entries());
        let second = apply_block(&first, &[("127.0.0.1".into(), "baru.test".into())]);
        assert_eq!(second.matches(BEGIN).count(), 1);
        assert_eq!(second.matches(END).count(), 1);
        let parsed = parse_block(&second);
        assert_eq!(
            parsed,
            vec![("127.0.0.1".to_string(), "baru.test".to_string())]
        );
        assert!(second.contains("127.0.0.1 localhost"));
    }

    #[test]
    fn menghapus_blok_menyisakan_sisanya() {
        let existing = "127.0.0.1 localhost\n";
        let with_block = apply_block(existing, &entries());
        let stripped = strip_block(&with_block);
        assert!(!stripped.contains(BEGIN));
        assert!(stripped.contains("127.0.0.1 localhost"));
        assert!(parse_block(&stripped).is_empty());
    }

    #[test]
    fn crlf_dipertahankan() {
        let existing = "127.0.0.1 localhost\r\n";
        let result = apply_block(existing, &entries());
        assert!(result.contains("\r\n"));
        assert!(!result.contains("\n\n"));
    }

    #[test]
    fn sync_file_mencadangkan_dan_idempoten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");

        assert!(sync_file(&path, &entries()).expect("sync pertama"));
        assert!(backup_path(&path).exists());
        assert!(!sync_file(&path, &entries()).expect("sync kedua"));
    }

    #[test]
    fn blok_tanpa_end_tidak_menghapus_baris_pengguna() {
        let existing = format!(
            "127.0.0.1 localhost\n{BEGIN}\n127.0.0.1 blog.test\n10.0.0.5 nas.local\n# catatan pengguna\n"
        );
        let result = apply_block(&existing, &entries());
        assert!(
            result.contains("10.0.0.5 nas.local"),
            "baris pengguna di bawah blok tanpa END tidak boleh hilang: {result}"
        );
        assert!(result.contains("# catatan pengguna"));
        assert!(result.contains("127.0.0.1 localhost"));
        assert_eq!(result.matches(BEGIN).count(), 1);
        assert_eq!(result.matches(END).count(), 1);
    }

    #[test]
    fn strip_block_tanpa_end_mempertahankan_baris_pengguna() {
        let existing = format!("{BEGIN}\n127.0.0.1 blog.test\n10.0.0.5 nas.local\n");
        let stripped = strip_block(&existing);
        assert!(!stripped.contains(BEGIN));
        assert!(
            stripped.contains("10.0.0.5 nas.local"),
            "baris pengguna tidak boleh hilang: {stripped}"
        );
    }

    #[test]
    fn sync_file_mencadangkan_sekali_sebelum_perubahan_pertama() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        let asli = "127.0.0.1 localhost\n";
        std::fs::write(&path, asli).expect("tulis");

        assert!(sync_file(&path, &entries()).expect("sync pertama"));
        assert!(
            sync_file(&path, &[("127.0.0.1".to_string(), "lain.test".to_string())])
                .expect("sync kedua")
        );

        let cadangan = std::fs::read_to_string(backup_path(&path)).expect("baca cadangan");
        assert_eq!(
            cadangan, asli,
            "cadangan harus tetap berisi isi asli, bukan hasil antara"
        );
    }

    #[test]
    fn sync_file_tidak_meninggalkan_berkas_sementara() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");
        sync_file(&path, &entries()).expect("sync");

        let mut nama: Vec<String> = std::fs::read_dir(dir.path())
            .expect("baca")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        nama.sort();
        assert_eq!(
            nama,
            vec!["hosts".to_string(), "hosts.larasan.bak".to_string()],
            "hanya hosts dan cadangannya yang boleh tertinggal"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sync_file_tanpa_izin_mengembalikan_elevation_required() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");

        let asli = std::fs::metadata(dir.path())
            .expect("metadata")
            .permissions();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555))
            .expect("chmod");
        let result = sync_file(&path, &entries());
        std::fs::set_permissions(dir.path(), asli).expect("chmod balik");

        assert!(
            matches!(result, Err(Error::ElevationRequired(_))),
            "penolakan izin harus menjadi ElevationRequired, bukan Io: {result:?}"
        );
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert_eq!(isi, "127.0.0.1 localhost\n", "hosts tidak boleh berubah");
    }
}
