//! Pembersihan sisa PostgreSQL.
//!
//! Larasan tidak lagi mengelola PostgreSQL. Folder `data/postgres` dan berkas
//! `data/secrets/postgres-*.txt` dari versi lama dibersihkan **sekali** saat
//! aplikasi dibuka, dan bisa dibersihkan lagi kapan saja lewat Preferences.
//!
//! Aturan keamanannya sengaja ketat, karena ini satu-satunya tempat Larasan
//! menghapus data pengguna tanpa ditanya lagi:
//!
//! - hanya `data/postgres` dan berkas `data/secrets/postgres-*.txt` yang
//!   disentuh. Nama yang hanya mirip (`postgres-backup`, folder bernama sama
//!   di tempat lain) tidak pernah ikut dihapus;
//! - setiap path dihitung dari folder data Larasan, dan pembersihan berhenti
//!   tanpa menghapus apa pun kalau path itu keluar dari folder tersebut;
//! - symlink dan junction tidak pernah diikuti: tautannya dihapus sebagai
//!   tautan, isi yang ditunjuknya tidak disentuh.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;

/// Penanda bahwa pembersihan otomatis sudah benar-benar bersih.
const MARKER: &str = ".postgres-cleanup-done";

/// Berkas hitungan percobaan otomatis. Dipisah dari penanda supaya penanda
/// hanya berarti satu hal: sisa PostgreSQL sudah tidak ada.
const PERCOBAAN: &str = ".postgres-cleanup-attempts";

/// Setelah tiga percobaan otomatis yang tetap menyisakan sisa, Larasan berhenti
/// mencoba sendiri. Penyebabnya biasanya berkas yang masih dipegang
/// `postgres.exe`; mengulanginya setiap aplikasi dibuka tidak mengubah apa pun.
const BATAS_PERCOBAAN: u32 = 3;

/// Nama folder data PostgreSQL yang dihapus.
const DATA_NAME: &str = "postgres";

/// Awalan dan akhiran nama berkas rahasia PostgreSQL di `data/secrets`.
const SECRET_PREFIX: &str = "postgres-";
const SECRET_SUFFIX: &str = ".txt";

/// Hasil satu kali pembersihan. Semua teks di sini siap ditampilkan ke
/// pengguna dan ditulis ke log, jadi pengguna bisa memastikan sendiri bahwa
/// sisa PostgreSQL benar-benar hilang.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CleanupReport {
    /// Ada sisa yang benar-benar dihapus.
    pub removed: bool,
    /// Jumlah berkas (termasuk tautan) yang dihapus.
    pub files: usize,
    /// Jumlah byte berkas yang dihapus.
    pub bytes: u64,
    /// Path yang dihapus, relatif terhadap folder aplikasi.
    pub paths: Vec<String>,
    /// Yang dilewati atau gagal dihapus, beserta alasannya.
    pub notes: Vec<String>,
    /// Kalimat ringkas untuk banner, log, dan panel Preferences.
    pub message: String,
}

/// Apakah `calon` benar-benar berada di dalam `akar`.
///
/// Penjaga ini yang membuat pembersihan tidak pernah menyentuh path di luar
/// folder data Larasan. `..` ditolak, bukan diselesaikan: path yang memakai
/// `..` adalah tanda path itu tidak dihitung dari folder data, dan menebaknya
/// bukan tugas pembersih.
fn di_dalam(akar: &Path, calon: &Path) -> Result<()> {
    let mut normal = PathBuf::new();
    for komponen in calon.components() {
        match komponen {
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(Error::config(format!(
                    "{} contains .., so it is not counted from the Larasan data folder",
                    calon.display()
                )))
            }
            lain => normal.push(lain.as_os_str()),
        }
    }
    if normal == akar {
        return Err(Error::config(format!(
            "{} is the Larasan data folder itself, not a PostgreSQL leftover",
            calon.display()
        )));
    }
    if !normal.starts_with(akar) {
        return Err(Error::config(format!(
            "{} berada di luar folder data Larasan ({})",
            calon.display(),
            akar.display()
        )));
    }
    Ok(())
}

/// "1 file" / "2 files", supaya kalimat hasil yang dibaca pengguna tidak
/// berbunyi "1 files".
fn satuan(jumlah: usize, tunggal: &str, jamak: &str) -> String {
    if jumlah == 1 {
        format!("1 {tunggal}")
    } else {
        format!("{jumlah} {jamak}")
    }
}

fn satuan_u64(jumlah: u64, tunggal: &str, jamak: &str) -> String {
    if jumlah == 1 {
        format!("1 {tunggal}")
    } else {
        format!("{jumlah} {jamak}")
    }
}

