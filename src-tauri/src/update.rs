//! Pemeriksaan, unduhan, dan pemasangan pembaruan aplikasi.
//!
//! Alur: UI memanggil `check_update`, menampilkan versi baru kalau ada,
//! memanggil `install_update` (progres dibaca lewat `update_progress`),
//! lalu `restart_app`. Endpoint dan kunci publik ada di `tauri.conf.json`.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::UpdaterExt;

use crate::state::AppState;

#[derive(Default)]
pub struct Progress {
    stage: String,
    downloaded: u64,
    total: Option<u64>,
}

#[derive(Default)]
pub struct UpdateState(Mutex<Progress>);

#[derive(Serialize)]
pub struct UpdateInfo {
    available: bool,
    current_version: String,
    version: Option<String>,
    notes: Option<String>,
}

#[derive(Serialize)]
pub struct UpdateProgressView {
    stage: String,
    downloaded: u64,
    total: Option<u64>,
}

fn lock_state(state: &UpdateState) -> Result<std::sync::MutexGuard<'_, Progress>, String> {
    state
        .0
        .lock()
        .map_err(|_| "the update state is locked".to_string())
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
            version: Some(update.version.to_string()),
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

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
    app_state: State<'_, AppState>,
) -> Result<(), String> {
    // B-31: service dihentikan sebelum pemasangan. Berkas komponen (Apache,
    // PHP, MariaDB) dipegang proses yang sedang menyala, dan penggantian
    // aplikasi saat service berjalan meninggalkan proses yang tidak lagi
    // dikendalikan siapa pun. Sesudah aplikasi dijalankan ulang, service yang
    // tadi menyala dinyalakan lagi lewat desired_running (B-19).
    app_state.stop_all_quietly();
    {
        let mut progress = lock_state(&state)?;
        progress.stage = "checking".to_string();
        progress.downloaded = 0;
        progress.total = None;
    }

    let updater = app.updater().map_err(|err| err.to_string())?;
    let found = updater.check().await.map_err(|err| err.to_string())?;
    let Some(update) = found else {
        return Err("No update is available.".to_string());
    };

    let handle = app.clone();
    let outcome = update
        .download_and_install(
            move |chunk: usize, total: Option<u64>| {
                if let Ok(mut progress) = handle.state::<UpdateState>().0.lock() {
                    progress.stage = "downloading".to_string();
                    progress.downloaded += chunk as u64;
                    progress.total = total;
                }
            },
            || {},
        )
        .await;

    if let Err(err) = outcome {
        if let Ok(mut progress) = app.state::<UpdateState>().0.lock() {
            progress.stage = "failed".to_string();
        }
        // Pemasangan gagal: service dinyalakan lagi supaya pengguna tidak
        // kehilangan lingkungan kerjanya karena percobaan yang gagal.
        app_state.resume_desired_quietly();
        return Err(err.to_string());
    }

    let mut progress = lock_state(&state)?;
    progress.stage = "installed".to_string();
    Ok(())
}

#[tauri::command]
pub async fn update_progress(state: State<'_, UpdateState>) -> Result<UpdateProgressView, String> {
    let progress = lock_state(&state)?;
    Ok(UpdateProgressView {
        stage: progress.stage.clone(),
        downloaded: progress.downloaded,
        total: progress.total,
    })
}

#[tauri::command]
pub fn restart_app(app: AppHandle, app_state: State<'_, AppState>) -> Result<(), String> {
    // B-31: restart aplikasi juga menghentikan service lebih dulu. Tanpa ini
    // proses Apache/PHP/MySQL tetap hidup tanpa induk, port tetap dipegang, dan
    // aplikasi yang baru dibuka harus membersihkannya sendiri.
    app_state.stop_all_quietly();
    app.restart()
}
