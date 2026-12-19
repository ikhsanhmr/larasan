//! Pemeriksaan, unduhan, dan pemasangan pembaruan aplikasi.
//!
//! Tiga tahap yang sengaja dipisah:
//!
//! 1. **Periksa** — `check_update` dari tombol di UI, dan pemeriksaan latar
//!    belakang sekali setelah jendela tampil lalu setiap `CHECK_INTERVAL`.
//! 2. **Unduh** — `download_update`, juga dijalankan otomatis di latar
//!    belakang. Hasilnya disimpan di memori dan UI memberi tahu pengguna
//!    bahwa unduhan sudah siap.
//! 3. **Pasang** — `install_update`, hanya saat pengguna menekan tombol.
//!
//! Pemasangan tidak pernah otomatis. Pengguna belum memutuskan apakah
//! pemasangan boleh terjadi sendiri, jadi `INSTALL_ON_EXIT_ENABLED` masih
//! `false`; tahap unduh dan pasang dipisah supaya keputusan itu cukup
//! mengubah satu tempat.
//!
//! Tanda tangan tidak pernah dilewati. `Update::download` memverifikasi
//! unduhan dengan kunci publik di `tauri.conf.json`, dan `Update::install`
//! memverifikasinya sekali lagi sebelum memasang.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use larasan_core::update_store::{
    baca_unduhan, bersihkan_unduhan_lain, folder_unduhan, nama_unduhan, simpan_unduhan,
};

use crate::state::AppState;

/// Jeda sebelum pemeriksaan pertama: jendela dan service didahulukan, jadi
/// startup tidak pernah menunggu jaringan.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// Jarak antar pemeriksaan selama aplikasi berjalan.
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Jeda percobaan ulang setelah pemeriksaan atau unduhan gagal. Lebih pendek
/// dari `CHECK_INTERVAL`: koneksi yang terputus biasanya pulih sebentar.
const RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Pemasangan saat aplikasi ditutup. Belum diputuskan pengguna, jadi belum
/// diaktifkan; mengubah nilai ini menjadi `true` sudah cukup untuk
/// menyalakannya (lihat `install_on_exit`).
const INSTALL_ON_EXIT_ENABLED: bool = false;

const LOCK_ERROR: &str = "the update state is locked";

#[derive(Default)]
struct Progress {
    stage: String,
    version: Option<String>,
    notes: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    error: Option<String>,
}

/// Unduhan yang sudah selesai dan menunggu perintah pasang.
struct Pending {
    update: Update,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Inner {
    progress: Progress,
    pending: Option<Pending>,
    downloading: bool,
}

#[derive(Default)]
pub struct UpdateState(Mutex<Inner>);

#[derive(Serialize)]
pub struct UpdateInfo {
    available: bool,
    current_version: String,
    version: Option<String>,
    notes: Option<String>,
}

#[derive(Serialize)]
pub struct UpdateStatusView {
    stage: String,
    version: Option<String>,
    notes: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    error: Option<String>,
    /// Unduhan sudah di memori dan tinggal dipasang.
    ready: bool,
}

fn lock(state: &UpdateState) -> Result<std::sync::MutexGuard<'_, Inner>, String> {
    state.0.lock().map_err(|_| LOCK_ERROR.to_string())
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateInfo, String> {
    let current = app.package_info().version.to_string();
    let updater = app.updater().map_err(|err| err.to_string())?;
    let found = updater.check().await.map_err(|err| err.to_string())?;
    match found {
        Some(update) => Ok(UpdateInfo {
            available: true,
            current_version: current,
            version: Some(update.version.clone()),
            notes: update.body.clone(),
        }),
        None => Ok(UpdateInfo {
            available: false,
            current_version: current,
            version: None,
            notes: None,
        }),
    }
}

/// Tahap pembaruan yang terakhir diketahui UI: sedang memeriksa, mengunduh,
/// siap dipasang, atau gagal.
#[tauri::command]
pub async fn update_status(state: State<'_, UpdateState>) -> Result<UpdateStatusView, String> {
    let inner = lock(&state)?;
    Ok(UpdateStatusView {
        stage: inner.progress.stage.clone(),
        version: inner.progress.version.clone(),
        notes: inner.progress.notes.clone(),
        downloaded: inner.progress.downloaded,
        total: inner.progress.total,
        error: inner.progress.error.clone(),
        ready: inner.pending.is_some(),
    })
}

/// Mengunduh rilis terbaru tanpa memasangnya. Tombol "Download" di UI dan
/// pemeriksaan latar belakang memakai jalur yang sama.
#[tauri::command]
pub async fn download_update(app: AppHandle) -> Result<(), String> {
    download_latest(&app).await
}

/// Memasang unduhan yang sudah siap. Hanya dipanggil dari tombol pengguna.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
    app_state: State<'_, AppState>,
) -> Result<(), String> {
    // B-31: berkas komponen (Apache, PHP, MariaDB) dipegang proses yang
    // sedang menyala. Pemasangan ditahan selama ada service berjalan, bukan
    // mematikannya diam-diam di tengah pekerjaan pengguna.
    if app_state.any_service_running() {
        return Err(
            "Stop the services before installing the update. The running Apache, PHP or database processes hold the files the installer replaces.".to_string(),
        );
    }

    let pending = {
        let mut inner = lock(&state)?;
        match inner.pending.take() {
            Some(pending) => pending,
            None => return Err("No update has been downloaded yet.".to_string()),
        }
    };

    {
        let mut inner = lock(&state)?;
        inner.progress.stage = "installing".to_string();
        inner.progress.error = None;
    }

    // `install` memverifikasi tanda tangan bytes dengan kunci publik di
    // `tauri.conf.json` sebelum memasang, lalu di Windows menutup aplikasi
    // setelah installer dijalankan.
    // Versi disimpan sebelum `install` memakai `pending`, supaya berkas
    // unduhan yang sudah terpasang bisa dihapus.
    let versi = pending.update.version.clone();
    let outcome = pending.update.install(&pending.bytes);

    match outcome {
        Ok(()) => {
            // Berkas unduhan yang sudah terpasang tidak dibiarkan menumpuk.
            if let Ok(layout) = app.state::<AppState>().layout() {
                let data = layout.data();
                let path = folder_unduhan(&data).join(nama_unduhan(&versi));
                let _ = std::fs::remove_file(path);
            }
            let mut inner = lock(&state)?;
            inner.progress.stage = "installed".to_string();
            Ok(())
        }
        Err(err) => {
            let message = err.to_string();
            {
                let mut inner = lock(&state)?;
                inner.progress.stage = "failed".to_string();
                inner.progress.error = Some(message.clone());
            }
            // B-21: unduhan yang gagal dipasang TETAP disimpan di folder data,
            // jadi percobaan berikutnya memakai berkas yang sama alih-alih
            // mengunduh ulang dari nol.
            log_line(&app, &format!("update install failed: {message}"));
            Err(message)
        }
    }
}

