//! Membaca `Procfile` untuk service kustom.
//!
//! Format: satu baris per service, `nama: perintah`. Baris kosong dan baris
//! yang diawali `#` diabaikan.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcfileEntry {
    pub name: String,
    pub command: String,
}

pub fn parse(text: &str) -> Result<Vec<ProcfileEntry>> {
    let mut entries = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if tanpa_nama(line) {
            return Err(Error::config(format!(
                "Procfile line {} has no service name. Write it as 'name: command', for example 'web: {line}'",
                index + 1
            )));
        }
        let (name, command) = line.split_once(':').ok_or_else(|| {
            Error::config(format!(
                "Procfile line {} is not in the form 'name: command'",
                index + 1
            ))
        })?;
        let name = name.trim();
        let command = command.trim();
        if name.is_empty() || command.is_empty() {
            return Err(Error::config(format!(
                "Procfile line {} has an empty name or command",
                index + 1
            )));
        }
        validate_service_name(name)
            .map_err(|err| Error::config(format!("Procfile line {}: {err}", index + 1)))?;
        // Nama berkas di Windows tidak peduli huruf besar/kecil, jadi dua
        // layanan "Web" dan "web" akan memakai berkas log dan pid yang sama.
        if entries
            .iter()
            .any(|e: &ProcfileEntry| e.name.eq_ignore_ascii_case(name))
        {
            return Err(Error::config(format!(
                "Procfile has a duplicate service name: {name}"
            )));
        }
        entries.push(ProcfileEntry {
            name: name.to_string(),
            command: command.to_string(),
        });
    }
    Ok(entries)
}

/// Apakah baris ini lupa menulis nama layanan.
///
/// `C:\php\php.exe -S localhost:8000` tidak punya nama. Tanpa pemeriksaan
/// ini baris itu terbaca sebagai layanan bernama "C" dengan perintah
/// `\php\php.exe -S localhost:8000`, dan galat yang muncul tidak menjelaskan
/// salah tulisnya.
fn tanpa_nama(line: &str) -> bool {
    let Some((depan, belakang)) = line.split_once(':') else {
        return false;
    };
    let depan = depan.trim();
    if depan.contains('/') || depan.contains('\\') {
        return true;
    }
    // Huruf drive Windows: satu huruf, titik dua, lalu pemisah path.
    depan.len() == 1
        && depan.chars().all(|huruf| huruf.is_ascii_alphabetic())
        && belakang.starts_with('\\')
}

/// Nama service dari `Procfile` dipakai sebagai id service dan bagian nama
/// berkas. Tanda `:` di dalamnya membuat berkas berubah menjadi alternate data
/// stream di NTFS (`situs:web` bukan berkas, melainkan stream `web` pada
/// `situs`), dan pemisah path atau nama perangkat membuat id yang sama
/// menunjuk tempat lain.
pub fn validate_service_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(Error::config("service name must not be empty"));
    }
    if name.len() > 64 {
        return Err(Error::config(format!(
            "service name '{name}' is longer than 64 characters"
        )));
    }
    let terlarang = name.chars().any(|huruf| {
        huruf.is_control() || matches!(huruf, ':' | '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|')
    });
    if terlarang {
        return Err(Error::config(format!(
            "service name '{name}' may not contain ':', path separators, or the other characters Windows forbids in file names"
        )));
    }
    if name == "." || name == ".." || name.trim() != name {
        return Err(Error::config(format!(
            "service name '{name}' must not be '.' or '..' and must not start or end with a space"
        )));
    }
    let dasar = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let perangkat = matches!(dasar.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (dasar.len() == 4
            && (dasar.starts_with("COM") || dasar.starts_with("LPT"))
            && dasar.as_bytes()[3].is_ascii_digit());
    if perangkat {
        return Err(Error::config(format!(
            "service name '{name}' is a reserved Windows device name"
        )));
    }
    Ok(())
}

/// Memecah perintah menjadi program dan argumen. Kutip tunggal dan ganda
/// didukung untuk argumen yang berisi spasi.
pub fn split_command(command: &str) -> Result<(String, Vec<String>)> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_content = false;

    for ch in command.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                has_content = true;
            }
            None if ch.is_whitespace() => {
                if has_content || !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                    has_content = false;
                }
            }
            None => {
                current.push(ch);
                has_content = true;
            }
        }
    }
    if quote.is_some() {
        return Err(Error::config(format!(
            "unterminated quote in command: {command}"
        )));
    }
    if has_content || !current.is_empty() {
        parts.push(current);
    }

    let mut iter = parts.into_iter();
    let program = iter
        .next()
        .ok_or_else(|| Error::config("empty command".to_string()))?;
    Ok((program, iter.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membaca_procfile_sederhana() {
        let text = "# komentar\nweb: node server.js\nqueue: php artisan queue:work\n";
        let entries = parse(text).expect("parse");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "web");
        assert_eq!(entries[0].command, "node server.js");
        assert_eq!(entries[1].command, "php artisan queue:work");
    }

    #[test]
    fn nama_ganda_tanpa_peduli_huruf_besar_kecil_ditolak() {
        // Windows tidak membedakan huruf besar/kecil di nama berkas, jadi
        // "Web" dan "web" akan memakai berkas log dan pid yang sama.
        let pesan = parse("Web: node a.js\nweb: node b.js\n")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("duplicate service name"), "{pesan}");
    }

    #[test]
    fn baris_tanpa_nama_layanan_ditolak_dengan_jelas() {
        // Tanpa pemeriksaan ini baris tersebut menjadi layanan bernama "C".
        let pesan = parse("C:\\php\\php.exe -S localhost:8000\n")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("has no service name"), "{pesan}");
        assert!(pesan.contains("name: command"), "{pesan}");

        // Perintah yang memang memuat path tetap diterima.
        let entries = parse("web: C:\\php\\php.exe -S localhost:8000\n").expect("baris sah");
        assert_eq!(entries[0].name, "web");
    }

    #[test]
    fn baris_tanpa_titik_dua_ditolak() {
        assert!(parse("web node server.js").is_err());
    }

    #[test]
    fn nama_ganda_ditolak() {
        assert!(parse("web: satu\nweb: dua\n").is_err());
    }

    #[test]
    fn nama_service_yang_berbahaya_ditolak() {
        // B-30: ':' membuat berkas jadi alternate data stream di NTFS.
        // Lewat `parse`, titik dua pertama selalu jadi pemisah, jadi nama
        // bertitik dua diuji langsung di validasi nama.
        assert!(
            validate_service_name("web:1").is_err(),
            "titik dua = ADS NTFS"
        );
        // Nama di-trim lebih dulu oleh `parse`, jadi spasi di ujung bukan uji
        // yang sah di sini; `validate_service_name` mengujinya langsung.
        assert!(
            validate_service_name(" web").is_err(),
            "spasi di ujung ditolak"
        );
        for buruk in ["a/b", "a\\b", "CON", "nul.txt", ".."] {
            assert!(
                parse(&format!("{buruk}: node server.js\n")).is_err(),
                "nama {buruk:?} harus ditolak"
            );
        }
        let sah = parse("web-1: node server.js\n").expect("nama biasa tetap sah");
        assert_eq!(sah[0].name, "web-1");
    }

    #[test]
    fn split_command_menghormati_kutip() {
        let (program, args) = split_command("php -S \"localhost:8000\" -t .").expect("split");
        assert_eq!(program, "php");
        assert_eq!(args, vec!["-S", "localhost:8000", "-t", "."]);
    }

    #[test]
    fn split_command_kutip_tidak_ditutup() {
        assert!(split_command("php \"not closed").is_err());
    }
}