/// Pembersihan manual: selalu dijalankan, dipakai tombol Preferences.
///
/// Tidak pernah mengembalikan galat. Yang gagal dihapus dicatat di `notes`,
/// supaya pengguna melihat apa adanya, bukan pesan "berhasil" yang bohong.
pub fn bersihkan(layout: &Layout) -> CleanupReport {
    let mut report = CleanupReport::default();
    let data = layout.data();
    let secrets = layout.secrets();

    // 1. Folder data PostgreSQL.
    let folder = data.join(DATA_NAME);
    match di_dalam(&data, &folder) {
        Err(err) => report.notes.push(err.to_string()),
        Ok(()) => {
            if platform::is_reparse_point(&folder) {
                // Tautan: yang dihapus tautannya, bukan isi yang ditunjuknya.
                match hapus_tautan(&folder) {
                    Ok(()) => {
                        report.removed = true;
                        report.files += 1;
                        catat_path(&mut report, layout, &folder);
                        report.notes.push(format!(
                            "{} is a link, so only the link was removed and what it points to was left untouched",
                            folder.display()
                        ));
                    }
                    Err(err) => report.notes.push(err.to_string()),
                }
            } else if folder.is_dir() {
                hapus_isi(&folder, &mut report, layout);
                match std::fs::remove_dir(&folder) {
                    Ok(()) => {
                        report.removed = true;
                        catat_path(&mut report, layout, &folder);
                    }
                    Err(err) => report.notes.push(format!(
                        "folder {} could not be deleted: {err}",
                        folder.display()
                    )),
                }
            }
        }
    }

    // 2. Berkas rahasia PostgreSQL. Hanya berkas dengan nama yang persis
    //    mengikuti pola `postgres-*.txt`; folder dan nama lain dibiarkan.
    if let Ok(entries) = std::fs::read_dir(&secrets) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !nama_rahasia_postgres(&path) {
                continue;
            }
            if let Err(err) = di_dalam(&secrets, &path) {
                report.notes.push(err.to_string());
                continue;
            }
            if platform::is_reparse_point(&path) {
                match hapus_tautan(&path) {
                    Ok(()) => {
                        report.removed = true;
                        report.files += 1;
                        catat_path(&mut report, layout, &path);
                        report.notes.push(format!(
                            "{} is a link, so only the link was removed and what it points to was left untouched",
                            path.display()
                        ));
                    }
                    Err(err) => report.notes.push(err.to_string()),
                }
                continue;
            }
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(err) => {
                    report
                        .notes
                        .push(format!("{} could not be read: {err}", path.display()));
                    continue;
                }
            };
            if !meta.is_file() {
                report.notes.push(format!(
                    "{} is not a regular file, so it was left alone",
                    path.display()
                ));
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    report.removed = true;
                    report.files += 1;
                    report.bytes += meta.len();
                    catat_path(&mut report, layout, &path);
                }
                Err(err) => report
                    .notes
                    .push(format!("{} could not be deleted: {err}", path.display())),
            }
        }
    }

    // Pesannya jujur soal kegagalan: di Windows berkas yang masih dipegang
    // proses lain tidak bisa dihapus, dan pengguna harus tahu itu, bukan
    // membaca "berhasil" yang tidak benar.
    let ringkas = format!(
        "PostgreSQL leftovers removed: {}, {}",
        satuan(report.files, "file", "files"),
        satuan_u64(report.bytes, "byte", "bytes")
    );
    report.message = if report.removed {
        if report.notes.is_empty() {
            ringkas
        } else {
            format!("{ringkas}; some items could not be deleted, see the notes")
        }
    } else if report.notes.is_empty() {
        "No PostgreSQL leftovers: data/postgres and data/secrets/postgres-*.txt were not found."
            .to_string()
    } else {
        "PostgreSQL leftovers could not be deleted; see the notes below.".to_string()
    };
    catat(layout, &report.message);
    for note in &report.notes {
        catat(layout, note);
    }
    report
}

