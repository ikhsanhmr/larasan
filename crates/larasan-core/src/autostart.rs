//! Apakah Larasan ikut dijalankan saat pengguna masuk.
//!
//! Modul ini hanya mengurus autostart aplikasi. Ini berbeda dari
//! `Settings::autostart_on_launch`, yang mengurus apakah
//! *service* (Apache, PHP, MariaDB) dinyalakan saat aplikasi dibuka. Yang ini
//! mengurus apakah *aplikasinya* dijalankan otomatis oleh sistem.
//!
//! Windows memakai kunci Run milik pengguna (HKCU), jadi tidak perlu hak
//! Administrator dan tidak mengubah apa pun untuk pengguna lain. macOS memakai
//! LaunchAgent di folder pengguna. `reg.exe` dipakai langsung supaya tidak ada
//! dependensi baru hanya untuk satu kunci registry.

/// Nama entri autostart di registry Windows.
#[cfg(windows)]
const NAMA: &str = "Larasan";

/// Lokasi entri Run di registry Windows.
#[cfg(windows)]
const KUNCI_RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// Label LaunchAgent macOS. Juga dipakai saat menyusun isi plist di tes.
const LABEL: &str = "com.larasan.app";

/// Apakah autostart sedang aktif, dibaca dari sistem (bukan dari state).
#[cfg(windows)]
pub fn enabled() -> bool {
    let keluaran = std::process::Command::new("reg")
        .arg("query")
        .arg(KUNCI_RUN)
        .arg("/v")
        .arg(NAMA)
        .output();
    match keluaran {
        Ok(output) => {
            output.status.success()
                && parse_reg_query(&String::from_utf8_lossy(&output.stdout)).is_some()
        }
        Err(_) => false,
    }
}

/// Menyalakan atau mematikan autostart, lalu mengembalikan keadaan sebenarnya
/// sesudah ditulis. Kalau registry menolak, hasilnya `Err`.
#[cfg(windows)]
pub fn set(enabled: bool) -> Result<bool, String> {
    let exe = exe_path()?;
    let output = if enabled {
        std::process::Command::new("reg")
            .arg("add")
            .arg(KUNCI_RUN)
            .arg("/v")
            .arg(NAMA)
            .arg("/t")
            .arg("REG_SZ")
            .arg("/d")
            .arg(&exe)
            .arg("/f")
            .output()
    } else {
        std::process::Command::new("reg")
            .arg("delete")
            .arg(KUNCI_RUN)
            .arg("/v")
            .arg(NAMA)
            .arg("/f")
            .output()
    }
    .map_err(|err| format!("could not run reg.exe: {err}"))?;

    if !output.status.success() {
        let pesan = String::from_utf8_lossy(&output.stderr).trim().to_string();
        // Menghapus entri yang memang tidak ada bukan kegagalan.
        if !enabled && !pesan.is_empty() {
            return Ok(self::enabled());
        }
        return Err(format!(
            "Windows refused to change the autostart entry: {}",
            if pesan.is_empty() {
                format!("reg.exe exited with {}", output.status)
            } else {
                pesan
            }
        ));
    }
    Ok(self::enabled())
}

#[cfg(target_os = "macos")]
pub fn enabled() -> bool {
    plist_path().map(|path| path.is_file()).unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn set(enabled: bool) -> Result<bool, String> {
    let path = plist_path().ok_or_else(|| "the home folder is unknown".to_string())?;
    if enabled {
        let exe = exe_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        std::fs::write(&path, plist_untuk(&exe))
            .map_err(|err| format!("could not write {}: {err}", path.display()))?;
    } else if path.is_file() {
        std::fs::remove_file(&path)
            .map_err(|err| format!("could not remove {}: {err}", path.display()))?;
    }
    Ok(self::enabled())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn enabled() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn set(_enabled: bool) -> Result<bool, String> {
    Err("Autostart is only implemented for Windows and macOS.".to_string())
}

/// Apa yang harus dilakukan pada entri autostart saat aplikasi dibuka.
///
/// Murni, tanpa menyentuh registry, supaya tiga keadaan yang penting bisa diuji
/// tanpa Windows: state lama tanpa catatan dan autostart menyala, state lama
/// tanpa catatan dan autostart mati, dan state baru yang sudah punya catatan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TindakanAutostart {
    /// State lama belum menyimpan niat pengguna. Simpan keadaan sebenarnya
    /// yang dibaca dari registry, jangan menganggapnya mati.
    SimpanKeadaan(bool),
    /// Pengguna pernah menyalakan autostart, tetapi entri di registry hilang
    /// (uninstaller versi lama menghapusnya). Pasang ulang.
    PasangUlang,
    /// Tidak ada yang perlu dilakukan.
    TidakAda,
}

pub fn putuskan_autostart(tercatat: Option<bool>, registry_aktif: bool) -> TindakanAutostart {
    match tercatat {
        None => TindakanAutostart::SimpanKeadaan(registry_aktif),
        Some(true) if !registry_aktif => TindakanAutostart::PasangUlang,
        // Sudah cocok, atau pengguna memang mematikannya: jangan sentuh apa pun.
        _ => TindakanAutostart::TidakAda,
    }
}

/// Jalur executable Larasan sekarang.
pub fn exe_path() -> Result<String, String> {
    std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .map_err(|err| format!("could not find the Larasan executable: {err}"))
}

#[cfg(target_os = "macos")]
fn plist_path() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|home| {
            home.join("Library")
                .join("LaunchAgents")
                .join(format!("{LABEL}.plist"))
        })
}

