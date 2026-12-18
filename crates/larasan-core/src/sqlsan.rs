//! Membuka SQLsan dari Larasan, tersambung ke satu database.
//!
//! SQLsan adalah aplikasi terpisah. Larasan hanya mencarinya, menyusun argumen
//! koneksi, dan menjalankannya. Password tidak pernah dikirim lewat argumen:
//! argumen proses terlihat oleh pengguna lain di mesin yang sama, dan SQLsan
//! bisa memintanya sendiri.
//!
//! Semua keputusan (jalur mana yang dicoba, argumen apa yang dikirim, galat
//! mana yang berarti "versi lama") ada di fungsi murni supaya bisa dites di
//! Linux; pemanggilan prosesnya tinggal beberapa baris.

use std::path::PathBuf;

/// Satu koneksi yang akan dibuka di SQLsan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Koneksi {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
}

/// Argumen yang dikirim ke SQLsan. Password tidak termasuk.
pub fn argumen(koneksi: &Koneksi) -> Vec<String> {
    vec![
        "--host".to_string(),
        koneksi.host.clone(),
        "--port".to_string(),
        koneksi.port.to_string(),
        "--user".to_string(),
        koneksi.user.clone(),
        "--database".to_string(),
        koneksi.database.clone(),
    ]
}

/// Jalur SQLsan yang mungkin, berurutan dari yang paling pasti.
///
/// `app_paths` adalah isi App Paths registry (kalau ada). `program_files` dan
/// `localappdata` adalah folder dasar sistem; dipisah sebagai parameter supaya
/// urutannya bisa dites tanpa menyentuh mesin Windows.
pub fn calon_jalur(
    app_paths: Option<&str>,
    program_files: Option<&std::path::Path>,
    localappdata: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    let mut jalur: Vec<PathBuf> = Vec::new();
    if let Some(exe) = app_paths.map(str::trim).filter(|exe| !exe.is_empty()) {
        jalur.push(PathBuf::from(exe));
    }
    if let Some(program_files) = program_files {
        jalur.push(program_files.join("SQLsan").join("SQLsan.exe"));
    }
    if let Some(localappdata) = localappdata {
        jalur.push(
            localappdata
                .join("Programs")
                .join("SQLsan")
                .join("SQLsan.exe"),
        );
    }
    jalur
}

/// Membaca jalur executable dari keluaran `reg query ... /ve` untuk App Paths.
///
/// Bentuknya sama dengan kunci Run: `    (Default)    REG_SZ    C:\...\SQLsan.exe`.
pub fn parse_app_paths(keluaran: &str) -> Option<String> {
    for baris in keluaran.lines() {
        let baris = baris.trim();
        if let Some((_, nilai)) = baris.split_once("REG_SZ") {
            let nilai = nilai.trim();
            if !nilai.is_empty() {
                return Some(nilai.to_string());
            }
        }
    }
    None
}

/// Apakah galat dari SQLsan berarti versinya belum mengenal argumen koneksi.
///
/// Versi lama menutup diri dengan pesan seperti "unexpected argument '--host'"
/// (clap) atau "unknown option: --host". Keduanya harus dilaporkan sebagai
/// "SQLsan perlu diperbarui", bukan dibiarkan sebagai galat samar.
pub fn galat_argumen_tidak_dikenal(pesan: &str) -> bool {
    let kecil = pesan.to_ascii_lowercase();
    // Hanya pola parser argumen yang khas. Kata "error" saja tidak cukup:
    // galat koneksi juga menyebut --host dan --port, dan menyebutnya "versi
    // lama" adalah kesimpulan yang salah.
    const POLA: [&str; 4] = [
        "unexpected argument",
        "unknown option",
        "unrecognized argument",
        "unexpected value",
    ];
    if POLA.iter().any(|pola| kecil.contains(pola)) {
        return true;
    }
    // clap: `invalid value 'x' for '--port <PORT>'`.
    kecil.contains("invalid value") && (kecil.contains("for '--") || kecil.contains("for \"--"))
}

