//! Membaca dan mengubah `php.ini`: direktif dan ekstensi.

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Extension {
    pub name: String,
    pub enabled: bool,
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with(';')
}

/// Mengubah nilai direktif, atau menambahkannya kalau belum ada. Baris yang
/// dikomentari dibiarkan, dan direktif baru ditulis di bagian akhir supaya
/// nilai yang aktif menang.
pub fn set_directive(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let matches_key = !is_comment(line)
            && trimmed
                .split(|c: char| c == '=' || c.is_whitespace())
                .next()
                .map(|name| name.eq_ignore_ascii_case(key))
                .unwrap_or(false);
        if matches_key && !replaced {
            lines.push(format!("{key} = {value}"));
            replaced = true;
        } else if matches_key {
            // duplikat aktif dibuang supaya nilai tidak ambigu
            continue;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        lines.push(format!("{key} = {value}"));
    }
    let mut joined = lines.join("\n");
    joined.push('\n');
    joined
}

pub fn get_directive(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        if is_comment(line) {
            continue;
        }
        let trimmed = line.trim();
        if let Some((name, value)) = trimmed.split_once('=') {
            if name.trim().eq_ignore_ascii_case(key) {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

pub fn list_extensions(text: &str) -> Vec<Extension> {
    let mut out: Vec<Extension> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let (enabled, rest) = if let Some(rest) = trimmed.strip_prefix(';') {
            (false, rest.trim())
        } else {
            (true, trimmed)
        };
        let lower = rest.to_ascii_lowercase();
        let name = if let Some(value) = lower.strip_prefix("extension=") {
            value.trim().to_string()
        } else if let Some(value) = lower.strip_prefix("zend_extension=") {
            value.trim().to_string()
        } else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        match out.iter_mut().find(|item| item.name == name) {
            Some(existing) => {
                if enabled {
                    existing.enabled = true;
                }
            }
            None => out.push(Extension { name, enabled }),
        }
    }
    out
}

pub fn set_extension(text: &str, name: &str, enabled: bool) -> Result<String> {
    let wanted = name.trim().to_ascii_lowercase();
    let mut lines: Vec<String> = Vec::new();
    let mut handled = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let (is_enabled, rest) = if let Some(rest) = trimmed.strip_prefix(';') {
            (false, rest.trim())
        } else {
            (true, trimmed)
        };
        let rest_lower = rest.to_ascii_lowercase();
        let target = rest_lower
            .strip_prefix("extension=")
            .or_else(|| rest_lower.strip_prefix("zend_extension="));
        match target {
            Some(value) if value.trim() == wanted => {
                if !handled {
                    let prefix = if rest_lower.starts_with("zend_extension=") {
                        "zend_extension"
                    } else {
                        "extension"
                    };
                    if enabled {
                        lines.push(format!("{prefix}={}", value.trim()));
                    } else {
                        lines.push(format!(";{prefix}={}", value.trim()));
                    }
                    handled = true;
                }
                let _ = is_enabled;
            }
            _ => lines.push(line.to_string()),
        }
    }
    if !handled && enabled {
        lines.push(format!("extension={wanted}"));
    }
    let mut joined = lines.join("\n");
    joined.push('\n');
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str =
        "; catatan\nmemory_limit = 128M\nextension=curl\n;extension=gd\nupload_max_filesize = 2M\n";

    #[test]
    fn mengganti_direktif_yang_ada() {
        let result = set_directive(SAMPLE, "memory_limit", "512M");
        assert!(result.contains("memory_limit = 512M"));
        assert!(!result.contains("memory_limit = 128M"));
        assert!(result.contains("upload_max_filesize = 2M"));
    }

    #[test]
    fn menambah_direktif_baru() {
        let result = set_directive(SAMPLE, "max_execution_time", "300");
        assert!(result.contains("max_execution_time = 300"));
    }

    #[test]
    fn direktif_terkomentari_tidak_dianggap_aktif() {
        assert_eq!(
            get_directive(SAMPLE, "memory_limit"),
            Some("128M".to_string())
        );
        assert_eq!(get_directive(";memory_limit = 64M\n", "memory_limit"), None);
    }

    #[test]
    fn daftar_ekstensi_membedakan_aktif_dan_tidak() {
        let list = list_extensions(SAMPLE);
        let curl = list.iter().find(|e| e.name == "curl").expect("curl");
        let gd = list.iter().find(|e| e.name == "gd").expect("gd");
        assert!(curl.enabled);
        assert!(!gd.enabled);
    }

    #[test]
    fn mengaktifkan_dan_menonaktifkan_ekstensi() {
        let aktif = set_extension(SAMPLE, "gd", true).expect("aktifkan");
        assert!(aktif.contains("\nextension=gd") || aktif.contains("extension=gd"));
        let cek = list_extensions(&aktif);
        assert!(cek.iter().find(|e| e.name == "gd").expect("gd").enabled);

        let mati = set_extension(&aktif, "curl", false).expect("matikan");
        let cek2 = list_extensions(&mati);
        assert!(
            !cek2
                .iter()
                .find(|e| e.name == "curl")
                .expect("curl")
                .enabled
        );
    }

    #[test]
    fn ekstensi_baru_ditambahkan_saat_diaktifkan() {
        let result = set_extension(SAMPLE, "intl", true).expect("aktifkan");
        assert!(result.contains("extension=intl"));
    }
}
