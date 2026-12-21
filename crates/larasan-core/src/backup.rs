//! Backup database dan pembersihan berkas lama.
//!
//! Data tidak pernah dihapus otomatis saat update atau ganti versi. Satu-
//! satunya penghapusan adalah rotasi backup sesuai jumlah yang disimpan
//! pengguna, dan itu hanya menyentuh file di folder backup.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;
use crate::state::Settings;

/// Satu-satunya mesin database yang dikenal manifest backup. PostgreSQL sudah
/// dihapus dari Larasan, jadi nama mesin lain ditolak, bukan diabaikan.
pub const ENGINE: &str = "mysql";

/// Nama mesin untuk berkas backup PostgreSQL. Dipakai di nama berkas, jadi
/// dump PostgreSQL dan MySQL tidak pernah saling menimpa.
pub const ENGINE_POSTGRES: &str = "postgres";

/// Menolak nama mesin yang bukan MariaDB. Berkas manifest dan argumen UI masih
/// membawa nama mesin, jadi nilainya diperiksa, bukan dipercaya.
pub fn validate_engine(engine: &str) -> Result<()> {
    if engine == ENGINE || engine == ENGINE_POSTGRES {
        Ok(())
    } else {
        Err(Error::config(format!("unknown database engine: {engine}")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variabel lingkungan tambahan (mis. MYSQL_PWD untuk mysqldump).
    pub env: Vec<(String, String)>,
    pub dest: PathBuf,
    pub database: String,
    /// Berkas yang menerima keluaran asli saat dump gagal. Pesan vendor
    /// ("Got error: 1045 ...") tidak ditampilkan mentah sebagai satu-satunya
    /// penjelasan, tetapi tidak dibuang: ia ditulis ke sini supaya bisa
    /// dibuka dari folder logs.
    pub log_path: PathBuf,
    /// Mesin yang membuat dump ini. Ikut ke manifest, jadi catatan
    /// backup menyebut mesin yang benar-benar menjalankannya.
    pub engine: String,
}

/// Kata sandi root MariaDB untuk `mysqldump` dan restore.
///
/// Sejak kata sandi root dibuat acak oleh `dbinit`, kedua perintah itu tidak
/// bisa lagi masuk tanpa kata sandi. Nilainya lewat environment, bukan
/// argumen perintah.
pub fn mysql_env(layout: &Layout) -> Vec<(String, String)> {
    crate::dbinit::mysql_env(layout)
}

/// Apakah sudah waktunya backup otomatis.
///
/// `interval_jam` 0 berarti mati. Tanpa catatan waktu sebelumnya, backup
/// dijalankan sekarang: itu artinya jadwal baru dinyalakan atau jadwalnya
/// terlewat saat aplikasi tidak menyala. Yang terlewat dijalankan SEKALI, bukan
/// dikejar satu per satu - satu backup untuk satu jeda yang hilang sudah cukup,
/// dan mengejar semuanya hanya membuat beberapa dump berturut-turut.
pub fn perlu_otomatis(sekarang_detik: u64, terakhir_detik: Option<u64>, interval_jam: u32) -> bool {
    if interval_jam == 0 {
        return false;
    }
    match terakhir_detik {
        None => true,
        Some(terakhir) => {
            sekarang_detik >= terakhir.saturating_add(u64::from(interval_jam).saturating_mul(3600))
        }
    }
}

/// Berkas sementara di sebelah nama akhir. Dump tidak pernah ditulis langsung
/// ke nama akhir, jadi dump yang terputus tidak pernah terlihat seperti backup
/// yang sah.
pub fn partial_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_parts() -> (u64, u32) {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (duration.as_secs(), duration.subsec_nanos())
}

/// Nama berkas backup: `<engine>-<database>-<detik>-<nano>-<urut>.sql`.
/// Sufiks unik menjamin dua backup dalam detik yang sama tidak saling menimpa.
pub fn backup_file(layout: &Layout, database: &str, engine: &str) -> PathBuf {
    let (secs, nanos) = now_parts();
    let urut = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nama = format!(
        "{engine}-{}-{secs}-{nanos:09}-{urut:03}.sql",
        sanitize_database(database)
    );
    layout.backups().join(nama)
}

/// Nama database dipakai mentah di nama berkas, jadi karakter yang tidak sah
/// untuk nama berkas (termasuk pemisah path) diganti garis bawah. Tanpa ini
/// mysqldump gagal dengan pesan vendor yang tidak menyebut sebabnya.
pub fn sanitize_database(database: &str) -> String {
    let mut hasil = String::with_capacity(database.len());
    for karakter in database.chars() {
        let aman = karakter.is_ascii_alphanumeric() || matches!(karakter, '_' | '-' | '.');
        if aman {
            hasil.push(karakter);
        } else if !hasil.ends_with('_') {
            hasil.push('_');
        }
    }
    let mut nama = hasil
        .trim_matches(|c| c == '_' || c == '.' || c == '-')
        .to_string();
    if nama.is_empty() {
        nama.push_str("database");
    }
    if nama.len() > 64 {
        nama.truncate(64);
    }
    if is_windows_device_name(&nama) {
        nama.push('_');
    }
    nama
}

fn is_windows_device_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let dasar = upper.split('.').next().unwrap_or("");
    matches!(dasar, "CON" | "PRN" | "AUX" | "NUL")
        || (dasar.len() == 4
            && (dasar.starts_with("COM") || dasar.starts_with("LPT"))
            && dasar.as_bytes()[3].is_ascii_digit())
}

pub fn mysql_dump(
    layout: &Layout,
    settings: &Settings,
    mysql_root: &Path,
    database: &str,
) -> BackupCommand {
    let program = mysql_root.join("bin").join(platform::exe_name("mysqldump"));
    let dest = backup_file(layout, database, ENGINE);
    let partial = partial_path(&dest);
    BackupCommand {
        program,
        args: vec![
            "--host=127.0.0.1".to_string(),
            format!("--port={}", settings.mysql_port),
            "--user=root".to_string(),
            "--single-transaction".to_string(),
            "--routines".to_string(),
            format!("--result-file={}", partial.to_string_lossy()),
            // Pemisah opsi: nama database yang dimulai tanda hubung tidak
            // boleh dibaca mysqldump sebagai opsi.
            "--".to_string(),
            database.to_string(),
        ],
        env: mysql_env(layout),
        dest,
        database: database.to_string(),
        engine: ENGINE.to_string(),
        log_path: layout.logs().join("backup.log"),
    }
}

/// Perintah dump untuk PostgreSQL, bentuknya sama dengan `mysql_dump`.
///
/// Sandi tidak pernah masuk argumen perintah: `PGPASSWORD` dari berkas rahasia
/// Larasan yang dipakai, sama seperti pemanggilan psql lain di aplikasi ini.
/// `--no-password` mencegah pg_dump berhenti menanyakan sandi di terminal yang
/// tidak ada.
pub fn postgres_dump(
    layout: &Layout,
    port: u16,
    postgres_root: &Path,
    database: &str,
) -> BackupCommand {
    let program = postgres_root
        .join("bin")
        .join(platform::exe_name("pg_dump"));
    let dest = backup_file(layout, database, ENGINE_POSTGRES);
    let partial = partial_path(&dest);
    BackupCommand {
        program,
        args: vec![
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "--username".to_string(),
            "postgres".to_string(),
            "--no-password".to_string(),
            "--format=plain".to_string(),
            format!("--file={}", partial.to_string_lossy()),
            // Pemisah opsi: nama database yang dimulai tanda hubung tidak boleh
            // dibaca pg_dump sebagai opsi.
            "--".to_string(),
            database.to_string(),
        ],
        env: crate::postgres::psql_env(layout),
        dest,
        database: database.to_string(),
        engine: ENGINE_POSTGRES.to_string(),
        log_path: layout.logs().join("backup.log"),
    }
}

/// Kalimat galat yang bisa dimengerti, dengan keluaran asli mysqldump tetap
/// disimpan di `logs/backup.log`.
///
/// Pesan vendor ("Got error: 1045: Access denied ...") menyebut hal yang
/// teknis dan tidak menjelaskan apa yang bisa dilakukan pengguna. Kalimatnya
/// diganti, tetapi keluarannya tidak dibuang: ia ditulis ke berkas log yang
/// bisa dibuka dari folder logs. Kalau berkas itu pun tidak bisa ditulis,
/// keluaran aslinya tetap ikut di kalimat galat, bukan hilang.
fn pesan_gagal_dump(
    command: &BackupCommand,
    status: &std::process::ExitStatus,
    mentah: &str,
) -> String {
    // Alat yang disebut harus alat yang benar-benar gagal: pesan yang menyebut
    // mysqldump untuk kegagalan pg_dump mengirim pembaca ke tempat yang salah.
    let alat = if command.engine == ENGINE_POSTGRES {
        "pg_dump"
    } else {
        "mysqldump"
    };
    let baris = format!(
        "dump of database {} with {alat} failed ({status}): {mentah}",
        command.database
    );
    match tulis_log_backup(&command.log_path, &baris) {
        Ok(()) => format!(
            "Backup of database {} failed: {alat} could not read the database ({status}). The exact message from {alat} was saved to {}.",
            command.database,
            command.log_path.display()
        ),
        Err(_) => format!(
            "Backup of database {} failed: {alat} could not read the database ({status}). The message could not be saved to {}, so it is shown here: {mentah}",
            command.database,
            command.log_path.display()
        ),
    }
}

fn tulis_log_backup(path: &Path, baris: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut berkas = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(berkas, "{baris}")
}

/// Menjalankan perintah dump, memverifikasi hasilnya di berkas `.part`, lalu
/// memindahkannya ke nama akhir. Semua jalur galat menghapus `.part`.
pub fn run(command: &BackupCommand) -> Result<PathBuf> {
    if !command.program.exists() {
        return Err(Error::process(format!(
            "program dump not found: {}",
            command.program.display()
        )));
    }
    if let Some(parent) = command.dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let partial = partial_path(&command.dest);
    remove_if_exists(&partial)?;

    let mut process = Command::new(&command.program);
    for (key, value) in &command.env {
        process.env(key, value);
    }
    process
        .args(&command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform::hide_console(&mut process);
    let output = process
        .output()
        .map_err(|e| Error::process(format!("could not run the dump: {e}")))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&partial);
        let mentah = String::from_utf8_lossy(&output.stderr).trim().to_string();
        // Kalimat ini dibaca pengguna apa adanya, jadi tidak memakai awalan
        // kategori galat proses: "process error: Backup of database ..." hanya
        // menambah kata teknis di depan kalimat yang sudah jelas.
        return Err(Error::Message(pesan_gagal_dump(
            command,
            &output.status,
            &mentah,
        )));
    }
    if let Err(err) = verify_dump_mesin(&partial, &command.engine) {
        let _ = std::fs::remove_file(&partial);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&partial, &command.dest) {
        let _ = std::fs::remove_file(&partial);
        return Err(Error::io(&command.dest, err));
    }
    record_backup(&command.dest, &command.database, &command.engine)?;
    Ok(command.dest.clone())
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Error::io(path, err)),
    }
}