/// Pembersihan otomatis saat aplikasi dibuka.
///
/// `None` berarti tidak ada yang perlu dikerjakan lagi: sisa sudah bersih, atau
/// percobaan otomatis sudah mencapai batasnya.
///
/// Penanda `MARKER` hanya ditulis kalau sisa PostgreSQL benar-benar tidak ada
/// lagi. Kalau masih ada yang tertinggal (mis. berkas yang dipegang
/// `postgres.exe`), penanda tidak ditulis dan jumlah percobaan dicatat di
/// `PERCOBAAN`, supaya aplikasi mencoba lagi di pembukaan berikutnya. Setelah
/// tiga percobaan, percobaan otomatis berhenti dan alasannya ditulis satu kali
/// ke log; tombol di Preferences tetap bisa dipakai kapan saja.
pub fn bersihkan_sekali(layout: &Layout) -> Option<CleanupReport> {
    let marker = layout.data().join(MARKER);
    if marker.is_file() {
        return None;
    }
    // Penghitung disimpan di logs/, bukan di data/: kalau folder data sendiri
    // tidak bisa ditulisi (justru keadaan yang membuat pembersihan gagal),
    // penghitung di sana tidak akan tersimpan dan batas tiga tidak pernah
    // tercapai.
    let berkas_percobaan = layout.logs().join(PERCOBAAN);
    let percobaan = baca_percobaan(&berkas_percobaan);
    if percobaan >= BATAS_PERCOBAAN {
        return None;
    }

    let report = bersihkan(layout);
    if !sisa_masih_ada(layout) {
        if let Some(parent) = marker.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Gagal menulis penanda hanya berarti pembersihan diulang lain kali;
        // pembersihannya sendiri idempoten, jadi itu tidak perlu dilaporkan
        // sebagai galat.
        let _ = std::fs::write(&marker, "ok\n");
        let _ = std::fs::remove_file(&berkas_percobaan);
        return Some(report);
    }

    let percobaan = percobaan.saturating_add(1);
    tulis_percobaan(&berkas_percobaan, percobaan, layout);
    if percobaan >= BATAS_PERCOBAAN {
        catat(
            layout,
            &format!(
                "pembersihan sisa PostgreSQL otomatis berhenti setelah {percobaan} percobaan karena sisa masih ada: {}. Berkasnya mungkin masih dipegang proses lain. Pembersihan manual lewat Preferences tetap bisa dijalankan.",
                ringkas_sisa(layout)
            ),
        );
    }
    Some(report)
}

/// Apakah sisa PostgreSQL masih ada setelah pembersihan.
///
/// Diperiksa dari kenyataan di folder, bukan dari teks catatan: catatan yang
/// berbunyi "tautannya dihapus" adalah keberhasilan, sedangkan catatan
/// kegagalan dan folder yang masih ada adalah sisa. Hanya kenyataan folder yang
/// boleh menentukan penanda.
fn sisa_masih_ada(layout: &Layout) -> bool {
    if std::fs::symlink_metadata(layout.data().join(DATA_NAME)).is_ok() {
        return true;
    }
    if let Ok(entries) = std::fs::read_dir(layout.secrets()) {
        for entry in entries.flatten() {
            if nama_rahasia_postgres(&entry.path()) {
                return true;
            }
        }
    }
    false
}

/// Sisa yang masih terlihat, untuk satu baris log.
fn ringkas_sisa(layout: &Layout) -> String {
    let mut bagian: Vec<String> = Vec::new();
    let folder = layout.data().join(DATA_NAME);
    if std::fs::symlink_metadata(&folder).is_ok() {
        bagian.push(format!("{} masih ada", folder.display()));
    }
    if let Ok(entries) = std::fs::read_dir(layout.secrets()) {
        let nama: Vec<String> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| nama_rahasia_postgres(path))
            .map(|path| path.display().to_string())
            .collect();
        if !nama.is_empty() {
            bagian.push(format!("{} masih ada", nama.join(", ")));
        }
    }
    if bagian.is_empty() {
        "sisa tidak bisa dibaca".to_string()
    } else {
        bagian.join("; ")
    }
}

fn baca_percobaan(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|isi| isi.trim().parse().ok())
        .unwrap_or(0)
}

/// Menulis jumlah percobaan. Gagal menulis tidak boleh diam: tanpa berkas ini
/// batas tiga percobaan tidak pernah tercapai dan pembersihan dicoba lagi
/// setiap aplikasi dibuka.
fn tulis_percobaan(path: &Path, jumlah: u32, layout: &Layout) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(err) = std::fs::write(path, format!("{jumlah}\n")) {
        catat(
            layout,
            &format!(
                "the cleanup attempt count could not be saved to {} ({err}), so the automatic cleanup will run again on every start",
                path.display()
            ),
        );
    }
}

/// Apakah berkas ini `postgres-*.txt` di `data/secrets`.
///
/// Nama yang hanya mirip (`postgres-backup`, `postgres.txt`,
/// `postgres-password.txt.bak`) tidak termasuk.
fn nama_rahasia_postgres(path: &Path) -> bool {
    let Some(nama) = path.file_name().and_then(|nama| nama.to_str()) else {
        return false;
    };
    nama.len() > SECRET_PREFIX.len() + SECRET_SUFFIX.len()
        && nama.starts_with(SECRET_PREFIX)
        && nama.ends_with(SECRET_SUFFIX)
}