/// Membaca jalur executable dari keluaran `reg query`.
///
/// Bentuk barisnya: `    Larasan    REG_SZ    C:\Program Files\Larasan\larasan.exe`
/// dengan pemisah beberapa spasi. Nama entri bisa memuat spasi, jadi yang
/// diambil adalah bagian sesudah `REG_SZ`.
pub fn parse_reg_query(keluaran: &str) -> Option<String> {
    for baris in keluaran.lines() {
        let baris = baris.trim();
        if baris.is_empty() {
            continue;
        }
        if let Some((_, nilai)) = baris.split_once("REG_SZ") {
            let nilai = nilai.trim();
            if !nilai.is_empty() {
                return Some(nilai.to_string());
            }
        }
    }
    None
}

/// Isi LaunchAgent macOS untuk satu executable.
pub fn plist_untuk(exe: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key><string>{label}</string>\n\
  <key>ProgramArguments</key>\n\
  <array><string>{exe}</string></array>\n\
  <key>RunAtLoad</key><true/>\n\
</dict>\n\
</plist>\n",
        label = LABEL,
        exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P4: tiga keadaan yang menentukan niat pengguna tidak boleh hilang.
    #[test]
    fn rekonsiliasi_autostart_membedakan_state_lama_dan_state_baru() {
        // State lama, autostart sedang menyala: simpan keadaan sebenarnya,
        // jangan dianggap mati.
        assert_eq!(
            putuskan_autostart(None, true),
            TindakanAutostart::SimpanKeadaan(true)
        );
        // State lama, autostart sedang mati.
        assert_eq!(
            putuskan_autostart(None, false),
            TindakanAutostart::SimpanKeadaan(false)
        );
        // State baru: niat pengguna menang atas registry.
        assert_eq!(
            putuskan_autostart(Some(true), false),
            TindakanAutostart::PasangUlang
        );
        assert_eq!(
            putuskan_autostart(Some(true), true),
            TindakanAutostart::TidakAda
        );
        assert_eq!(
            putuskan_autostart(Some(false), false),
            TindakanAutostart::TidakAda
        );
    }

    #[test]
    fn jalur_dibaca_dari_keluaran_reg_query() {
        let keluaran = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    Larasan    REG_SZ    C:\\Program Files\\Larasan\\larasan.exe\r\n\r\n";
        assert_eq!(
            parse_reg_query(keluaran).as_deref(),
            Some("C:\\Program Files\\Larasan\\larasan.exe")
        );
    }

    #[test]
    fn keluaran_tanpa_entri_tidak_menghasilkan_jalur() {
        let keluaran =
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n";
        assert_eq!(parse_reg_query(keluaran), None);
        assert_eq!(parse_reg_query(""), None);
        assert_eq!(parse_reg_query("    Larasan    REG_SZ    \r\n"), None);
    }

    #[test]
    fn plist_memuat_program_dan_run_at_load() {
        let plist = plist_untuk("/Applications/Larasan.app/Contents/MacOS/larasan");
        assert!(plist.contains("<key>RunAtLoad</key><true/>"), "{plist}");
        assert!(
            plist.contains("<string>/Applications/Larasan.app/Contents/MacOS/larasan</string>"),
            "{plist}"
        );
        assert!(plist.contains("com.larasan.app"), "{plist}");
    }

    #[test]
    fn plist_meng_escape_karakter_xml() {
        let plist = plist_untuk("/tmp/a&b/<c>");
        assert!(plist.contains("/tmp/a&amp;b/&lt;c&gt;"), "{plist}");
    }
}