#[tauri::command]
pub fn restart_app(app: AppHandle, app_state: State<'_, AppState>) -> Result<(), String> {
    // B-31: restart aplikasi juga menghentikan service lebih dulu. Tanpa ini
    // proses Apache/PHP/MySQL tetap hidup tanpa induk, port tetap dipegang, dan
    // aplikasi yang baru dibuka harus membersihkannya sendiri.
    app_state.stop_all_quietly();
    app.restart()
}

/// Menjalankan pemeriksaan dan unduhan di latar belakang: sekali setelah
/// jendela tampil, lalu setiap `CHECK_INTERVAL` selama aplikasi berjalan.
pub fn spawn_background(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_DELAY);
        loop {
            if automatic_cycle(&app) {
                std::thread::sleep(CHECK_INTERVAL);
            } else {
                std::thread::sleep(RETRY_INTERVAL);
            }
        }
    });
}

/// Satu putaran latar belakang. `false` berarti gagal dan perlu dicoba lagi
/// lebih cepat. Kegagalannya hanya dicatat di log: pemeriksaan otomatis tidak
/// boleh mengganggu pengguna dengan dialog galat.
fn automatic_cycle(app: &AppHandle) -> bool {
    if !auto_download_enabled(app) {
        return true;
    }
    match tauri::async_runtime::block_on(download_latest(app)) {
        Ok(()) => true,
        Err(message) => {
            // Unduhan yang terputus di tengah berakhir di sini: tidak ada
            // berkas setengah jadi yang disimpan, dan percobaan berikutnya
            // mengunduh ulang dari awal.
            log_line(
                app,
                &format!("automatic update failed, trying again in 15 minutes: {message}"),
            );
            false
        }
    }
}

/// Apakah pengguna membiarkan unduhan otomatis. Bawaannya hidup, dan berkas
/// pengaturan yang tidak terbaca dianggap hidup supaya fitur ini tidak mati
/// diam-diam.
fn auto_download_enabled(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .with(|core| Ok(core.settings().auto_download_updates))
        .unwrap_or(true)
}

/// Memeriksa rilis terbaru lalu mengunduhnya. Aman dipanggil dari beberapa
/// tempat: hanya satu unduhan berjalan pada satu waktu, dan unduhan yang sudah
/// siap tidak diulang.
async fn download_latest(app: &AppHandle) -> Result<(), String> {
    {
        let state = app.state::<UpdateState>();
        let mut inner = lock(&state)?;
        if inner.pending.is_some() || inner.downloading {
            return Ok(());
        }
        inner.downloading = true;
        inner.progress = Progress {
            stage: "checking".to_string(),
            ..Progress::default()
        };
    }

    let outcome = fetch_and_download(app).await;

    let state = app.state::<UpdateState>();
    let mut inner = lock(&state)?;
    inner.downloading = false;
    if let Err(message) = &outcome {
        inner.progress.stage = "failed".to_string();
        inner.progress.error = Some(message.clone());
    }
    outcome
}