/// Memeriksa bahwa berkas hasil dump benar-benar dump MariaDB yang utuh:
/// ukuran, awal berkas, dan akhir berkas. Dump yang berhenti di tengah
/// pernyataan ditolak.
/// Verifikasi dump untuk satu mesin.
///
/// Penanda selesai berbeda: mysqldump menutup dengan "Dump completed" atau
/// titik koma, pg_dump menutup dengan komentar "-- PostgreSQL database dump
/// complete". Titik koma saja TIDAK cukup untuk PostgreSQL: berkas yang
/// terpotong tepat sesudah satu pernyataan juga berakhir dengan titik koma.
pub fn verify_dump_mesin(path: &Path, engine: &str) -> Result<()> {
    verify_dump_umum(path)?;
    if engine == ENGINE_POSTGRES {
        let ekor = read_tail(path, 8192)?;
        let teks = String::from_utf8_lossy(&ekor);
        if !teks.contains("PostgreSQL database dump complete") {
            return Err(Error::process(format!(
                "backup file {} has no pg_dump completion marker, so it is treated as a failure",
                path.display()
            )));
        }
    }
    Ok(())
}

pub fn verify_dump(path: &Path) -> Result<()> {
    verify_dump_umum(path)
}

fn verify_dump_umum(path: &Path) -> Result<()> {
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if !meta.is_file() {
        return Err(Error::process(format!(
            "dump {} is not a regular file",
            path.display()
        )));
    }
    let size = meta.len();
    if size == 0 {
        return Err(Error::process(format!(
            "backup file {} is empty, treated as a failure",
            path.display()
        )));
    }
    if size < 16 {
        return Err(Error::process(format!(
            "backup file {} is only {size} bytes, too small to be a dump",
            path.display()
        )));
    }
    let tail = read_tail(path, 8192)?;
    let text = String::from_utf8_lossy(&tail);
    let trimmed = text.trim_end();
    // Penanda selesai berbeda antar alat: mysqldump menutup dengan
    // "Dump completed" atau titik koma terakhir, pg_dump menutup dengan
    // komentar "-- PostgreSQL database dump complete". Yang dicari tetap
    // penanda selesai; dump yang terpotong tidak punya satu pun.
    let selesai = trimmed.ends_with(';')
        || trimmed
            .lines()
            .last()
            .map(|line| line.contains("Dump completed"))
            .unwrap_or(false)
        || trimmed.contains("PostgreSQL database dump complete");
    if !selesai {
        return Err(Error::process(format!(
            "backup file {} stops in the middle of a statement, so it is treated as a failure",
            path.display()
        )));
    }
    Ok(())
}

fn read_tail(path: &Path, bytes: u64) -> Result<Vec<u8>> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let len = file.metadata().map_err(|e| Error::io(path, e))?.len();
    let start = len.saturating_sub(bytes);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| Error::io(path, e))?;
    let mut buffer = Vec::new();
    file.read_to_end(&mut buffer)
        .map_err(|e| Error::io(path, e))?;
    Ok(buffer)
}

const MANIFEST_NAME: &str = "manifest.json";
const RESTORE_MARKER: &str = "restore-in-progress.json";

fn manifest_version() -> u32 {
    1
}

/// Daftar berkas backup yang dibuat Larasan. Dipakai prune dan restore, jadi
/// berkas pengguna yang kebetulan berekstensi `.sql` tidak pernah tersentuh.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupManifest {
    #[serde(default = "manifest_version")]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<BackupEntry>,
}

impl Default for BackupManifest {
    fn default() -> Self {
        Self {
            version: manifest_version(),
            entries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupEntry {
    pub file: String,
    pub engine: String,
    pub database: String,
    pub created_at: u64,
}

pub fn manifest_path(dir: &Path) -> PathBuf {
    dir.join(MANIFEST_NAME)
}

/// Keadaan berkas manifest cadangan.
///
/// B-20: "manifest tidak ada" dan "manifest tidak terbaca" adalah dua hal yang
/// berbeda. Dulu keduanya menghasilkan manifest kosong tanpa galat, sehingga
/// pemulihan darurat ditolak dengan "not listed in the backup manifest"
/// padahal berkas cadangannya utuh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestState {
    /// Belum ada manifest: belum pernah ada cadangan yang dicatat.
    Hilang,
    /// Manifest terbaca.
    Terbaca,
    /// Manifest ada tetapi tidak bisa dibaca. Isinya rusak, bukan kosong.
    Rusak(String),
}

pub fn baca_manifest(dir: &Path) -> (BackupManifest, ManifestState) {
    let path = manifest_path(dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<BackupManifest>(&text) {
            Ok(manifest) => (manifest, ManifestState::Terbaca),
            Err(err) => (
                BackupManifest::default(),
                ManifestState::Rusak(err.to_string()),
            ),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            (BackupManifest::default(), ManifestState::Hilang)
        }
        Err(err) => (
            BackupManifest::default(),
            ManifestState::Rusak(err.to_string()),
        ),
    }
}

pub fn load_manifest(dir: &Path) -> BackupManifest {
    baca_manifest(dir).0
}

fn save_manifest(dir: &Path, manifest: &BackupManifest) -> Result<()> {
    let text = serde_json::to_string_pretty(manifest)
        .map_err(|e| Error::msg(format!("could not write the backup manifest: {e}")))?;
    crate::paths::write_atomic(&manifest_path(dir), text.as_bytes())
}

pub fn record_backup(dest: &Path, database: &str, engine: &str) -> Result<()> {
    let dir = dest
        .parent()
        .ok_or_else(|| Error::config("backup file has no parent folder"))?;
    let file = dest
        .file_name()
        .ok_or_else(|| Error::config("backup file has no name"))?
        .to_string_lossy()
        .to_string();
    let mut manifest = load_manifest(dir);
    manifest.version = manifest_version();
    manifest.entries.retain(|entry| entry.file != file);
    manifest.entries.push(BackupEntry {
        file,
        engine: engine.to_string(),
        database: database.to_string(),
        created_at: now_parts().0,
    });
    save_manifest(dir, &manifest)
}

/// Apakah nama berkas mengikuti pola buatan Larasan:
/// `mysql-<database>-<angka>[-<angka>[-<angka>]].sql`.
///
/// Nama dari versi yang masih memakai PostgreSQL (`postgres-...sql`) sengaja
/// tidak dikenali di sini: fungsi ini khusus berkas MariaDB. Rotasi memakai
/// [`is_app_backup_name_mesin`], yang mengenali awalan mesin mana pun.
pub fn is_app_backup_name(name: &str) -> bool {
    let Some(rest) = name.strip_suffix(".sql") else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("mysql-") else {
        return false;
    };
    let segments: Vec<&str> = rest.split('-').collect();
    if segments.len() < 2 {
        return false;
    }
    let mut numeric_tail = 0;
    for segment in segments.iter().rev() {
        if !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()) {
            numeric_tail += 1;
        } else {
            break;
        }
    }
    numeric_tail >= 1 && segments.len() > numeric_tail
}

/// Varian per mesin dari [`is_app_backup_name`]: awalan nama mesin ikut
/// diperiksa, jadi backup PostgreSQL dikenali sebagai milik kita tanpa
/// membuat [`is_app_backup_name`] (khusus MariaDB) berubah arti.
pub fn is_app_backup_name_mesin(name: &str, engine: &str) -> bool {
    match name.strip_prefix(engine) {
        Some(rest) => is_app_backup_name(&format!("mysql{rest}")),
        None => false,
    }
}

/// Menyisakan `keep` backup terbaru, sisanya dihapus. Hanya berkas buatan
/// Larasan yang dipertimbangkan, dan backup terbaru tidak pernah dihapus.
pub fn prune(dir: &Path, keep: usize) -> Result<Vec<PathBuf>> {
    prune_mesin(dir, keep, ENGINE)
}

/// Rotasi per mesin: hitungan `keep` berlaku untuk satu mesin saja.
///
/// Dulu satu hitungan dipakai bersama, jadi aktivitas MariaDB bisa memangkas
/// habis backup PostgreSQL (dan sebaliknya) walau pengguna mengira tiap mesin
/// menyimpan jumlah yang sama.
/// Mesin dan nama database yang dibaca dari nama berkas backup Larasan.
///
/// Bentuknya `<mesin>-<database>-<angka>[-<angka>...].sql`. `None` berarti nama
/// itu bukan buatan Larasan, jadi berkasnya bukan milik Larasan.
pub fn mesin_dan_database_dari_nama(name: &str) -> Option<(String, String)> {
    let tanpa_ekstensi = name.strip_suffix(".sql")?;
    let (mesin, sisa) = tanpa_ekstensi.split_once('-')?;
    if mesin != ENGINE && mesin != ENGINE_POSTGRES {
        return None;
    }
    let segmen: Vec<&str> = sisa.split('-').collect();
    if segmen.iter().any(|segmen| segmen.is_empty()) {
        return None;
    }
    let mut numerik = 0;
    for segmen in segmen.iter().rev() {
        if segmen.chars().all(|c| c.is_ascii_digit()) {
            numerik += 1;
        } else {
            break;
        }
    }
    if numerik == 0 || segmen.len() == numerik {
        return None;
    }
    let database = segmen[..segmen.len() - numerik].join("-");
    if validate_database(&database).is_err() {
        return None;
    }
    Some((mesin.to_string(), database))
}

/// Mencatat berkas backup yang cocok pola nama Larasan tetapi belum ada di
/// manifest, supaya rotasi punya sumber yang benar: manifest, bukan tebakan
/// dari nama.
///
/// Berkas yang namanya tidak cocok pola tidak pernah diadopsi. Galatnya
/// dikembalikan kalau manifest tidak bisa ditulis, dan pemanggil memakai itu
/// sebagai alasan untuk tidak memangkas apa pun pada putaran itu.
fn adopsi_berkas(
    dir: &Path,
    manifest: &mut BackupManifest,
    simpan: &dyn Fn(&BackupManifest) -> Result<()>,
) -> Result<usize> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(Error::io(dir, err)),
    };
    let mut jumlah = 0usize;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Some((mesin, database)) = mesin_dan_database_dari_nama(&name) else {
            continue;
        };
        if manifest.entries.iter().any(|entry| entry.file == name) {
            continue;
        }
        let created_at = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|waktu| waktu.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|durasi| durasi.as_secs())
            .unwrap_or_else(|| now_parts().0);
        manifest.entries.push(BackupEntry {
            file: name,
            engine: mesin,
            database,
            created_at,
        });
        jumlah += 1;
    }
    if jumlah > 0 {
        manifest.version = manifest_version();
        simpan(manifest)?;
    }
    Ok(jumlah)
}