/// Menghapus isi satu folder tanpa pernah mengikuti symlink/junction, lalu
/// mencatat jumlah dan ukuran berkas yang benar-benar terhapus.
fn hapus_isi(dir: &Path, report: &mut CleanupReport, layout: &Layout) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            report
                .notes
                .push(format!("{} could not be read: {err}", dir.display()));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                report.notes.push(format!(
                    "one entry in {} could not be read: {err}",
                    dir.display()
                ));
                continue;
            }
        };
        let path = entry.path();
        if platform::is_reparse_point(&path) {
            match hapus_tautan(&path) {
                Ok(()) => {
                    report.removed = true;
                    report.files += 1;
                    catat_path(report, layout, &path);
                    report.notes.push(format!(
                        "{} is a link, so only the link was removed and what it points to was left untouched",
                        path.display()
                    ));
                }
                Err(err) => report.notes.push(err.to_string()),
            }
            continue;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) => {
                report
                    .notes
                    .push(format!("{} could not be read: {err}", path.display()));
                continue;
            }
        };
        if meta.is_dir() {
            hapus_isi(&path, report, layout);
            match std::fs::remove_dir(&path) {
                Ok(()) => catat_path(report, layout, &path),
                Err(err) => report
                    .notes
                    .push(format!("{} could not be deleted: {err}", path.display())),
            }
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                report.removed = true;
                report.files += 1;
                report.bytes += meta.len();
                catat_path(report, layout, &path);
            }
            Err(err) => report.push_gagal(&path, err),
        }
    }
}

impl CleanupReport {
    fn push_gagal(&mut self, path: &Path, err: std::io::Error) {
        self.notes
            .push(format!("{} could not be deleted: {err}", path.display()));
    }
}

/// Menghapus tautan itu sendiri. Di Windows junction dihapus sebagai folder,
/// di Linux symlink dihapus sebagai berkas; keduanya dicoba tanpa pernah
/// masuk ke dalam tautan.
fn hapus_tautan(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(kedua) => Err(Error::config(format!(
                "link {} could not be deleted ({err}; {kedua})",
                path.display()
            ))),
        },
    }
}