/// Pesan galat siap tampil untuk satu hasil pemanggilan SQLsan.
pub fn pesan_galat(kode_keluar: Option<i32>, stderr: &str) -> String {
    if galat_argumen_tidak_dikenal(stderr) {
        return "This SQLsan version does not accept connection arguments yet; update SQLsan and try again.".to_string();
    }
    let potong = stderr.trim();
    if potong.is_empty() {
        match kode_keluar {
            Some(kode) => format!("SQLsan exited with code {kode} before the window opened."),
            None => "SQLsan could not be started.".to_string(),
        }
    } else {
        format!("SQLsan could not be opened: {potong}")
    }
}

/// Mencari SQLsan yang terpasang, lalu menjalankannya untuk satu koneksi.
///
/// Tidak mengembalikan galat saat SQLsan berhasil dibuka; prosesnya sendiri
/// yang melanjutkan. Kalau SQLsan tidak ada, atau langsung keluar dengan galat,
/// hasilnya `Err` yang bisa dibaca pengguna. Tidak pernah membuka jendela
/// kosong.
pub fn buka(koneksi: &Koneksi) -> Result<(), String> {
    let exe = cari_exe().ok_or_else(|| {
        "SQLsan is not installed, so the database cannot be opened. Install SQLsan first."
            .to_string()
    })?;
    jalankan(&exe, koneksi)
}

