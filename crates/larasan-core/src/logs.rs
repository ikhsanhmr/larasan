//! Membaca ekor file log tanpa memuat seluruh file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::{Error, Result};

/// Mengembalikan maksimal `max_lines` baris terakhir dari sebuah file.
pub fn tail(path: &Path, max_lines: usize) -> Result<Vec<String>> {
    let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
    let size = file.metadata().map_err(|e| Error::io(path, e))?.len();
    if size == 0 {
        return Ok(Vec::new());
    }

    let chunk_size: u64 = 8 * 1024;
    // Batas keras: berkas tanpa newline (log biner atau satu baris raksasa)
    // tidak boleh menarik seluruh isi ke memori.
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let mut position = size;
    let mut collected: Vec<u8> = Vec::new();
    let mut newlines = 0usize;

    while position > 0 && newlines <= max_lines && (collected.len() as u64) < MAX_BYTES {
        let read_size = chunk_size.min(position);
        position -= read_size;
        file.seek(SeekFrom::Start(position))
            .map_err(|e| Error::io(path, e))?;
        let mut buffer = vec![0u8; read_size as usize];
        let read = file.read(&mut buffer).map_err(|e| Error::io(path, e))?;
        buffer.truncate(read);
        newlines += count_newlines(&buffer);
        // Blok baru ditambahkan di depan, lalu digabung sekali per blok
        // (bukan penyalinan kuadratik dari seluruh buffer).
        buffer.extend_from_slice(&collected);
        collected = buffer;
    }

    let text = String::from_utf8_lossy(&collected).to_string();
    let mut lines: Vec<String> = text.lines().map(|line| line.to_string()).collect();
    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    Ok(lines)
}

fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|byte| **byte == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_mengambil_baris_terakhir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.log");
        std::fs::write(&path, "satu\ndua\ntiga\nempat\n").expect("tulis");

        let lines = tail(&path, 2).expect("tail");
        assert_eq!(lines, vec!["tiga".to_string(), "empat".to_string()]);
    }

    #[test]
    fn tail_file_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("kosong.log");
        std::fs::write(&path, "").expect("tulis");
        assert!(tail(&path, 10).expect("tail").is_empty());
    }

    #[test]
    fn tail_lebih_banyak_dari_isi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("kecil.log");
        std::fs::write(&path, "a\nb\n").expect("tulis");
        assert_eq!(tail(&path, 50).expect("tail").len(), 2);
    }

    #[test]
    fn tail_file_hilang_memberi_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(tail(&dir.path().join("missing.log"), 5).is_err());
    }
}