/// Mencatat satu path yang dihapus, relatif terhadap folder aplikasi.
fn catat_path(report: &mut CleanupReport, layout: &Layout, path: &Path) {
    let tampil = layout
        .relative(path)
        .unwrap_or_else(|| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/");
    report.paths.push(tampil);
}

/// Menulis satu baris ke `logs/larasan.log`.
///
/// Berkas log tidak boleh ditanam sebagai symlink, dan isi pesan dibersihkan
/// dari karakter kendali supaya satu nama berkas tidak bisa memalsukan baris
/// log.
pub fn catat(layout: &Layout, pesan: &str) {
    use std::io::Write;

    let path = layout.logs().join("larasan.log");
    if platform::is_reparse_point(&path) {
        return;
    }
    let bersih: String = pesan
        .chars()
        .map(|huruf| if huruf.is_control() { ' ' } else { huruf })
        .collect();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{} {bersih}", crate::state::timestamp_utc_iso());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tempdir_aman;

    fn layout_uji() -> (tempfile::TempDir, Layout) {
        let dir = tempdir_aman();
        let layout = Layout::new(dir.path());
        layout.ensure().expect("layout");
        (dir, layout)
    }

    #[test]
    fn folder_dan_berkas_rahasia_postgres_dihapus() {
        let (_dir, layout) = layout_uji();
        std::fs::create_dir_all(layout.data().join("postgres").join("base")).expect("data pg");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");
        std::fs::write(
            layout.data().join("postgres").join("base").join("16384"),
            "halaman",
        )
        .expect("halaman");
        std::fs::write(layout.secrets().join("postgres-password.txt"), "rahasia\n").expect("sandi");
        std::fs::write(
            layout.secrets().join("postgres-app-password.txt"),
            "rahasia\n",
        )
        .expect("sandi app");

        let report = bersihkan(&layout);
        assert!(report.removed, "harus ada yang dihapus: {report:?}");
        assert!(!layout.data().join("postgres").exists());
        assert!(!layout.secrets().join("postgres-password.txt").exists());
        assert!(!layout.secrets().join("postgres-app-password.txt").exists());
        assert_eq!(
            report.files, 4,
            "PG_VERSION, satu berkas data, dan dua berkas rahasia: {report:?}"
        );
        assert!(
            report
                .message
                .starts_with("PostgreSQL leftovers removed: 4 files,"),
            "pesan harus menyebut jumlah berkas: {}",
            report.message
        );
        assert!(
            report.paths.iter().any(|path| path == "data/postgres"),
            "folder yang dihapus harus tercatat: {:?}",
            report.paths
        );

        // Tindakan itu masuk log aplikasi, supaya pengguna bisa memastikan.
        let log = std::fs::read_to_string(layout.logs().join("larasan.log")).expect("log");
        assert!(
            log.contains("PostgreSQL leftovers removed: 4 files,"),
            "log aplikasi harus memuat baris pembersihan: {log}"
        );
    }

    #[test]
    fn nama_yang_hanya_mirip_tidak_disentuh() {
        let (_dir, layout) = layout_uji();
        // Folder buatan pengguna yang namanya mirip: tidak boleh ikut hilang.
        let mirip = layout.data().join("postgres-backup");
        std::fs::create_dir_all(&mirip).expect("mirip");
        std::fs::write(mirip.join("toko.sql"), "milik pengguna").expect("isi");
        // Berkas rahasia yang namanya tidak persis mengikuti pola.
        std::fs::write(layout.secrets().join("postgres.txt"), "x").expect("postgres.txt");
        std::fs::write(layout.secrets().join("postgres-password.txt.bak"), "x").expect("bak");
        // Folder bernama pola rahasia: bukan berkas, jadi dibiarkan.
        std::fs::create_dir_all(layout.secrets().join("postgres-lama.txt")).expect("folder");
        std::fs::write(layout.secrets().join("mysql-app-password.txt"), "x").expect("mysql");

        let report = bersihkan(&layout);
        assert!(!report.removed, "tidak ada sisa yang sah: {report:?}");
        assert!(
            mirip.join("toko.sql").is_file(),
            "postgres-backup harus utuh"
        );
        assert!(layout.secrets().join("postgres.txt").is_file());
        assert!(layout.secrets().join("postgres-password.txt.bak").is_file());
        assert!(layout.secrets().join("postgres-lama.txt").is_dir());
        assert!(layout.secrets().join("mysql-app-password.txt").is_file());
    }

    #[test]
    fn path_di_luar_folder_data_tidak_pernah_dihapus() {
        let (dir, layout) = layout_uji();
        let luar = dir.path().join("penting.txt");
        std::fs::write(&luar, "jangan dihapus").expect("tulis");

        // Penjaga menolak path yang keluar dari folder data, baik lewat `..`
        // maupun path absolut.
        assert!(
            di_dalam(
                &layout.data(),
                &layout.data().join("..").join("penting.txt")
            )
            .is_err(),
            "path dengan .. harus ditolak"
        );
        assert!(
            di_dalam(&layout.data(), &luar).is_err(),
            "path di luar folder data harus ditolak"
        );
        assert!(
            di_dalam(&layout.data(), &layout.data()).is_err(),
            "folder data itu sendiri bukan sasaran pembersihan"
        );
        assert!(
            di_dalam(&layout.data(), &layout.data().join("postgres")).is_ok(),
            "data/postgres adalah sasaran yang sah"
        );

        let report = bersihkan(&layout);
        assert!(!report.removed);
        assert!(luar.is_file(), "berkas di luar folder data harus utuh");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_tidak_diikuti() {
        let (dir, layout) = layout_uji();
        // Isi berharga di luar folder data, ditunjuk dua tautan: satu sebagai
        // folder data/postgres itu sendiri, satu lagi di dalamnya.
        let luar = dir.path().join("luar");
        std::fs::create_dir_all(&luar).expect("luar");
        std::fs::write(luar.join("berharga.txt"), "jangan dihapus").expect("isi");
        std::os::unix::fs::symlink(&luar, layout.data().join("postgres")).expect("symlink");

        let report = bersihkan(&layout);
        assert!(
            luar.join("berharga.txt").is_file(),
            "isi yang ditunjuk symlink tidak boleh dihapus: {report:?}"
        );
        assert!(
            !layout.data().join("postgres").exists(),
            "tautannya sendiri yang dihapus"
        );
        assert!(
            report.notes.iter().any(|note| note.contains("is a link")),
            "tautan harus dilaporkan: {:?}",
            report.notes
        );

        // Tautan di dalam folder data juga tidak ditelusuri.
        std::fs::create_dir_all(layout.data().join("postgres")).expect("data pg");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");
        std::os::unix::fs::symlink(&luar, layout.data().join("postgres").join("tautan"))
            .expect("symlink dalam");
        bersihkan(&layout);
        assert!(
            luar.join("berharga.txt").is_file(),
            "isi tautan di dalam data/postgres tidak boleh dihapus"
        );
        assert!(!layout.data().join("postgres").exists());
    }

    #[cfg(windows)]
    #[test]
    fn junction_tidak_diikuti() {
        use std::process::Command;

        let (dir, layout) = layout_uji();
        // Isi berharga di luar folder data, ditunjuk junction. `mklink /J`
        // dipakai karena tidak butuh hak Administrator seperti symlink.
        let luar = dir.path().join("luar");
        std::fs::create_dir_all(&luar).expect("luar");
        std::fs::write(luar.join("berharga.txt"), "jangan dihapus").expect("isi");
        let tautan = layout.data().join("postgres");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&tautan)
            .arg(&luar)
            .status();
        match status {
            Ok(status) if status.success() => {}
            // Lingkungan yang tidak mendukung junction (mis. folder di
            // jaringan): tes ini tidak menguji apa pun, jadi dilaporkan
            // terlewati, bukan lulus diam-diam.
            lain => {
                eprintln!("lewati: junction tidak bisa dibuat di folder ini ({lain:?})");
                return;
            }
        }
        assert!(
            platform::is_reparse_point(&tautan),
            "junction harus terbaca sebagai reparse point"
        );

        let report = bersihkan(&layout);
        assert!(
            luar.join("berharga.txt").is_file(),
            "isi yang ditunjuk junction tidak boleh dihapus: {report:?}"
        );
        assert!(
            std::fs::symlink_metadata(&tautan).is_err(),
            "junction-nya sendiri yang dihapus"
        );
        assert!(
            report.notes.iter().any(|note| note.contains("is a link")),
            "junction harus dilaporkan: {:?}",
            report.notes
        );
    }

    #[cfg(unix)]
    #[test]
    fn kegagalan_sebagian_dilaporkan_apa_adanya() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, layout) = layout_uji();
        let folder = layout.data().join("postgres");
        let terkunci = folder.join("terkunci");
        std::fs::create_dir_all(&terkunci).expect("dir");
        std::fs::write(folder.join("bebas.txt"), "x").expect("bebas");
        std::fs::write(terkunci.join("dalam.txt"), "x").expect("dalam");
        // Folder yang tidak bisa ditulisi: isinya tidak bisa dihapus. Ini
        // meniru berkas yang masih dipegang proses lain di Windows.
        std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o555)).expect("izin");

        let report = bersihkan(&layout);
        let _ = std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o755));

        assert!(
            report.removed,
            "berkas yang bisa dihapus tetap harus dihapus: {report:?}"
        );
        assert!(
            !report.notes.is_empty(),
            "kegagalan harus dicatat: {report:?}"
        );
        assert!(
            report.message.contains("some items could not be deleted"),
            "pesan tidak boleh mengaku bersih: {}",
            report.message
        );
    }

    #[test]
    fn folder_data_yang_sudah_hilang_bukan_galat() {
        let (_dir, layout) = layout_uji();
        // Seluruh folder data hilang (mis. dipindah pengguna). Pembersihan
        // yang berjalan otomatis saat aplikasi dibuka tidak boleh gagal
        // karenanya, di Windows maupun Linux.
        std::fs::remove_dir_all(layout.data()).expect("hapus data");
        let report = bersihkan(&layout);
        assert!(!report.removed);
        assert!(
            report.message.contains("No PostgreSQL leftovers"),
            "pesan harus tetap jelas: {}",
            report.message
        );
        // Log juga tidak bisa ditulis kalau folder logs hilang: itu diabaikan.
        std::fs::remove_dir_all(layout.logs()).expect("hapus logs");
        let kedua = bersihkan(&layout);
        assert!(!kedua.removed);
    }

    #[test]
    fn tanpa_sisa_pesannya_jelas() {
        let (_dir, layout) = layout_uji();
        let report = bersihkan(&layout);
        assert!(!report.removed);
        assert_eq!(report.files, 0);
        assert!(
            report.message.contains("No PostgreSQL leftovers"),
            "pesan harus jelas saat tidak ada sisa: {}",
            report.message
        );
    }

    #[test]
    fn penanda_ditulis_dan_hitungan_percobaan_dibersihkan_saat_bersih() {
        let (_dir, layout) = layout_uji();
        std::fs::create_dir_all(layout.data().join("postgres")).expect("data pg");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");
        // Sisa percobaan dari pembukaan sebelumnya tidak boleh tersisa setelah
        // pembersihan berhasil.
        std::fs::write(layout.logs().join(PERCOBAAN), "2\n").expect("percobaan");

        let report = bersihkan_sekali(&layout).expect("pembersihan harus berjalan");
        assert!(report.removed);
        assert!(
            layout.data().join(MARKER).is_file(),
            "penanda harus ditulis setelah pembersihan benar-benar bersih"
        );
        assert!(
            !layout.logs().join(PERCOBAAN).exists(),
            "hitungan percobaan harus hilang setelah bersih"
        );
    }

    #[cfg(unix)]
    #[test]
    fn penanda_tidak_ditulis_kalau_sisa_masih_ada() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, layout) = layout_uji();
        let folder = layout.data().join("postgres");
        let terkunci = folder.join("terkunci");
        std::fs::create_dir_all(&terkunci).expect("dir");
        std::fs::write(terkunci.join("dalam.txt"), "x").expect("dalam");
        // Meniru berkas yang masih dipegang proses lain: isinya tidak bisa
        // dihapus, jadi folder pun tidak bisa hilang.
        std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o555)).expect("izin");

        let report = bersihkan_sekali(&layout).expect("percobaan pertama harus berjalan");
        let _ = std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o755));

        assert!(!report.notes.is_empty(), "kegagalan harus dicatat");
        assert!(
            !layout.data().join(MARKER).is_file(),
            "penanda tidak boleh ditulis kalau sisa masih ada"
        );
        assert_eq!(
            baca_percobaan(&layout.logs().join(PERCOBAAN)),
            1,
            "percobaan pertama harus tercatat"
        );
        assert!(
            layout.data().join("postgres").exists(),
            "folder yang tidak bisa dihapus harus tetap ada"
        );
    }

    #[cfg(unix)]
    #[test]
    fn percobaan_otomatis_berhenti_setelah_tiga_kali() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, layout) = layout_uji();
        let folder = layout.data().join("postgres");
        let terkunci = folder.join("terkunci");
        std::fs::create_dir_all(&terkunci).expect("dir");
        std::fs::write(terkunci.join("dalam.txt"), "x").expect("dalam");
        std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o555)).expect("izin");

        for percobaan in 1..=BATAS_PERCOBAAN {
            assert!(
                bersihkan_sekali(&layout).is_some(),
                "percobaan {percobaan} harus berjalan"
            );
        }
        assert!(
            bersihkan_sekali(&layout).is_none(),
            "sesudah batas, percobaan otomatis harus berhenti"
        );
        assert_eq!(
            baca_percobaan(&layout.logs().join(PERCOBAAN)),
            BATAS_PERCOBAAN
        );

        let log = std::fs::read_to_string(layout.logs().join("larasan.log")).expect("log");
        let baris_berhenti = log
            .lines()
            .filter(|baris| baris.contains("berhenti setelah 3 percobaan"))
            .count();
        assert_eq!(
            baris_berhenti, 1,
            "alasan berhenti harus ditulis satu kali, bukan tiap pembukaan: {log}"
        );
        assert!(
            log.contains("masih ada"),
            "baris berhenti harus menyebut sisa yang tertinggal: {log}"
        );

        // Tombol manual tetap membersihkan setelah itu.
        let _ = std::fs::set_permissions(&terkunci, std::fs::Permissions::from_mode(0o755));
        let manual = bersihkan(&layout);
        assert!(manual.removed, "pembersihan manual harus tetap bekerja");
        assert!(!layout.data().join("postgres").exists());
    }

    #[test]
    fn pembersihan_otomatis_hanya_sekali() {
        let (_dir, layout) = layout_uji();
        std::fs::create_dir_all(layout.data().join("postgres")).expect("data pg");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");

        let pertama = bersihkan_sekali(&layout).expect("pertama harus berjalan");
        assert!(pertama.removed);
        assert!(
            bersihkan_sekali(&layout).is_none(),
            "pembersihan otomatis tidak boleh berjalan dua kali"
        );

        // Tombol manual tetap bekerja untuk sisa yang muncul lagi.
        std::fs::create_dir_all(layout.data().join("postgres")).expect("data pg lagi");
        std::fs::write(layout.data().join("postgres").join("PG_VERSION"), "16\n").expect("versi");
        let manual = bersihkan(&layout);
        assert!(manual.removed, "pembersihan manual harus tetap bekerja");
        assert!(!layout.data().join("postgres").exists());
    }
}

