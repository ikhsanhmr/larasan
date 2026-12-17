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
        let (name, command) = line.split_once(':').ok_or_else(|| {
            Error::config(format!(
                "Procfile baris {} tidak berformat 'nama: perintah'",
                index + 1
            ))
        })?;
        let name = name.trim();
        let command = command.trim();
        if name.is_empty() || command.is_empty() {
            return Err(Error::config(format!(
                "Procfile baris {} punya nama atau perintah kosong",
                index + 1
            )));
        }
        if entries.iter().any(|e: &ProcfileEntry| e.name == name) {
            return Err(Error::config(format!(
                "Procfile punya nama service ganda: {name}"
            )));
        }
        entries.push(ProcfileEntry {
            name: name.to_string(),
            command: command.to_string(),
        });
    }
    Ok(entries)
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
            "tanda kutip tidak ditutup di perintah: {command}"
        )));
    }
    if has_content || !current.is_empty() {
        parts.push(current);
    }

    let mut iter = parts.into_iter();
    let program = iter
        .next()
        .ok_or_else(|| Error::config("perintah kosong".to_string()))?;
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
    fn baris_tanpa_titik_dua_ditolak() {
        assert!(parse("web node server.js").is_err());
    }

    #[test]
    fn nama_ganda_ditolak() {
        assert!(parse("web: satu\nweb: dua\n").is_err());
    }

    #[test]
    fn split_command_menghormati_kutip() {
        let (program, args) = split_command("php -S \"localhost:8000\" -t .").expect("split");
        assert_eq!(program, "php");
        assert_eq!(args, vec!["-S", "localhost:8000", "-t", "."]);
    }

    #[test]
    fn split_command_kutip_tidak_ditutup() {
        assert!(split_command("php \"tidak ditutup").is_err());
    }
}