async fn fetch_and_download(app: &AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|err| err.to_string())?;
    let found = updater.check().await.map_err(|err| err.to_string())?;
    let Some(update) = found else {
        let state = app.state::<UpdateState>();
        let mut inner = lock(&state)?;
        inner.progress.stage = "uptodate".to_string();
        return Ok(());
    };

    {
        let state = app.state::<UpdateState>();
        let mut inner = lock(&state)?;
        inner.progress.stage = "downloading".to_string();
        inner.progress.version = Some(update.version.clone());
        inner.progress.notes = update.body.clone();
        inner.progress.downloaded = 0;
        inner.progress.total = None;
    }

    // B-21: unduhan yang tersimpan dari percobaan sebelumnya dipakai lagi,
    // jadi pemasangan yang gagal tidak memaksa pengguna mengunduh dari nol.
    let data = app
        .state::<AppState>()
        .layout()
        .map(|layout| layout.data())
        .ok();
    if let Some(data) = &data {
        if let Some(bytes) = baca_unduhan(data, &update.version, None) {
            let state = app.state::<UpdateState>();
            let mut inner = lock(&state)?;
            inner.progress.stage = "ready".to_string();
            inner.progress.downloaded = bytes.len() as u64;
            inner.progress.total = Some(bytes.len() as u64);
            inner.pending = Some(Pending { update, bytes });
            log_line(app, "reused the update already saved in the data folder");
            return Ok(());
        }
    }

    let handle = app.clone();
    let bytes = update
        .download(
            move |chunk: usize, total: Option<u64>| {
                let state = handle.state::<UpdateState>();
                if let Ok(mut inner) = state.0.lock() {
                    inner.progress.downloaded += chunk as u64;
                    if total.is_some() {
                        inner.progress.total = total;
                    }
                };
            },
            || {},
        )
        .await
        .map_err(|err| err.to_string())?;

    // B-21: unduhan disimpan ke folder data begitu selesai. Kalau pemasangan
    // gagal atau aplikasi ditutup, berkasnya masih ada dan tidak perlu diunduh
    // ulang.
    if let Some(data) = &data {
        match simpan_unduhan(data, &update.version, &bytes) {
            Ok(_) => bersihkan_unduhan_lain(data, &update.version),
            Err(err) => log_line(
                app,
                &format!("the downloaded update could not be saved: {err}"),
            ),
        }
    }

    let state = app.state::<UpdateState>();
    let mut inner = lock(&state)?;
    inner.progress.stage = "ready".to_string();
    inner.progress.downloaded = bytes.len() as u64;
    inner.progress.total = Some(bytes.len() as u64);
    inner.pending = Some(Pending { update, bytes });
    Ok(())
}

/// Penanda pemasangan saat keluar, dibaca `lib.rs` sebelum memanggil
/// `install_on_exit`.
pub fn install_on_exit_enabled() -> bool {
    INSTALL_ON_EXIT_ENABLED
}

/// Memasang unduhan yang sudah siap ketika aplikasi ditutup. Belum
/// diaktifkan: pengguna belum memutuskan apakah pemasangan boleh berjalan
/// tanpa menekan tombol.
pub fn install_on_exit(app: &AppHandle) {
    if !install_on_exit_enabled() {
        return;
    }
    if app.state::<AppState>().any_service_running() {
        log_line(app, "install on exit skipped: services are still running");
        return;
    }
    let pending = {
        let state = app.state::<UpdateState>();
        let taken = match state.0.lock() {
            Ok(mut inner) => inner.pending.take(),
            Err(_) => None,
        };
        taken
    };
    if let Some(pending) = pending {
        if let Err(err) = pending.update.install(&pending.bytes) {
            log_line(app, &format!("install on exit failed: {err}"));
        }
    }
}

/// Mencatat satu baris di `logs/update.log`. Pemeriksaan otomatis tidak
/// memunculkan dialog, jadi kegagalannya hanya terlihat di berkas ini.
fn log_line(app: &AppHandle, message: &str) {
    let layout = match app.state::<AppState>().layout() {
        Ok(layout) => layout,
        Err(_) => return,
    };
    let dir = layout.logs();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Baris baru dari pesan galat tidak boleh memecah berkas log menjadi
    // baris palsu.
    let bersih: String = message
        .chars()
        .map(|huruf| if huruf.is_control() { ' ' } else { huruf })
        .collect();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("update.log"))
    {
        use std::io::Write;
        let _ = writeln!(
            file,
            "{} {bersih}",
            larasan_core::state::timestamp_utc_iso()
        );
    }
}
