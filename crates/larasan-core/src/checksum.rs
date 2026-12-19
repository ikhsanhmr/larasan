//! Verifikasi SHA-256.
//!
//! Larasan tidak menyimpan angka checksum yang diketik tangan di dalam kode.
//! Checksum selalu dibaca dari berkas resmi milik vendor (misalnya
//! `SHASUMS256.txt` atau `<file>.sha256`) pada saat pemasangan, lewat HTTPS.
//! Kalau vendor tidak menyediakan berkas checksum, komponen itu ditolak
//! sampai pengguna mengisi checksum-nya sendiri. Ini disengaja: checksum yang
//! dikarang di kode lebih berbahaya daripada tidak ada checksum, karena
//! memberi rasa aman yang salah.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

pub fn sha256_file(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|e| Error::io(path, e))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|e| Error::io(path, e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// SHA-256 dari isi yang belum menjadi berkas, mis. arsip di dalam uji.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Memeriksa file terhadap checksum yang diharapkan (hex, huruf besar/kecil
/// sama-sama diterima).
pub fn verify_file(path: &Path, expected: &str) -> Result<()> {
    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(Error::ChecksumMismatch {
            file: path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string()),
            expected: expected.trim().to_string(),
            actual,
        })
    }
}

/// Mengambil checksum dari isi berkas resmi vendor.
///
/// Mendukung dua bentuk yang umum:
/// - `<64 hex>  nama-file.zip` (format `sha256sum`)
/// - `<64 hex>` saja (satu checksum untuk satu file)
///
/// Kalau `file_name` diberikan, baris yang menyebut nama file itu yang
/// dipakai. Kalau tidak ada baris yang cocok, dianggap bukan checksum untuk
/// file tersebut.
pub fn parse_manifest(text: &str, file_name: Option<&str>) -> Option<String> {
    let mut fallback: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        if !is_sha256(hash) {
            continue;
        }
        let rest: String = parts.collect::<Vec<_>>().join(" ");
        let rest = rest.trim_start_matches('*');
        if let Some(wanted) = file_name {
            if rest.is_empty() {
                if fallback.is_none() {
                    fallback = Some(hash.to_ascii_lowercase());
                }
                continue;
            }
            let candidate = rest.rsplit('/').next().unwrap_or(rest);
            if candidate == wanted {
                return Some(hash.to_ascii_lowercase());
            }
        } else {
            return Some(hash.to_ascii_lowercase());
        }
    }
    fallback
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_file_benar_lolos() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("contoh.txt");
        std::fs::write(&path, "halo larasan").expect("tulis");

        // sha256 dari "halo larasan"
        let expected = sha256_file(&path).expect("hash");
        verify_file(&path, &expected).expect("must match");
        verify_file(&path, &expected.to_uppercase()).expect("uppercase must match too");
    }

    #[test]
    fn checksum_salah_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("contoh.txt");
        std::fs::write(&path, "halo larasan").expect("tulis");
        let result = verify_file(&path, &"0".repeat(64));
        assert!(matches!(result, Err(Error::ChecksumMismatch { .. })));
    }

    #[test]
    fn parse_manifest_format_sha256sum() {
        let text = "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999  nginx-1.29.0.zip\n1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff  lain.zip\n";
        let hash = parse_manifest(text, Some("nginx-1.29.0.zip")).expect("ketemu");
        assert!(hash.starts_with("aaaabbbb"));
        assert_eq!(parse_manifest(text, Some("missing.zip")), None);
    }

    #[test]
    fn parse_manifest_satu_checksum_saja() {
        let text =
            "564e8ef1c09f08d3e3244b652e61379ee5153a8ea014debce0490ac9f81ec8de  composer.phar\n";
        let hash = parse_manifest(text, None).expect("ketemu");
        assert_eq!(hash.len(), 64);
    }

    #[test]
    fn parse_manifest_menolak_teks_bukan_checksum() {
        assert_eq!(parse_manifest("<html>404</html>", None), None);
        assert_eq!(parse_manifest("", None), None);
    }
}