/// Rotasi per mesin, hanya dari catatan manifest.
///
/// Berkas yang cocok pola nama Larasan tetapi belum tercatat diadopsi lebih
/// dulu; berkas yang tidak cocok pola tidak pernah disentuh. Kalau adopsi
/// gagal (mis. manifest tidak bisa ditulis), tidak ada yang dipangkas pada
/// putaran itu: menumpuk lebih baik daripada menghapus berkas yang tidak
/// tercatat.
pub fn prune_mesin(dir: &Path, keep: usize, engine: &str) -> Result<Vec<PathBuf>> {
    prune_mesin_dengan(dir, keep, engine, &|manifest| save_manifest(dir, manifest))
}

/// Isi `prune_mesin`, dengan penyimpan manifest yang bisa diganti.
///
/// Dipisah supaya uji bisa membuktikan satu janji yang tidak bisa dibuktikan
/// lewat sistem berkas saja: kalau penulisan manifest gagal SESUDAH adopsi,
/// tidak satu berkas pun dipangkas pada putaran itu.
fn prune_mesin_dengan(
    dir: &Path,
    keep: usize,
    engine: &str,
    simpan: &dyn Fn(&BackupManifest) -> Result<()>,
) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Error::io(dir, err)),
    };
    let (mut manifest, keadaan) = baca_manifest(dir);
    if let ManifestState::Rusak(pesan) = keadaan {
        // Manifest rusak berarti isinya tidak bisa dipercaya. Mengadopsi di
        // atasnya akan menimpa catatan lama, jadi tidak ada yang disentuh.
        return Err(Error::msg(format!(
            "the backup manifest could not be read, so no backup was rotated this time: {pesan}"
        )));
    }
    adopsi_berkas(dir, &mut manifest, simpan)?;
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(dasar) = name.strip_suffix(".part") {
            // Sisa dump yang terputus. Hanya berkas yang namanya pola buatan
            // Larasan yang boleh dibuang: folder ini folder backup, dan
            // `apa-saja.part` milik pengguna tidak boleh ikut hilang hanya
            // karena namanya berakhiran .part.
            if mesin_dan_database_dari_nama(dasar).is_none() {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            let umur = std::time::SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default();
            if umur > std::time::Duration::from_secs(24 * 60 * 60) {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        // Hanya berkas yang TERCATAT di manifest untuk mesin ini yang ikut
        // rotasi. Pola nama dipakai saat adopsi, bukan saat menghapus.
        let tercatat = manifest
            .entries
            .iter()
            .any(|entry| entry.file == name && entry.engine == engine);
        if !tercatat {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        files.push((modified, path));
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let keep = keep.max(1);
    let mut removed = Vec::new();
    for (_, path) in files.into_iter().skip(keep) {
        std::fs::remove_file(&path).map_err(|e| Error::io(&path, e))?;
        removed.push(path);
    }
    if !removed.is_empty() {
        manifest
            .entries
            .retain(|entry| !removed.iter().any(|path| path.ends_with(&entry.file)));
        simpan(&manifest)?;
    }
    Ok(removed)
}

/// Rencana restore yang sudah divalidasi: database, mesin, dan berkas dump.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestorePlan {
    pub database: String,
    pub engine: String,
    pub dump: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variabel lingkungan tambahan (mis. MYSQL_PWD untuk restore).
    pub env: Vec<(String, String)>,
    pub database: String,
    pub dump: PathBuf,
}

/// Hasil restore yang dilaporkan ke UI: berkas yang dipulihkan dan cadangan
/// pengaman isi lama (kalau berhasil dibuat).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreReport {
    pub database: String,
    pub engine: String,
    pub dump: PathBuf,
    /// Berkas cadangan pengaman yang benar-benar ada sesudah ditulis.
    pub safety_backup: Option<PathBuf>,
    /// Ukuran berkas itu, dibaca dari berkasnya. Angka ini yang membuat klaim
    /// "isinya sudah disimpan" bisa diperiksa, bukan hanya dijanjikan.
    pub safety_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreMarker {
    pub database: String,
    pub engine: String,
    pub dump: String,
    pub started_at: u64,
}

pub fn validate_database(database: &str) -> Result<String> {
    let trimmed = database.trim();
    if trimmed.is_empty() {
        return Err(Error::config("database name must not be empty"));
    }
    if trimmed.len() > 64 {
        return Err(Error::config("database name must be at most 64 characters"));
    }
    let sah = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$' | '.'));
    if !sah {
        return Err(Error::config(format!(
            "database name '{database}' contains characters that are not allowed"
        )));
    }
    Ok(trimmed.to_string())
}

/// Memvalidasi permintaan restore sebelum satu perintah pun dijalankan.
/// `confirmed` hanya boleh true kalau pengguna sudah menyetujui penimpaan
/// secara eksplisit untuk database itu.
pub fn plan_restore(
    layout: &Layout,
    engine: &str,
    database: &str,
    dump: &Path,
    confirmed: bool,
) -> Result<RestorePlan> {
    if !confirmed {
        return Err(Error::config(
            "restoring a database overwrites its contents; confirm the database name explicitly first"
                .to_string(),
        ));
    }
    validate_engine(engine)?;
    let database = validate_database(database)?;
    let backups = layout.backups();
    let kanonik_backups = std::fs::canonicalize(&backups).map_err(|e| Error::io(&backups, e))?;
    let kanonik_dump = std::fs::canonicalize(dump).map_err(|e| Error::io(dump, e))?;
    if !kanonik_dump.starts_with(&kanonik_backups) {
        return Err(Error::config(format!(
            "{} is not a Larasan backup file",
            dump.display()
        )));
    }
    if !kanonik_dump.is_file() {
        return Err(Error::config(format!("{} is not a file", dump.display())));
    }
    let name = kanonik_dump
        .file_name()
        .ok_or_else(|| Error::config("backup file has no name"))?
        .to_string_lossy()
        .to_string();
    let (manifest, keadaan) = baca_manifest(&backups);
    // B-20: manifest yang rusak dilaporkan sebagai rusak, bukan sebagai "tidak
    // tercatat". Berkas cadangannya utuh; yang tidak terbaca hanya catatannya.
    if let ManifestState::Rusak(sebab) = &keadaan {
        return Err(Error::config(format!(
            "the backup manifest {} cannot be read ({sebab}), so Larasan cannot tell which database {name} belongs to. The backup file itself is intact: repair or move the manifest aside, then restore again",
            manifest_path(&backups).display()
        )));
    }
    let entry = manifest
        .entries
        .iter()
        .find(|entry| entry.file == name)
        .ok_or_else(|| {
            Error::config(format!(
                "{name} is not listed in the backup manifest, so Larasan cannot tell which database it belongs to"
            ))
        })?;
    if entry.engine != engine {
        return Err(Error::config(format!(
            "{name} is a {} backup, not {engine}",
            entry.engine
        )));
    }
    // Lapis kedua: nama berkas Larasan selalu dimulai nama mesinnya. Manifest
    // yang salah mencatat (mis. dari versi sebelum perbaikan) tidak boleh
    // membuat dump PostgreSQL dipulihkan ke MariaDB, atau sebaliknya.
    if let Some((mesin_nama, _)) = mesin_dan_database_dari_nama(&name) {
        if mesin_nama != engine {
            return Err(Error::config(format!(
                "{name} is a {mesin_nama} backup, not {engine}"
            )));
        }
    }
    if entry.database != database {
        return Err(Error::config(format!(
            "{name} belongs to database {}, not {database}",
            entry.database
        )));
    }
    verify_dump_mesin(&kanonik_dump, engine)?;
    Ok(RestorePlan {
        database,
        engine: engine.to_string(),
        dump: kanonik_dump,
    })
}

/// B-20: jalur pemulihan paksa untuk manifest yang tidak terbaca.
///
/// Berkas cadangan tetap utuh walau catatannya rusak, jadi pengguna harus bisa
/// memulihkannya. Bedanya dengan `plan_restore`: di sini Larasan tidak bisa
/// memastikan sendiri berkas itu milik database mana, jadi pengguna yang
/// menyebutkannya, dan `confirmed` wajib true. Isi berkasnya tetap diperiksa
/// (`verify_dump`), supaya berkas terpotong tetap ditolak.
pub fn plan_restore_paksa(
    layout: &Layout,
    database: &str,
    dump: &Path,
    confirmed: bool,
) -> Result<RestorePlan> {
    if !confirmed {
        return Err(Error::config(
            "restoring a database overwrites its contents; confirm the database name explicitly first"
                .to_string(),
        ));
    }
    let database = validate_database(database)?;
    let backups = layout.backups();
    let kanonik_backups = std::fs::canonicalize(&backups).map_err(|e| Error::io(&backups, e))?;
    let kanonik_dump = std::fs::canonicalize(dump).map_err(|e| Error::io(dump, e))?;
    if !kanonik_dump.starts_with(&kanonik_backups) {
        return Err(Error::config(format!(
            "{} is not a Larasan backup file",
            dump.display()
        )));
    }
    if !kanonik_dump.is_file() {
        return Err(Error::config(format!("{} is not a file", dump.display())));
    }
    verify_dump(&kanonik_dump)?;
    Ok(RestorePlan {
        database,
        engine: ENGINE.to_string(),
        dump: kanonik_dump,
    })
}

/// Berkas `.sql` di folder cadangan yang tidak tercatat di manifest.
///
/// Dipakai saat manifest rusak: daftar biasa kosong, sedangkan berkasnya masih
/// ada dan masih bisa dipulihkan lewat jalur paksa.
pub fn berkas_tanpa_manifest(dir: &Path) -> Vec<(String, u64)> {
    let mut hasil: Vec<(String, u64)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return hasil;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".sql") || name.ends_with(".partial.sql") {
            continue;
        }
        let ukuran = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        hasil.push((name, ukuran));
    }
    // Nama berkas memuat waktu pembuatannya, jadi urutan nama menurun sama
    // dengan urutan terbaru dulu.
    hasil.sort_by(|left, right| right.0.cmp(&left.0));
    hasil
}