/// Menjalankan satu executable SQLsan dengan argumen koneksi.
///
/// Proses ditunggu sebentar: SQLsan versi lama langsung keluar dengan galat
/// argumen, dan galat itu harus terbaca, bukan hilang. Kalau masih hidup
/// sesudah jendela singkat itu, jendelanya sudah terbuka.
pub fn jalankan(exe: &std::path::Path, koneksi: &Koneksi) -> Result<(), String> {
    let mut anak = std::process::Command::new(exe)
        .args(argumen(koneksi))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| format!("SQLsan could not be started: {err}"))?;

    let batas = std::time::Instant::now() + std::time::Duration::from_millis(2000);
    loop {
        match anak.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let mut stderr = String::new();
                if let Some(mut pipe) = anak.stderr.take() {
                    use std::io::Read;
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return Err(pesan_galat(status.code(), &stderr));
            }
            Ok(None) => {}
            Err(err) => return Err(format!("SQLsan could not be started: {err}")),
        }
        if std::time::Instant::now() >= batas {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Mencari executable SQLsan di mesin ini.
#[cfg(windows)]
fn cari_exe() -> Option<PathBuf> {
    let app_paths = query_app_paths();
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let localappdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    calon_jalur(
        app_paths.as_deref(),
        program_files.as_deref(),
        localappdata.as_deref(),
    )
    .into_iter()
    .find(|jalur| jalur.is_file())
}

#[cfg(not(windows))]
fn cari_exe() -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn query_app_paths() -> Option<String> {
    for kunci in [
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\SQLsan.exe",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\SQLsan.exe",
    ] {
        let keluaran = std::process::Command::new("reg")
            .arg("query")
            .arg(kunci)
            .arg("/ve")
            .output();
        if let Ok(output) = keluaran {
            if output.status.success() {
                if let Some(jalur) = parse_app_paths(&String::from_utf8_lossy(&output.stdout)) {
                    return Some(jalur);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn koneksi() -> Koneksi {
        Koneksi {
            host: "127.0.0.1".to_string(),
            port: 3306,
            user: "root".to_string(),
            database: "toko".to_string(),
        }
    }

    #[test]
    fn argumen_koneksi_dikirim_tanpa_password() {
        let argumen = argumen(&koneksi());
        assert_eq!(
            argumen,
            vec![
                "--host",
                "127.0.0.1",
                "--port",
                "3306",
                "--user",
                "root",
                "--database",
                "toko"
            ]
        );
        assert!(
            !argumen.iter().any(|bagian| bagian.contains("password")),
            "password tidak boleh lewat argumen: {argumen:?}"
        );
    }

    #[test]
    fn jalur_dicoba_berurutan_dari_app_paths_lalu_folder_lazim() {
        let jalur = calon_jalur(
            Some("C:\\Program Files\\SQLsan\\SQLsan.exe"),
            Some(std::path::Path::new("C:\\Program Files")),
            Some(std::path::Path::new("C:\\Users\\me\\AppData\\Local")),
        );
        assert_eq!(jalur.len(), 3);
        assert_eq!(
            jalur[0],
            PathBuf::from("C:\\Program Files\\SQLsan\\SQLsan.exe")
        );
        assert_eq!(
            jalur[1],
            PathBuf::from("C:\\Program Files")
                .join("SQLsan")
                .join("SQLsan.exe")
        );
        assert_eq!(
            jalur[2],
            PathBuf::from("C:\\Users\\me\\AppData\\Local")
                .join("Programs")
                .join("SQLsan")
                .join("SQLsan.exe")
        );

        // Tanpa App Paths, dua folder lazim tetap dicoba.
        let tanpa = calon_jalur(None, Some(std::path::Path::new("C:\\PF")), None);
        assert_eq!(tanpa.len(), 1);
        assert_eq!(
            tanpa[0],
            PathBuf::from("C:\\PF").join("SQLsan").join("SQLsan.exe")
        );
    }

    #[test]
    fn app_paths_dibaca_dari_keluaran_reg_query() {
        let keluaran = "\r\nHKEY_LOCAL_MACHINE\\...\\App Paths\\SQLsan.exe\r\n    (Default)    REG_SZ    C:\\Program Files\\SQLsan\\SQLsan.exe\r\n\r\n";
        assert_eq!(
            parse_app_paths(keluaran).as_deref(),
            Some("C:\\Program Files\\SQLsan\\SQLsan.exe")
        );
        assert_eq!(parse_app_paths(""), None);
    }

    #[test]
    fn galat_koneksi_yang_menyebut_nama_opsi_bukan_versi_lama() {
        let pesan = "error: connection refused while connecting (--host 127.0.0.1 --port 3306)";
        assert!(
            !galat_argumen_tidak_dikenal(pesan),
            "galat koneksi tidak boleh disebut versi lama"
        );
        let dilaporkan = pesan_galat(Some(1), pesan);
        assert!(
            dilaporkan.contains("connection refused"),
            "pesan asli harus diteruskan apa adanya: {dilaporkan}"
        );
        assert!(
            !dilaporkan.contains("update SQLsan"),
            "tidak boleh menyuruh memperbarui SQLsan: {dilaporkan}"
        );
        // Pola parser yang khas tetap dikenali, termasuk bentuk clap.
        assert!(galat_argumen_tidak_dikenal(
            "error: invalid value 'abc' for '--port <PORT>'"
        ));
    }

    #[test]
    fn versi_lama_dikenali_dari_pesannya() {
        assert!(galat_argumen_tidak_dikenal(
            "error: unexpected argument '--host' found"
        ));
        assert!(galat_argumen_tidak_dikenal("unknown option: --database"));
        assert!(galat_argumen_tidak_dikenal("unrecognized argument --port"));
        assert!(!galat_argumen_tidak_dikenal(
            "error: access denied for user 'root'"
        ));
        assert!(!galat_argumen_tidak_dikenal(""));
    }

    #[test]
    fn pesan_galat_membedakan_tiga_sebab() {
        assert!(
            pesan_galat(Some(2), "error: unexpected argument '--host' found")
                .contains("update SQLsan")
        );
        assert!(
            pesan_galat(Some(1), "error: access denied for user 'root'").contains("access denied")
        );
        assert!(pesan_galat(Some(9), "").contains("exited with code 9"));
    }

    #[cfg(unix)]
    #[test]
    fn executable_yang_langsung_keluar_dilaporkan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let skrip = dir.path().join("sqlsan-lama");
        std::fs::write(
            &skrip,
            "#!/bin/sh\necho \"error: unexpected argument '--host'\" >&2\nexit 2\n",
        )
        .expect("tulis skrip");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("izin");

        let pesan = jalankan(&skrip, &koneksi()).expect_err("harus dilaporkan sebagai galat");
        assert!(
            pesan.contains("update SQLsan"),
            "pesan harus menyebut SQLsan perlu diperbarui: {pesan}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn executable_yang_tetap_hidup_dianggap_terbuka() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testutil::tempdir_aman();
        let skrip = dir.path().join("sqlsan-baru");
        // Menerima argumen lalu diam: meniru jendela yang sudah terbuka.
        std::fs::write(&skrip, "#!/bin/sh\nsleep 5\n").expect("tulis skrip");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("izin");

        assert!(jalankan(&skrip, &koneksi()).is_ok());
    }
}
