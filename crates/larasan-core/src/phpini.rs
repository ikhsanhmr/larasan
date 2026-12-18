//! Membaca dan mengubah `php.ini`: direktif dan ekstensi.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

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
/// Key harus nama direktif biasa, dan value tidak boleh memuat baris baru:
/// keduanya bisa menulis baris tambahan ke php.ini.
pub fn validate_directive(key: &str, value: &str) -> Result<()> {
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return Err(Error::config(format!(
            "invalid php.ini directive name: {key}"
        )));
    }
    if value.contains('\n') || value.contains('\r') {
        return Err(Error::config(
            "a php.ini value must not contain a line break".to_string(),
        ));
    }
    Ok(())
}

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

/// Nama ekstensi PHP yang sah: huruf, angka, garis bawah, titik, dan tanda
/// hubung, tanpa pemisah path dan tanpa `..`. Nama ini ditulis ke baris
/// `extension=` di php.ini, jadi baris baru dan `;` juga ditolak.
pub fn validate_extension_name(name: &str) -> Result<String> {
    let trimmed = name.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(Error::config(
            "php extension name must not be empty".to_string(),
        ));
    }
    if trimmed.len() > 64 {
        return Err(Error::config(format!(
            "php extension name '{name}' is longer than 64 characters"
        )));
    }
    let chars_ok = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    let edges_ok = !trimmed.starts_with('.')
        && !trimmed.starts_with('-')
        && !trimmed.ends_with('.')
        && !trimmed.ends_with('-');
    if !chars_ok || !edges_ok || trimmed.contains("..") {
        return Err(Error::config(format!(
            "php extension name '{name}' may only contain letters, digits, underscores, dots and hyphens"
        )));
    }
    Ok(trimmed)
}

pub fn set_extension(text: &str, name: &str, enabled: bool) -> Result<String> {
    let wanted = validate_extension_name(name)?;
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
    use super::validate_directive;

    #[test]
    fn direktif_dengan_baris_baru_ditolak() {
        assert!(validate_directive("memory_limit", "256M\nauto_prepend_file=/tmp/x.php").is_err());
        assert!(validate_directive("memory_limit", "256M\r\nallow_url_include=1").is_err());
        assert!(validate_directive("memory_limit", "256M").is_ok());
    }

    #[test]
    fn nama_direktif_aneh_ditolak() {
        assert!(validate_directive("memory limit", "256M").is_err());
        assert!(validate_directive("", "1").is_err());
        assert!(validate_directive("x\nallow_url_include", "1").is_err());
        assert!(validate_directive("opcache.enable", "1").is_ok());
    }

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

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn nama_ekstensi_tidak_valid_ditolak() {
        let ini = ";extension=curl\n";
        for bad in [
            "../../evil",
            "curl\nallow_url_include=1",
            "",
            "a;b",
            "x=y",
            "..",
            "curl/../x",
            "curl x",
        ] {
            assert!(
                set_extension(ini, bad, true).is_err(),
                "nama {bad:?} harus ditolak"
            );
        }
    }

    #[test]
    fn nama_ekstensi_sah_diterima() {
        let ini = ";extension=curl\n";
        let out = set_extension(ini, "curl", true).expect("curl");
        assert!(out.contains("extension=curl"));
        assert!(set_extension(ini, "pdo_mysql", true).is_ok());
        assert!(set_extension(ini, "php_curl.dll", true).is_ok());
        assert!(set_extension(ini, "opcache", false).is_ok());
    }
}