pub fn mysql_restore(
    layout: &Layout,
    mysql_root: &Path,
    settings: &Settings,
    plan: &RestorePlan,
) -> RestoreCommand {
    RestoreCommand {
        env: mysql_env(layout),
        program: mysql_root.join("bin").join(platform::exe_name("mysql")),
        args: vec![
            "--host=127.0.0.1".to_string(),
            format!("--port={}", settings.mysql_port),
            "--user=root".to_string(),
            "--default-character-set=utf8mb4".to_string(),
            // Pemisah opsi, sama seperti mysqldump: nama database yang dimulai
            // tanda hubung bukan opsi.
            "--".to_string(),
            plan.database.clone(),
        ],
        database: plan.database.clone(),
        dump: plan.dump.clone(),
    }
}

/// Perintah pemulihan PostgreSQL: `psql` membaca dump dari stdin.
///
/// Dump Larasan untuk PostgreSQL adalah keluaran `pg_dump` biasa (teks SQL),
/// jadi yang menjalankannya `psql`, bukan `pg_restore`. Sandi sambungan lewat
/// `PGPASSWORD` di lingkungan, tidak pernah di argumen; nama database tujuan
/// disebut di argumen karena itu bukan rahasia.
pub fn postgres_restore(
    layout: &Layout,
    postgres_root: &Path,
    port: u16,
    plan: &RestorePlan,
) -> RestoreCommand {
    RestoreCommand {
        env: crate::postgres::psql_env(layout),
        program: postgres_root.join("bin").join(platform::exe_name("psql")),
        args: vec![
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "--username".to_string(),
            "postgres".to_string(),
            "--dbname".to_string(),
            plan.database.clone(),
            "--no-psqlrc".to_string(),
            "--quiet".to_string(),
            "--set".to_string(),
            "ON_ERROR_STOP=1".to_string(),
            // Dump dibaca dari stdin, sama seperti jalur MariaDB.
            "--file".to_string(),
            "-".to_string(),
        ],
        database: plan.database.clone(),
        dump: plan.dump.clone(),
    }
}

