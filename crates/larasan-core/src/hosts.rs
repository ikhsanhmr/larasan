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

/// Mengganti blok lama dengan blok baru, atau menambahkannya di akhir file.
/// Kalau `entries` kosong, blok dihapus seluruhnya.
pub fn apply_block(text: &str, entries: &[(String, String)]) -> String {
    let separator = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if entries.is_empty() {
        let stripped = strip_block(text);
        return stripped.replace('\n', separator);
    }

    let block = render_block(entries);
    let mut lines: Vec<String> = Vec::new();
    let mut inside = false;
    let mut inserted = false;

    for line in text.lines() {
        let bare = line.trim_end_matches('\r');
        if is_marker(bare, BEGIN) {
            inside = true;
            if !inserted {
                lines.extend(block.lines().map(|item| item.to_string()));
                inserted = true;
            }
            continue;
        }
        if inside && is_marker(bare, END) {
            inside = false;
            continue;
        }
        if inside {
            continue;
        }
        lines.push(bare.to_string());
    }

    if !inserted {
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
    }

    let mut joined = lines.join(separator);
    joined.push_str(separator);
    joined
}

/// Membuang blok terkelola, menyisakan baris pengguna apa adanya.
pub fn strip_block(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if is_marker(line, BEGIN) {
            inside = true;
            continue;
        }
        if inside && is_marker(line, END) {
            inside = false;
            continue;
        }
        if inside {
            continue;
        }
        lines.push(line);
    }
    let mut joined = lines.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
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
pub fn sync_file(path: &Path, entries: &[(String, String)]) -> Result<bool> {
    let original = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(Error::io(path, err)),
    };

    let updated = apply_block(&original, entries);
    if updated == original {
        return Ok(false);
    }

    if !original.is_empty() {
        let backup = backup_path(path);
        std::fs::write(&backup, &original).map_err(|e| Error::io(&backup, e))?;
    }

    match std::fs::write(path, &updated) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            Err(Error::ElevationRequired(format!(
                "hosts file {} cannot be written without Administrator rights",
                path.display()
            )))
        }
        Err(err) => Err(Error::io(path, err)),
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
        assert!(sync_file(
            &path,
            &[("127.0.0.1".to_string(), "lain.test".to_string())]
        )
        .expect("sync kedua"));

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
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().to_string())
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

        let asli = std::fs::metadata(dir.path()).expect("metadata").permissions();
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