/// Apakah nama folder adalah sisa unduhan pembaruan Tauri:
/// `larasan-<versi>-updater-<acak>`. Hanya pola itu yang boleh disentuh;
/// folder lain di %TEMP% bukan milik Larasan.
pub fn folder_updater(nama: &str) -> bool {
    let Some(sisa) = nama.strip_prefix("larasan-") else {
        return false;
    };
    let Some((versi, ekor)) = sisa.split_once("-updater-") else {
        return false;
    };
    if ekor.is_empty() || !ekor.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    // Versi harus dimulai angka dan hanya berisi huruf/angka, titik, dan tanda
    // hubung (mis. 0.1.14 atau 0.1.14-beta.1). Pemisah jalur tidak diterima,
    // jadi pola ini tidak bisa menunjuk folder lain.
    versi.starts_with(|c: char| c.is_ascii_digit())
        && versi
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Menghapus sisa folder pembaruan di folder temp. Proses keluar sebelum
/// folder `larasan-<versi>-updater-<acak>` dihapus, dan plugin updater sengaja
/// tidak menghapusnya, jadi folder 3-8 MB tertinggal setiap pembaruan berhasil.
/// Mengembalikan folder yang benar-benar dihapus.
pub fn bersihkan_updater(temp: &Path) -> Vec<PathBuf> {
    let mut dihapus = Vec::new();
    let Ok(isi) = std::fs::read_dir(temp) else {
        return dihapus;
    };
    for item in isi.flatten() {
        let nama = item.file_name().to_string_lossy().to_string();
        if !folder_updater(&nama) {
            continue;
        }
        let path = item.path();
        if !path.is_dir() {
            continue;
        }
        // B-09: nama yang berpola saja tidak cukup. Folder hanya dihapus kalau
        // isinya benar-benar milik updater Larasan, yaitu paket pemasangan yang
        // diunduh updater dan tidak ada berkas lain di dalamnya. Folder bernama
        // sama yang berisi berkas pengguna tidak disentuh.
        if !folder_updater_boleh_dihapus(&path) {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            dihapus.push(path);
        }
    }
    dihapus
}

/// Apakah isi folder sisa updater benar-benar milik updater.
///
/// Syaratnya: ada paket pemasangan yang diunduh updater (`*-setup.exe` atau
/// `.msi`), dan tidak ada berkas lain di tingkat atas folder. Subfolder
/// diabaikan karena paket pemasangan bisa membawa foldernya sendiri. Folder
/// yang tidak memenuhi syarat dibiarkan: lebih baik sisa folder tetap ada
/// daripada berkas pengguna terhapus karena kebetulan namanya berpola.
fn folder_updater_boleh_dihapus(path: &Path) -> bool {
    let Ok(isi) = std::fs::read_dir(path) else {
        return false;
    };
    let mut ada_paket = false;
    for item in isi.flatten() {
        if item.path().is_dir() {
            continue;
        }
        let nama = item.file_name().to_string_lossy().to_ascii_lowercase();
        if nama.ends_with("-setup.exe") || nama.ends_with(".msi") {
            ada_paket = true;
            continue;
        }
        return false;
    }
    ada_paket
}

#[cfg(test)]
mod tes_updater {
    use super::*;

    /// B-09: folder berpola tanpa paket pemasangan tidak dihapus, walau
    /// namanya cocok. Uji ini merah kalau syarat isi dicabut.
    #[test]
    fn folder_berpola_tanpa_paket_updater_tidak_dihapus() {
        let dir = crate::testutil::tempdir_aman();
        let sisa = dir.path().join("larasan-0.1.14-updater-AbC123");
        std::fs::create_dir_all(&sisa).expect("sisa");
        std::fs::write(sisa.join("catatan-penting.txt"), "milik pengguna").expect("berkas");
        let dihapus = bersihkan_updater(dir.path());
        assert!(
            sisa.join("catatan-penting.txt").is_file(),
            "berkas pengguna tidak boleh hilang karena nama folder: {dihapus:?}"
        );
        assert!(
            dihapus.is_empty(),
            "tidak ada yang boleh dihapus: {dihapus:?}"
        );

        // Dengan paket pemasangan di dalamnya, folder yang sama boleh dibuang.
        let sisa2 = dir.path().join("larasan-0.1.15-updater-XyZ789");
        std::fs::create_dir_all(&sisa2).expect("sisa2");
        std::fs::write(sisa2.join("larasan_0.1.15_x64-setup.exe"), vec![0u8; 16]).expect("paket");
        let dihapus = bersihkan_updater(dir.path());
        assert!(!sisa2.exists(), "folder dengan paket updater harus dibuang");
        assert_eq!(dihapus.len(), 1, "{dihapus:?}");
    }

    #[test]
    fn hanya_folder_updater_yang_dikenali_dan_dihapus() {
        assert!(folder_updater("larasan-0.1.14-updater-AbC123"));
        assert!(folder_updater("larasan-0.1.14-beta.1-updater-x9"));
        // Bukan pola Larasan: tidak boleh disentuh.
        assert!(!folder_updater("larasan-0.1.14"));
        assert!(!folder_updater("larasan-updater-x"));
        assert!(!folder_updater("sallarasan-0.1.14-updater-x"));
        assert!(!folder_updater("larasan-0.1.14-updater-"));
        assert!(!folder_updater("larasan-0.1.14-updater-x/../lain"));
        assert!(!folder_updater("folder-lain"));

        let dir = crate::testutil::tempdir_aman();
        let sisa = dir.path().join("larasan-0.1.14-updater-AbC123");
        std::fs::create_dir_all(sisa.join("nested")).expect("sisa");
        std::fs::write(sisa.join("larasan_0.1.14_x64-setup.exe"), vec![0u8; 4096]).expect("exe");
        let milik_lain = dir.path().join("larasan-0.1.14");
        std::fs::create_dir_all(&milik_lain).expect("lain");
        let bukan_larasan = dir.path().join("proyek-pengguna");
        std::fs::create_dir_all(&bukan_larasan).expect("proyek");

        let dihapus = bersihkan_updater(dir.path());
        assert_eq!(dihapus.len(), 1, "{dihapus:?}");
        assert!(!sisa.exists(), "folder updater harus terhapus");
        assert!(
            milik_lain.exists(),
            "folder tanpa -updater- tidak boleh disentuh"
        );
        assert!(
            bukan_larasan.exists(),
            "folder pengguna tidak boleh disentuh"
        );
        // Pemanggilan kedua tidak menemukan apa pun.
        assert!(bersihkan_updater(dir.path()).is_empty());
    }
}