/// Menjalankan restore. Dump dikirim ke klien MariaDB lewat stdin.
pub fn run_restore(command: &RestoreCommand) -> Result<()> {
    if !command.program.exists() {
        return Err(Error::process(format!(
            "restore program not found: {}",
            command.program.display()
        )));
    }
    let mut process = Command::new(&command.program);
    for (key, value) in &command.env {
        process.env(key, value);
    }
    process
        .args(&command.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let file = std::fs::File::open(&command.dump).map_err(|e| Error::io(&command.dump, e))?;
    process.stdin(Stdio::from(file));
    platform::hide_console(&mut process);
    let output = process
        .output()
        .map_err(|e| Error::process(format!("could not run the restore: {e}")))?;
    if !output.status.success() {
        return Err(Error::process(format!(
            "restoring database {} failed ({}): {}",
            command.database,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// Penanda restore yang sedang berjalan. Kalau aplikasi berhenti di tengah
/// restore, penanda ini tertinggal supaya UI bisa memberi tahu pengguna bahwa
/// database mungkin belum utuh.
pub fn pending_restore(layout: &Layout) -> Option<RestoreMarker> {
    let text = std::fs::read_to_string(layout.backups().join(RESTORE_MARKER)).ok()?;
    serde_json::from_str(&text).ok()
}

fn begin_restore(layout: &Layout, plan: &RestorePlan) -> Result<()> {
    let marker = RestoreMarker {
        database: plan.database.clone(),
        engine: plan.engine.clone(),
        dump: plan.dump.to_string_lossy().to_string(),
        started_at: now_parts().0,
    };
    let text = serde_json::to_string_pretty(&marker)
        .map_err(|e| Error::msg(format!("could not write the restore marker: {e}")))?;
    crate::paths::write_atomic(&layout.backups().join(RESTORE_MARKER), text.as_bytes())
}

fn finish_restore(layout: &Layout) -> Result<()> {
    remove_if_exists(&layout.backups().join(RESTORE_MARKER))
}

/// Restore penuh: tulis penanda, jalankan perintah, bersihkan penanda kalau
/// berhasil. Kalau gagal, penanda dibiarkan sebagai bukti keadaan yang perlu
/// diperiksa pengguna.
pub fn restore(layout: &Layout, plan: &RestorePlan, command: &RestoreCommand) -> Result<()> {
    begin_restore(layout, plan)?;
    run_restore(command)?;
    finish_restore(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_menyisakan_yang_terbaru() {
        let dir = tempfile::tempdir().expect("tempdir");
        for index in 0..5 {
            berkas_backup(
                dir.path(),
                &format!("mysql-db-17000000{index:02}.sql"),
                index as u64,
            );
        }
        let removed = prune(dir.path(), 2).expect("prune");
        assert_eq!(removed.len(), 3);
        // Yang tersisa harus yang paling baru, bukan sekadar dua berkas apa pun:
        // urutannya yang diuji, jadi namanya yang diperiksa.
        let mut tersisa: Vec<String> = std::fs::read_dir(dir.path())
            .expect("baca")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|nama| nama.ends_with(".sql"))
            .collect();
        tersisa.sort();
        assert_eq!(
            tersisa,
            vec![
                "mysql-db-1700000003.sql".to_string(),
                "mysql-db-1700000004.sql".to_string()
            ],
            "dua berkas terbaru harus tersisa"
        );
        let left = std::fs::read_dir(dir.path())
            .expect("baca")
            .filter(|entry| {
                entry
                    .as_ref()
                    .map(|entry| entry.file_name().to_string_lossy().ends_with(".sql"))
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(left, 2);
    }

    #[test]
    fn prune_mengabaikan_file_lain() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("catatan.txt"), "x").expect("tulis");
        let removed = prune(dir.path(), 0).expect("prune");
        assert!(removed.is_empty());
        assert!(dir.path().join("catatan.txt").exists());
    }

    #[test]
    fn dump_dengan_program_hilang_error_jelas() {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = BackupCommand {
            env: Vec::new(),
            program: dir.path().join("missing.exe"),
            args: vec![],
            dest: dir.path().join("hasil.sql"),
            database: "uji".to_string(),
            log_path: dir.path().join("backup.log"),
            engine: ENGINE.to_string(),
        };
        let result = run(&command);
        assert!(matches!(result, Err(Error::Process(_))));
    }

    #[cfg(unix)]
    #[test]
    fn run_memeriksa_hasil_tidak_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("hasil.sql");
        let partial = partial_path(&dest);
        let command = BackupCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".to_string(),
                format!("printf 'CREATE TABLE x();' > {}", partial.display()),
            ],
            dest: dest.clone(),
            database: "uji".to_string(),
            log_path: dir.path().join("backup.log"),
            engine: ENGINE.to_string(),
        };
        let path = run(&command).expect("jalan");
        assert!(path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn run_menolak_hasil_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("kosong.sql");
        let partial = partial_path(&dest);
        let command = BackupCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), format!(": > {}", partial.display())],
            dest: dest.clone(),
            database: "uji".to_string(),
            log_path: dir.path().join("backup.log"),
            engine: ENGINE.to_string(),
        };
        let result = run(&command);
        assert!(matches!(result, Err(Error::Process(_))));
    }

    #[cfg(unix)]
    #[test]
    fn dump_gagal_memberi_kalimat_yang_bisa_dimengerti() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("blog.sql");
        let log = dir.path().join("logs").join("backup.log");
        let command = BackupCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".to_string(),
                "printf 'mysqldump: Got error: 1045: Access denied for user root at localhost\\n' >&2; exit 2"
                    .to_string(),
            ],
            dest,
            database: "blog".to_string(),
            log_path: log.clone(),
            engine: ENGINE.to_string(),
        };
        let err = run(&command).expect_err("dump gagal");
        let pesan = err.to_string();
        println!("PESAN GALAT: {pesan}");
        assert!(pesan.contains("Backup of database blog failed"), "{pesan}");
        assert!(pesan.contains("could not read the database"), "{pesan}");
        assert!(pesan.contains("backup.log"), "{pesan}");
        assert!(
            !pesan.contains("Got error"),
            "keluaran mentah tidak boleh jadi satu-satunya pesan: {pesan}"
        );
        let isi = std::fs::read_to_string(&log).expect("log backup");
        println!("ISI LOG: {}", isi.trim());
        assert!(isi.contains("Got error: 1045"), "{isi}");
        assert!(isi.contains("database blog"), "{isi}");
    }

    fn path_dari_args(command: &BackupCommand) -> String {
        for arg in &command.args {
            if let Some(rest) = arg.strip_prefix("--result-file=") {
                return rest.to_string();
            }
        }
        panic!("perintah dump tidak punya path keluaran");
    }

    #[test]
    fn dump_mysql_menulis_ke_berkas_part() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let command = mysql_dump(&layout, &Settings::default(), dir.path(), "blog");
        let out = path_dari_args(&command);
        assert!(
            out.ends_with(".part"),
            "dump harus ditulis ke berkas .part: {out}"
        );
        assert_eq!(
            command.dest,
            layout
                .backups()
                .join(command.dest.file_name().expect("nama"))
        );
        assert!(command
            .dest
            .file_name()
            .expect("nama")
            .to_string_lossy()
            .ends_with(".sql"));
    }

    #[test]
    fn nama_database_tidak_bisa_menjadi_opsi_mysqldump() {
        // P3: nama database yang dimulai tanda hubung tidak boleh dibaca
        // mysqldump sebagai opsi.
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let command = mysql_dump(&layout, &Settings::default(), dir.path(), "--help");
        let pemisah = command
            .args
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or_else(|| {
                panic!("perintah dump harus punya pemisah opsi: {:?}", command.args)
            });
        assert_eq!(
            command.args.get(pemisah + 1).map(String::as_str),
            Some("--help"),
            "nama database harus sesudah pemisah: {:?}",
            command.args
        );
        assert_eq!(
            pemisah + 2,
            command.args.len(),
            "nama database harus argumen terakhir: {:?}",
            command.args
        );
    }

    #[test]
    fn perintah_restore_juga_memisahkan_nama_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let plan = RestorePlan {
            database: "--help".to_string(),
            engine: "mysql".to_string(),
            dump: dir.path().join("mysql-uji-1700000000.sql"),
        };
        let mysql = mysql_restore(&layout, dir.path(), &Settings::default(), &plan);
        let pemisah = mysql
            .args
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or_else(|| {
                panic!(
                    "perintah restore harus punya pemisah opsi: {:?}",
                    mysql.args
                )
            });
        assert_eq!(
            mysql.args.get(pemisah + 1).map(String::as_str),
            Some("--help"),
            "nama database harus sesudah pemisah: {:?}",
            mysql.args
        );
        assert_eq!(
            pemisah + 2,
            mysql.args.len(),
            "nama database harus argumen terakhir: {:?}",
            mysql.args
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_menolak_dump_terpotong_di_tengah() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut command = mysql_dump(&layout, &Settings::default(), dir.path(), "blog");
        let out = path_dari_args(&command);
        command.program = PathBuf::from("/bin/sh");
        command.args = vec![
            "-c".to_string(),
            format!("printf 'INSERT INTO t VALUES (1,2' > {out}"),
        ];

        let result = run(&command);
        assert!(
            matches!(result, Err(Error::Process(_))),
            "dump yang berhenti di tengah pernyataan harus ditolak"
        );
        assert!(
            !command.dest.exists(),
            "dump rusak tidak boleh memakai nama akhir"
        );
        assert!(
            !PathBuf::from(format!("{}.part", command.dest.display())).exists(),
            "berkas .part harus dibersihkan"
        );
    }

    #[test]
    fn nama_berkas_backup_unik_dan_aman() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let pertama = backup_file(&layout, "blog", "mysql");
        let kedua = backup_file(&layout, "blog", "mysql");
        assert_ne!(
            pertama, kedua,
            "dua backup dalam detik yang sama tidak boleh saling menimpa"
        );

        let aneh = backup_file(&layout, "db*?|name", "mysql");
        let nama = aneh
            .file_name()
            .expect("nama")
            .to_string_lossy()
            .to_string();
        for karakter in ['*', '?', '|', '<', '>', ':', '"', '/', '\\'] {
            assert!(
                !nama.contains(karakter),
                "nama berkas masih memuat {karakter}: {nama}"
            );
        }
        assert!(nama.starts_with("mysql-"));
        assert!(nama.ends_with(".sql"));
    }

    /// Membuat berkas cadangan dengan waktu modifikasi yang ditentukan.
    ///
    /// Waktu diatur eksplisit, bukan dengan tidur di antara penulisan: prune
    /// menentukan "terbaru" dari waktu modifikasi, dan jeda tidur bergantung
    /// pada granularitas timestamp sistem berkas. Di sistem berkas dengan
    /// granularitas satu detik, jeda 15 ms bisa jatuh di detik yang sama dan
    /// urutannya jadi tidak pasti.
    fn berkas_backup(dir: &Path, nama: &str, detik: u64) {
        let path = dir.join(nama);
        std::fs::write(&path, "isi").expect("tulis");
        let waktu = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + detik);
        let berkas = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("buka");
        berkas.set_modified(waktu).expect("atur waktu modifikasi");
    }

    #[test]
    fn prune_tidak_menghapus_berkas_pengguna() {
        let dir = tempfile::tempdir().expect("tempdir");
        for nama in ["catatan.sql", "manual.dump", "arsip.backup", "db-lama.sql"] {
            std::fs::write(dir.path().join(nama), "milik pengguna").expect("tulis");
        }
        for detik in 0..4 {
            berkas_backup(
                dir.path(),
                &format!("mysql-blog-17000000{detik:02}.sql"),
                detik as u64,
            );
        }

        // Berkas pola Larasan yang belum tercatat D I A D O P S I dulu, baru
        // ikut rotasi. Dulu uji ini menuntut berkas tanpa catatan manifest
        // dihapus langsung dari pola namanya; sekarang yang dibuktikan adalah
        // adopsinya, dan berkas pengguna tetap tidak tersentuh.
        assert!(
            load_manifest(dir.path()).entries.is_empty(),
            "awal uji: manifest harus kosong"
        );
        let removed = prune(dir.path(), 1).expect("prune");
        for nama in ["catatan.sql", "manual.dump", "arsip.backup", "db-lama.sql"] {
            assert!(
                dir.path().join(nama).exists(),
                "berkas pengguna {nama} tidak boleh dihapus"
            );
        }
        assert_eq!(removed.len(), 3);
        assert!(removed.iter().all(|path| path
            .file_name()
            .map(|name| name.to_string_lossy().starts_with("mysql-blog-"))
            .unwrap_or(false)));

        let manifest = load_manifest(dir.path());
        let sisa = manifest
            .entries
            .iter()
            .find(|entry| entry.file == "mysql-blog-1700000003.sql")
            .expect("berkas yang tersisa harus tercatat di manifest sesudah adopsi");
        assert_eq!(sisa.engine, ENGINE);
        assert_eq!(sisa.database, "blog");
        for nama in ["catatan.sql", "manual.dump", "arsip.backup", "db-lama.sql"] {
            assert!(
                !manifest.entries.iter().any(|entry| entry.file == nama),
                "berkas pengguna {nama} tidak boleh diadopsi"
            );
        }
    }

    /// Adopsi mencatat mesin dan nama database yang dibaca dari nama berkas,
    /// dan tidak menghapus apa pun.
    #[test]
    fn adopsi_mencatat_mesin_dan_database_dari_nama() {
        let dir = tempfile::tempdir().expect("tempdir");
        for nama in [
            "mysql-blog-1700000000.sql",
            "postgres-toko-1700000001.sql",
            "mysql-toko_2026-1700000002.sql",
        ] {
            std::fs::write(dir.path().join(nama), "isi").expect("tulis");
        }
        let dihapus = prune_mesin(dir.path(), 10, ENGINE).expect("prune");
        assert!(dihapus.is_empty(), "keep=10 tidak boleh menghapus apa pun");

        let manifest = load_manifest(dir.path());
        let cari = |nama: &str| {
            manifest
                .entries
                .iter()
                .find(|entry| entry.file == nama)
                .unwrap_or_else(|| panic!("{nama} harus tercatat"))
                .clone()
        };
        assert_eq!(cari("mysql-blog-1700000000.sql").engine, ENGINE);
        assert_eq!(cari("mysql-blog-1700000000.sql").database, "blog");
        assert_eq!(cari("postgres-toko-1700000001.sql").engine, ENGINE_POSTGRES);
        assert_eq!(cari("postgres-toko-1700000001.sql").database, "toko");
        assert_eq!(cari("mysql-toko_2026-1700000002.sql").database, "toko_2026");
    }

    /// Berkas yang namanya tidak cocok pola tidak pernah diadopsi dan tidak
    /// pernah disentuh rotasi.
    #[test]
    fn berkas_tak_cocok_pola_tidak_pernah_diadopsi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let asing = [
            "catatan.sql",
            "mysql-.sql",
            "mysql-tanpa-angka.sql",
            "mysql--1700000000.sql",
            "mysql--1700000001.sql",
            "mysql-blog-1700000000.sql.bak",
            "lain-1700000000.sql",
            "postgres-1700000000.sql",
        ];
        for nama in asing {
            std::fs::write(dir.path().join(nama), "isi").expect("tulis");
        }
        let dihapus = prune_mesin(dir.path(), 0, ENGINE).expect("prune");
        assert!(dihapus.is_empty(), "tidak ada yang boleh dihapus");
        assert!(
            load_manifest(dir.path()).entries.is_empty(),
            "tidak ada yang boleh diadopsi: {:?}",
            load_manifest(dir.path()).entries
        );
        for nama in asing {
            assert!(
                dir.path().join(nama).exists(),
                "berkas {nama} tidak boleh disentuh"
            );
        }
    }

    /// Manifest yang rusak tidak boleh ditimpa dengan hasil adopsi, dan tidak
    /// boleh ada yang dipangkas: isinya tidak bisa dipercaya.
    #[test]
    fn manifest_rusak_tidak_diadopsi_dan_tidak_memangkas() {
        let dir = tempfile::tempdir().expect("tempdir");
        for detik in 0..3 {
            berkas_backup(
                dir.path(),
                &format!("mysql-toko-17000000{detik:02}.sql"),
                detik as u64,
            );
        }
        std::fs::write(manifest_path(dir.path()), "{rusak").expect("manifest rusak");

        let hasil = prune_mesin(dir.path(), 1, ENGINE);
        assert!(hasil.is_err(), "manifest rusak harus dilaporkan");
        assert_eq!(
            std::fs::read_to_string(manifest_path(dir.path())).expect("manifest"),
            "{rusak",
            "manifest rusak tidak boleh ditimpa hasil adopsi"
        );
        for detik in 0..3 {
            assert!(
                dir.path()
                    .join(format!("mysql-toko-17000000{detik:02}.sql"))
                    .exists(),
                "tidak satu pun boleh dihapus saat manifest rusak"
            );
        }
    }

    /// Kalau penulisan manifest gagal SESUDAH adopsi, tidak ada yang
    /// dipangkas pada putaran itu - walaupun manifest sudah berisi entri yang
    /// seharusnya dipangkas.
    ///
    /// Penyimpan manifest diganti dengan yang selalu gagal, karena kegagalan
    /// tulis di tengah tidak bisa disiapkan lewat sistem berkas: nama berkas
    /// sementara memuat PID dan nomor urut.
    #[test]
    fn adopsi_gagal_tidak_memangkas_apa_pun() {
        let dir = tempfile::tempdir().expect("tempdir");
        for detik in 0..3u64 {
            berkas_backup(
                dir.path(),
                &format!("mysql-toko-17000000{detik:02}.sql"),
                detik,
            );
        }
        // Manifest sudah berisi ketiga berkas: tanpa penjagaan, keep=1 akan
        // menghapus dua di antaranya.
        let mut manifest = BackupManifest::default();
        for detik in 0..3u64 {
            manifest.entries.push(BackupEntry {
                file: format!("mysql-toko-17000000{detik:02}.sql"),
                engine: ENGINE.to_string(),
                database: "toko".to_string(),
                created_at: 1_700_000_000 + detik,
            });
        }
        save_manifest(dir.path(), &manifest).expect("manifest awal");
        // Satu berkas baru yang cocok pola: adopsi harus menulis manifest.
        berkas_backup(dir.path(), "mysql-toko-1700000003.sql", 3);

        let gagal = |_: &BackupManifest| -> Result<()> {
            Err(Error::msg("the backup manifest could not be written"))
        };
        let hasil = prune_mesin_dengan(dir.path(), 1, ENGINE, &gagal);
        assert!(hasil.is_err(), "adopsi yang gagal harus dilaporkan");
        for detik in 0..4u64 {
            assert!(
                dir.path()
                    .join(format!("mysql-toko-17000000{detik:02}.sql"))
                    .exists(),
                "tidak satu pun boleh dihapus kalau adopsi gagal"
            );
        }
        // Manifest di disk tidak berubah: adopsi yang gagal tidak boleh
        // meninggalkan catatan setengah jalan.
        assert_eq!(
            load_manifest(dir.path()).entries.len(),
            3,
            "manifest tidak boleh berubah kalau penulisannya gagal"
        );
    }

    /// Berkas .part hanya dibersihkan kalau namanya pola buatan Larasan.
    #[test]
    fn part_larasan_saja_yang_dibersihkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lama = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        let tulis_part = |nama: &str, waktu: std::time::SystemTime| {
            let path = dir.path().join(nama);
            std::fs::write(&path, "sisa").expect("tulis");
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("buka")
                .set_modified(waktu)
                .expect("waktu");
        };
        tulis_part("catatan.part", lama);
        tulis_part("database-pengguna.sql.part", lama);
        tulis_part("mysql-toko-1700000000.sql.part", lama);
        tulis_part("postgres-toko-1700000001.sql.part", lama);
        let baru = std::time::SystemTime::now();
        tulis_part("mysql-toko-1700000002.sql.part", baru);

        let _ = prune_mesin(dir.path(), 10, ENGINE).expect("prune");

        assert!(
            dir.path().join("catatan.part").exists(),
            "berkas .part pengguna tidak boleh dihapus"
        );
        assert!(
            dir.path().join("database-pengguna.sql.part").exists(),
            "berkas .part pengguna tidak boleh dihapus"
        );
        assert!(
            !dir.path().join("mysql-toko-1700000000.sql.part").exists(),
            "sisa dump Larasan yang lama boleh dibersihkan"
        );
        assert!(
            !dir.path()
                .join("postgres-toko-1700000001.sql.part")
                .exists(),
            "sisa dump PostgreSQL Larasan yang lama boleh dibersihkan"
        );
        assert!(
            dir.path().join("mysql-toko-1700000002.sql.part").exists(),
            "sisa yang masih baru tidak boleh dihapus: prosesnya mungkin masih jalan"
        );
    }

    #[test]
    fn prune_selalu_menyisakan_yang_terbaru() {
        let dir = tempfile::tempdir().expect("tempdir");
        for detik in 0..3 {
            berkas_backup(
                dir.path(),
                &format!("mysql-toko-17000000{detik:02}.sql"),
                detik as u64,
            );
        }
        let terbaru = dir.path().join("mysql-toko-1700000002.sql");

        let removed = prune(dir.path(), 0).expect("prune");
        assert_eq!(removed.len(), 2);
        assert!(terbaru.exists(), "backup terbaru tidak boleh ikut terhapus");
    }
    fn siapkan_backup(dir: &Path, nama: &str, database: &str) -> PathBuf {
        siapkan_backup_mesin(dir, nama, database, ENGINE)
    }

    fn siapkan_backup_mesin(dir: &Path, nama: &str, database: &str, engine: &str) -> PathBuf {
        let backups = Layout::new(dir).backups();
        std::fs::create_dir_all(&backups).expect("mkdir");
        let path = backups.join(nama);
        std::fs::write(&path, b"CREATE TABLE x();\n").expect("tulis");
        record_backup(&path, database, engine).expect("manifest");
        path
    }

    /// Perintah pg_dump: sandi tidak di argumen, berkas tujuan sementara,
    /// dan pemisah opsi sebelum nama database.
    #[test]
    fn pg_dump_tidak_membawa_sandi_di_argumen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        std::fs::create_dir_all(layout.secrets()).expect("secrets");
        std::fs::write(
            crate::postgres::superuser_password_path(&layout),
            "rahasia-sekali",
        )
        .expect("sandi");
        let root = dir.path().join("pg");
        let command = postgres_dump(&layout, 5433, &root, "larasan");

        assert!(
            command.program.ends_with(platform::exe_name("pg_dump")),
            "programnya pg_dump: {}",
            command.program.display()
        );
        assert!(
            !command
                .args
                .iter()
                .any(|arg| arg.contains("rahasia-sekali")),
            "sandi tidak boleh ada di argumen: {:?}",
            command.args
        );
        assert_eq!(
            command
                .env
                .iter()
                .find(|(nama, _)| nama == "PGPASSWORD")
                .map(|(_, nilai)| nilai.as_str()),
            Some("rahasia-sekali"),
            "sandi harus lewat PGPASSWORD"
        );
        assert!(command.args.iter().any(|arg| arg == "--no-password"));
        assert_eq!(
            command.args.last().map(String::as_str),
            Some("larasan"),
            "nama database di akhir, sesudah pemisah opsi"
        );
        assert_eq!(
            command.args.iter().rev().nth(1).map(String::as_str),
            Some("--")
        );
        assert!(
            command.dest.to_string_lossy().contains("postgres-larasan"),
            "berkas backup harus menyebut mesinnya: {}",
            command.dest.display()
        );
        assert!(
            command.args.iter().any(|arg| arg.contains(".part")),
            "dump ditulis ke berkas sementara lebih dulu: {:?}",
            command.args
        );
    }

    /// Dump PostgreSQL yang selesai diterima, yang terpotong ditolak.
    #[test]
    fn dump_postgres_terpotong_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let utuh = dir.path().join("utuh.sql");
        std::fs::write(
            &utuh,
            "--\n-- PostgreSQL database dump\n--\nCREATE TABLE t (id int);\n--\n-- PostgreSQL database dump complete\n--\n",
        )
        .expect("dump utuh");
        assert!(verify_dump(&utuh).is_ok(), "dump selesai harus diterima");

        let potong = dir.path().join("potong.sql");
        std::fs::write(
            &potong,
            "--\n-- PostgreSQL database dump\n--\nCREATE TABLE t (id int\n",
        )
        .expect("dump terpotong");
        assert!(
            verify_dump(&potong).is_err(),
            "dump yang berhenti di tengah pernyataan harus ditolak"
        );
    }

    #[test]
    fn berkas_backup_postgres_lama_bukan_milik_larasan_lagi() {
        // Nama berkas dari versi yang masih memakai PostgreSQL tidak boleh
        // dikenali sebagai berkas Larasan, supaya rotasi backup tidak pernah
        // menghapusnya.
        assert!(!is_app_backup_name("postgres-toko-1700000000.sql"));
        assert!(is_app_backup_name("mysql-toko-1700000000.sql"));
        // Sejak PostgreSQL bisa dipulihkan, mesin itu sah. Yang tetap ditolak
        // adalah mesin yang tidak dikenal.
        assert!(validate_engine("postgres").is_ok());
        assert!(validate_engine("mysql").is_ok());
        assert!(validate_engine("oracle").is_err());
    }

    #[test]
    fn restore_menolak_tanpa_konfirmasi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-blog-1700000000.sql", "blog");

        let hasil = plan_restore(&layout, "mysql", "blog", &dump, false);
        assert!(
            matches!(hasil, Err(Error::Config(_))),
            "restore tanpa konfirmasi harus ditolak: {hasil:?}"
        );
    }

    #[test]
    fn restore_menolak_database_yang_salah() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-blog-1700000000.sql", "blog");

        let pesan = plan_restore(&layout, "mysql", "toko", &dump, true)
            .expect_err("database yang tidak cocok harus ditolak")
            .to_string();
        assert!(
            pesan.contains("blog"),
            "pesan harus menyebut database asal: {pesan}"
        );
        assert!(
            pesan.contains("toko"),
            "pesan harus menyebut database tujuan: {pesan}"
        );
    }

    /// B-20: manifest yang rusak dibedakan dari manifest yang tidak ada, dan
    /// pesannya menyebut kerusakan catatannya, bukan "tidak tercatat".
    #[test]
    fn manifest_rusak_dilaporkan_sebagai_rusak_bukan_sebagai_tidak_tercatat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let backups = layout.backups();
        std::fs::create_dir_all(&backups).expect("folder backup");
        let dump = backups.join("mysql-blog-1700000000.sql");
        std::fs::write(&dump, "CREATE TABLE x();\n").expect("tulis dump");
        // Manifest rusak: satu karakter saja sudah cukup.
        std::fs::write(manifest_path(&backups), "{ entries: [ oops").expect("tulis manifest");

        let (_, keadaan) = baca_manifest(&backups);
        assert!(
            matches!(keadaan, ManifestState::Rusak(_)),
            "manifest yang tidak bisa dibaca harus dilaporkan rusak: {keadaan:?}"
        );
        let pesan = plan_restore(&layout, "mysql", "blog", &dump, true)
            .expect_err("manifest rusak harus menolak dengan sebabnya")
            .to_string();
        assert!(
            pesan.contains("cannot be read"),
            "pesan harus menyebut manifestnya tidak terbaca: {pesan}"
        );
        assert!(
            pesan.contains("intact"),
            "pesan harus menyebut berkas cadangannya utuh: {pesan}"
        );
        assert!(
            !pesan.contains("not listed in the backup manifest"),
            "manifest rusak bukan berarti berkasnya tidak tercatat: {pesan}"
        );

        // Manifest yang tidak ada tetap dilaporkan hilang, bukan rusak.
        std::fs::remove_file(manifest_path(&backups)).expect("hapus manifest");
        let (_, keadaan) = baca_manifest(&backups);
        assert_eq!(keadaan, ManifestState::Hilang);
    }

    /// B-20: manifest rusak tidak boleh membuat berkas cadangan jadi tidak bisa
    /// dipulihkan sama sekali. Jalur paksa menerima berkas yang tidak tercatat,
    /// asalkan pengguna mengonfirmasi nama database tujuan, dan tetap menolak
    /// berkas terpotong.
    #[test]
    fn pemulihan_paksa_menerima_berkas_tanpa_manifest_dan_menolak_tanpa_konfirmasi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let backups = layout.backups();
        std::fs::create_dir_all(&backups).expect("folder backup");
        let dump = backups.join("mysql-blog-1700000000.sql");
        std::fs::write(&dump, "-- MariaDB dump\nCREATE TABLE x();\n").expect("tulis dump");
        std::fs::write(manifest_path(&backups), "{ entries: [ oops").expect("tulis manifest");

        // Tanpa konfirmasi, jalur paksa menolak seperti jalur biasa.
        let pesan = plan_restore_paksa(&layout, "blog", &dump, false)
            .expect_err("tanpa konfirmasi harus ditolak")
            .to_string();
        assert!(
            pesan.contains("confirm"),
            "pesan harus meminta konfirmasi: {pesan}"
        );

        // Dengan konfirmasi, berkas yang tidak tercatat tetap bisa dipulihkan.
        let plan = plan_restore_paksa(&layout, "blog", &dump, true).expect("jalur paksa");
        assert_eq!(plan.database, "blog");
        assert_eq!(plan.engine, ENGINE);
        assert_eq!(plan.dump, std::fs::canonicalize(&dump).expect("kanonik"));

        // Berkas di luar folder cadangan tetap ditolak.
        let luar = dir.path().join("salinan.sql");
        std::fs::write(&luar, "-- MariaDB dump\nCREATE TABLE x();\n").expect("tulis");
        let pesan = plan_restore_paksa(&layout, "blog", &luar, true)
            .expect_err("berkas di luar folder cadangan harus ditolak")
            .to_string();
        assert!(pesan.contains("not a Larasan backup file"), "{pesan}");

        // Berkas kosong (dump terpotong) tetap ditolak, walau manifestnya rusak.
        let kosong = backups.join("mysql-blog-1700000001.sql");
        std::fs::write(&kosong, "").expect("tulis kosong");
        assert!(
            plan_restore_paksa(&layout, "blog", &kosong, true).is_err(),
            "berkas kosong harus ditolak"
        );

        // Daftar berkas tanpa manifest menyebut kedua berkas dan tidak
        // menawarkan berkas yang sedang ditulis (.partial.sql).
        std::fs::write(backups.join("mysql-blog-1700000002.sql.partial.sql"), "x").expect("tulis");
        let daftar = berkas_tanpa_manifest(&backups);
        let nama: Vec<&str> = daftar.iter().map(|(nama, _)| nama.as_str()).collect();
        assert_eq!(
            nama,
            vec!["mysql-blog-1700000001.sql", "mysql-blog-1700000000.sql"],
            "daftar harus terbaru dulu dan tanpa berkas setengah jadi"
        );
    }

    #[test]
    fn restore_menolak_berkas_di_luar_folder_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let luar = dir.path().join("salinan.sql");
        std::fs::write(&luar, "CREATE TABLE x();\n").expect("tulis");

        let hasil = plan_restore(&layout, "mysql", "blog", &luar, true);
        assert!(hasil.is_err(), "berkas di luar folder backup harus ditolak");
    }

    #[test]
    fn restore_menolak_nama_database_tidak_sah() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-blog-1700000000.sql", "blog");

        let hasil = plan_restore(&layout, "mysql", "blog; DROP TABLE x", &dump, true);
        assert!(
            hasil.is_err(),
            "nama database dengan karakter aneh harus ditolak"
        );
        assert!(validate_database("blog_2026").is_ok());
    }

    #[test]
    fn restore_menolak_berkas_manifest_tanpa_catatan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let backups = layout.backups();
        let dump = backups.join("mysql-blog-1700000000.sql");
        std::fs::write(&dump, "CREATE TABLE x();\n").expect("tulis");

        let hasil = plan_restore(&layout, "mysql", "blog", &dump, true);
        assert!(
            hasil.is_err(),
            "berkas tanpa catatan manifest harus ditolak"
        );
    }

    #[test]
    fn perintah_restore_memakai_database_yang_benar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-toko-1700000000.sql", "toko");
        let plan = plan_restore(&layout, "mysql", "toko", &dump, true).expect("rencana");
        assert_eq!(plan.engine, "mysql");

        let mysql = mysql_restore(&layout, dir.path(), &Settings::default(), &plan);
        assert_eq!(mysql.args.last().map(String::as_str), Some("toko"));
        assert!(
            mysql.args.iter().any(|arg| arg == "--host=127.0.0.1"),
            "perintah restore harus menunjuk server lokal: {:?}",
            mysql.args
        );

        // Mesin yang tidak dikenal tetap ditolak sebelum satu perintah pun
        // disusun. Dulu baris ini menuntut mesin "postgres" ditolak; sekarang
        // PostgreSQL bisa dipulihkan, jadi yang diperiksa adalah dump MariaDB
        // yang dipilih untuk mesin PostgreSQL - dan itu harus ditolak.
        let ditolak = plan_restore(&layout, "oracle", "toko", &dump, true);
        assert!(ditolak.is_err(), "mesin yang tidak dikenal harus ditolak");
        let silang = plan_restore(&layout, ENGINE_POSTGRES, "toko", &dump, true)
            .expect_err("dump MariaDB tidak boleh dipulihkan ke PostgreSQL");
        assert!(
            silang.to_string().contains(ENGINE),
            "penolakan harus menyebut mesin dump-nya: {silang}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn restore_mysql_mengirim_dump_lewat_stdin() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-blog-1700000000.sql", "blog");
        let keluar = dir.path().join("masuk.sql");
        let command = RestoreCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), format!("cat > {}", keluar.display())],
            database: "blog".to_string(),
            dump: dump.clone(),
        };

        run_restore(&command).expect("restore");
        assert_eq!(
            std::fs::read_to_string(&keluar).expect("baca"),
            std::fs::read_to_string(&dump).expect("baca dump")
        );
    }

    #[cfg(unix)]
    #[test]
    fn restore_sukses_menghapus_penanda_dan_gagal_membiarkannya() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let dump = siapkan_backup(dir.path(), "mysql-blog-1700000000.sql", "blog");
        let plan = plan_restore(&layout, "mysql", "blog", &dump, true).expect("rencana");

        let gagal = RestoreCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), "exit 3".to_string()],
            database: "blog".to_string(),
            dump: dump.clone(),
        };
        assert!(restore(&layout, &plan, &gagal).is_err());
        let penanda = pending_restore(&layout).expect("penanda harus tertinggal");
        assert_eq!(penanda.database, "blog");
        assert_eq!(penanda.engine, "mysql");

        let sukses = RestoreCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), "exit 0".to_string()],
            database: "blog".to_string(),
            dump: dump.clone(),
        };
        restore(&layout, &plan, &sukses).expect("restore");
        assert!(pending_restore(&layout).is_none());
    }

    #[test]
    fn dump_mysql_membawa_kata_sandi_root_dari_berkas_rahasia() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = crate::paths::Layout::new(dir.path());
        layout.ensure().expect("layout");
        crate::secret::write(
            &crate::dbinit::mysql_root_password_path(&layout),
            "rahasia123\n",
        )
        .expect("tulis");
        let command = mysql_dump(&layout, &Settings::default(), dir.path(), "toko");
        assert_eq!(
            command.env,
            vec![("MYSQL_PWD".to_string(), "rahasia123".to_string())],
            "mysqldump harus menerima kata sandi root dari berkas rahasia"
        );

        // Tanpa berkas rahasia, tidak ada environment yang dipaksakan.
        std::fs::remove_file(crate::dbinit::mysql_root_password_path(&layout)).expect("hapus");
        let kosong = mysql_dump(&layout, &Settings::default(), dir.path(), "toko");
        assert!(kosong.env.is_empty());
    }
    #[test]
    fn jadwal_backup_diputuskan_dari_interval_dan_waktu_terakhir() {
        // Mati: interval 0 tidak pernah dijalankan, apa pun riwayatnya.
        assert!(!perlu_otomatis(10_000, None, 0));
        assert!(!perlu_otomatis(10_000, Some(9_000), 0));

        // Belum pernah jalan: jalankan sekarang.
        assert!(perlu_otomatis(10_000, None, 6));

        // Sudah lewat interval, dan belum.
        assert!(perlu_otomatis(10_000 + 6 * 3600, Some(10_000), 6));
        assert!(!perlu_otomatis(10_000 + 6 * 3600 - 1, Some(10_000), 6));

        // Jam mesin mundur: tidak dijalankan berulang, dan tidak panik.
        assert!(!perlu_otomatis(1_000, Some(10_000), 6));
    }

    // ==== Perbaikan audit putaran tiga (N1, N2, N4, N5, N6) ====

    /// N1: catatan backup menyebut mesin yang benar-benar menjalankan dump.
    ///
    /// Mesinnya diambil dari `BackupCommand`, jadi pemanggil tidak bisa lupa
    /// mengirimnya: perintah dump-lah yang membawanya.
    #[cfg(unix)]
    #[test]
    fn record_backup_menyebut_mesin_dari_perintahnya() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("folder");
        for (mesin, isi, harapan) in [
            (
                ENGINE_POSTGRES,
                "printf '%s\\n' '-- PostgreSQL database dump complete'".to_string(),
                ENGINE_POSTGRES,
            ),
            (
                ENGINE,
                "printf '%s\\n' 'CREATE TABLE x();'".to_string(),
                ENGINE,
            ),
        ] {
            let dest = layout
                .backups()
                .join(format!("{mesin}-toko-1700000000.sql"));
            let partial = partial_path(&dest);
            let command = BackupCommand {
                env: Vec::new(),
                program: PathBuf::from("/bin/sh"),
                args: vec!["-c".to_string(), format!("{isi} > {}", partial.display())],
                dest: dest.clone(),
                database: "toko".to_string(),
                engine: mesin.to_string(),
                log_path: layout.logs().join("backup.log"),
            };
            let hasil = run(&command).expect("dump");
            let nama = hasil
                .file_name()
                .expect("nama")
                .to_string_lossy()
                .to_string();
            let manifest = load_manifest(&layout.backups());
            let entry = manifest
                .entries
                .iter()
                .find(|entry| entry.file == nama)
                .unwrap_or_else(|| panic!("catatan untuk {nama} harus ada"));
            assert_eq!(
                entry.engine, harapan,
                "catatan {nama} harus menyebut mesin {harapan}, bukan {}",
                entry.engine
            );
        }
    }

    /// N2: daftar pulihkan menolak dump PostgreSQL, bukan hanya tidak
    /// menampilkannya.
    #[test]
    fn daftar_pulihkan_menolak_dump_postgres() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");

        // (a) manifest mencatat mesin postgres: ditolak karena mesinnya.
        let dump = siapkan_backup_mesin(
            dir.path(),
            "postgres-toko-1700000000.sql",
            "toko",
            ENGINE_POSTGRES,
        );
        let pesan = plan_restore(&layout, ENGINE, "toko", &dump, true)
            .expect_err("dump PostgreSQL harus ditolak");
        assert!(
            pesan.to_string().contains(ENGINE_POSTGRES),
            "penolakan harus menyebut mesinnya: {pesan}"
        );

        // (b) manifest salah mencatat mysql (keadaan yang dulu ditulis
        // `record_backup` untuk semua dump): tetap ditolak dari namanya.
        let dump2 =
            siapkan_backup_mesin(dir.path(), "postgres-toko-1700000001.sql", "toko", ENGINE);
        let pesan2 = plan_restore(&layout, ENGINE, "toko", &dump2, true)
            .expect_err("manifest yang salah mencatat tidak boleh meloloskan dump PostgreSQL");
        assert!(
            pesan2.to_string().contains("postgres"),
            "penolakan lapis kedua harus menyebut mesin dump-nya: {pesan2}"
        );
    }

    /// N5: kegagalan pg_dump menyebut pg_dump, bukan mysqldump.
    #[cfg(unix)]
    #[test]
    fn dump_postgres_gagal_menyebut_pg_dump() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("logs").join("backup.log");
        let command = BackupCommand {
            env: Vec::new(),
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".to_string(),
                "printf 'pg_dump: error: connection to server failed\\n' >&2; exit 1".to_string(),
            ],
            dest: dir.path().join("toko.sql"),
            database: "toko".to_string(),
            engine: ENGINE_POSTGRES.to_string(),
            log_path: log.clone(),
        };
        let err = run(&command).expect_err("dump gagal");
        let pesan = err.to_string();
        assert!(pesan.contains("pg_dump"), "harus menyebut pg_dump: {pesan}");
        assert!(
            !pesan.contains("mysqldump"),
            "tidak boleh menyebut mysqldump untuk kegagalan pg_dump: {pesan}"
        );
        let isi_log = std::fs::read_to_string(&log).expect("log");
        assert!(
            !isi_log.contains("mysqldump"),
            "log juga tidak boleh menyebut mysqldump: {isi_log}"
        );
    }

    /// N6: titik koma saja bukan bukti dump PostgreSQL selesai.
    #[test]
    fn dump_postgres_tanpa_penanda_selesai_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let potong = dir.path().join("potong.sql");
        // Berkas yang berhenti tepat sesudah satu pernyataan juga berakhir
        // dengan titik koma. Dulu itu diterima sebagai dump utuh.
        std::fs::write(&potong, "CREATE TABLE t (id int);\n").expect("tulis");
        assert!(
            verify_dump_mesin(&potong, ENGINE_POSTGRES).is_err(),
            "tanpa penanda pg_dump, dump harus dianggap gagal"
        );
        assert!(
            verify_dump(&potong).is_ok(),
            "aturan MariaDB tidak berubah: titik koma tetap sah untuk mysqldump"
        );
        assert!(verify_dump_mesin(&potong, ENGINE).is_ok());

        let utuh = dir.path().join("utuh.sql");
        std::fs::write(&utuh, "--\n-- PostgreSQL database dump complete\n--\n").expect("tulis");
        assert!(
            verify_dump_mesin(&utuh, ENGINE_POSTGRES).is_ok(),
            "dump pg_dump yang selesai harus diterima"
        );
    }

    /// N4: rotasi dihitung per mesin, bukan satu hitungan bersama.
    #[test]
    fn rotasi_backup_dihitung_per_mesin() {
        let dir = tempfile::tempdir().expect("tempdir");
        for detik in 0..3u64 {
            berkas_backup(
                dir.path(),
                &format!("mysql-toko-17000000{detik:02}.sql"),
                detik,
            );
            berkas_backup(
                dir.path(),
                &format!("postgres-toko-17000000{detik:02}.sql"),
                detik,
            );
        }

        let dihapus = prune_mesin(dir.path(), 1, ENGINE).expect("prune");
        assert_eq!(dihapus.len(), 2, "hanya backup MariaDB yang dipangkas");
        for detik in 0..3u64 {
            assert!(
                dir.path()
                    .join(format!("postgres-toko-17000000{detik:02}.sql"))
                    .exists(),
                "backup PostgreSQL tidak boleh ikut terhapus oleh rotasi MariaDB"
            );
        }
        assert!(dir.path().join("mysql-toko-1700000002.sql").exists());

        let dihapus_pg = prune_mesin(dir.path(), 1, ENGINE_POSTGRES).expect("prune");
        assert_eq!(
            dihapus_pg.len(),
            2,
            "rotasi PostgreSQL menghitung miliknya sendiri"
        );
        assert!(dir.path().join("postgres-toko-1700000002.sql").exists());
        assert!(dir.path().join("mysql-toko-1700000002.sql").exists());
    }
    /// Dump PostgreSQL diterima untuk mesin PostgreSQL, dan silang mesin
    /// ditolak dengan kalimat yang menyebut mesin dump-nya.
    #[test]
    fn pulihkan_postgres_hanya_untuk_postgres() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let pg = siapkan_backup_mesin(
            dir.path(),
            "postgres-larasan-1700000000.sql",
            "larasan",
            ENGINE_POSTGRES,
        );
        // Isi dump harus lengkap dengan penanda selesai pg_dump, sama seperti
        // berkas yang benar-benar ditulis pg_dump.
        std::fs::write(&pg, "--\n-- PostgreSQL database dump complete\n--\n").expect("isi dump");
        let plan = plan_restore(&layout, ENGINE_POSTGRES, "larasan", &pg, true)
            .expect("dump PostgreSQL harus bisa dipulihkan ke PostgreSQL");
        assert_eq!(plan.engine, ENGINE_POSTGRES);

        // Tanpa konfirmasi tetap ditolak, sama seperti MariaDB.
        assert!(
            plan_restore(&layout, ENGINE_POSTGRES, "larasan", &pg, false).is_err(),
            "konfirmasi wajib"
        );
        // Dump MariaDB tidak boleh masuk ke PostgreSQL.
        let mysql = siapkan_backup(dir.path(), "mysql-toko-1700000001.sql", "toko");
        let silang = plan_restore(&layout, ENGINE_POSTGRES, "toko", &mysql, true)
            .expect_err("dump MariaDB harus ditolak untuk mesin PostgreSQL");
        assert!(
            silang.to_string().contains(ENGINE),
            "penolakan menyebut mesin dump: {silang}"
        );
        // Dan sebaliknya.
        let balik = plan_restore(&layout, ENGINE, "larasan", &pg, true)
            .expect_err("dump PostgreSQL harus ditolak untuk mesin MariaDB");
        assert!(
            balik.to_string().contains(ENGINE_POSTGRES),
            "penolakan menyebut mesin dump: {balik}"
        );
    }

    /// Perintah psql untuk pemulihan: nama database di argumen, sandi tidak.
    #[test]
    fn perintah_restore_postgres_memakai_psql_dan_database_yang_benar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        std::fs::create_dir_all(layout.secrets()).expect("secrets");
        std::fs::write(
            crate::postgres::superuser_password_path(&layout),
            "rahasia-sekali",
        )
        .expect("sandi");
        let plan = RestorePlan {
            database: "larasan".to_string(),
            engine: ENGINE_POSTGRES.to_string(),
            dump: layout.backups().join("postgres-larasan-1700000000.sql"),
        };
        let command = postgres_restore(&layout, dir.path(), 5433, &plan);

        assert!(
            command.program.ends_with(crate::platform::exe_name("psql")),
            "program harus psql: {}",
            command.program.display()
        );
        assert!(
            command.args.iter().any(|arg| arg == "larasan"),
            "nama database tujuan harus disebut: {:?}",
            command.args
        );
        assert!(
            command.args.iter().any(|arg| arg == "5433"),
            "port harus dipakai: {:?}",
            command.args
        );
        assert!(
            !command.args.iter().any(|arg| arg.contains("rahasia")),
            "sandi tidak boleh ada di argumen: {:?}",
            command.args
        );
        assert!(
            command
                .env
                .iter()
                .any(|(nama, nilai)| nama == "PGPASSWORD" && nilai == "rahasia-sekali"),
            "sandi harus lewat PGPASSWORD: {:?}",
            command.env
        );
        let ekor: Vec<String> = command.args.iter().rev().take(2).cloned().collect();
        assert_eq!(
            ekor,
            vec!["-".to_string(), "--file".to_string()],
            "dump harus dibaca dari stdin: {:?}",
            command.args
        );
    }
}
