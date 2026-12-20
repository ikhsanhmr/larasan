//! Pemeriksaan, unduhan, dan pemasangan pembaruan aplikasi.
//!
//! Tiga tahap yang sengaja dipisah:
//!
//! 1. **Periksa** — `check_update` dari tombol di UI, dan pemeriksaan latar
//!    belakang sekali setelah jendela tampil lalu setiap `CHECK_INTERVAL`.
//! 2. **Unduh** — `download_update`, juga dijalankan otomatis di latar
//!    belakang. Hasilnya disimpan di memori dan UI memberi tahu pengguna
//!    bahwa unduhan sudah siap.
//! 3. **Pasang** — otomatis, tanpa tombol. Pemasangan berjalan pada
//!    kesempatan pertama yang aman: tidak ada service, backup, restore,
//!    Composer, pemasangan komponen, pembersihan, atau isian yang belum
//!    dikirim. Predikatnya satu tempat (`AppState::alasan_menahan_pemasangan`)
//!    dan dipakai juga oleh pemasangan saat aplikasi ditutup.
//!
//! MSI meminta izin Windows (per mesin), jadi pemasangannya menunggu aplikasi
//! ditutup; NSIS dipasang saat aplikasi dipakai. Satu kegagalan memasang
//! menghentikan percobaan untuk versi itu, supaya tidak ada lingkaran pasang,
//! gagal, pasang lagi.
//!
//! Dua penjagaan berlaku di semua tahap:
//!
//! - **Versi mundur.** Tawaran yang tidak lebih baru dari versi berjalan tidak
//!   ditawarkan, tidak diunduh, dan tidak dipasang
//!   (`larasan_core::version::boleh_perbarui`). Manifest yang salah unggah
//!   atau cache lama bisa menawarkan versi rendah, dan memasangnya berarti
//!   memundurkan berkas pengaturan pengguna.
//! - **Pesan yang bisa ditindaklanjuti.** Galat ruang penyimpanan habis
//!   dipetakan menjadi kalimat yang menyebut tindakannya
//!   (`larasan_core::update_pesan`), di jalur unduh maupun jalur pasang;
//!   galat lain dibiarkan apa adanya.
//!
//! Tanda tangan tidak pernah dilewati. `Update::download` memverifikasi
//! unduhan dengan kunci publik di `tauri.conf.json`, dan `Update::install`
//! memverifikasinya sekali lagi sebelum memasang.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use larasan_core::update_pesan::{pesan_galat_io, pesan_galat_teks, simpan_dengan_pesan};
use larasan_core::update_store::{baca_unduhan, bersihkan_unduhan_lain, simpan_unduhan};
use larasan_core::version::boleh_perbarui;

use crate::state::AppState;

/// Jeda sebelum pemeriksaan pertama: jendela dan service didahulukan, jadi
/// startup tidak pernah menunggu jaringan.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// Jarak antar pemeriksaan selama aplikasi berjalan.
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Jeda percobaan ulang setelah pemeriksaan atau unduhan gagal. Lebih pendek
/// dari `CHECK_INTERVAL`: koneksi yang terputus biasanya pulih sebentar.
const RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Jarak percobaan pemasangan otomatis selama aplikasi berjalan. Unduhan yang
/// siap bisa tertahan pekerjaan pengguna, dan pekerjaan itu selesai kapan saja.
const INSTALL_RETRY: Duration = Duration::from_secs(60);
/// Lama pemberitahuan terlihat sebelum jendela hilang karena pemasangan.
const NOTICE_DELAY: Duration = Duration::from_secs(4);
/// Catatan percobaan pemasangan yang gagal, per versi, di folder data.
const ATTEMPT_FILE: &str = "update-attempt.json";

const LOCK_ERROR: &str = "the update state is locked";

#[derive(Default)]
struct Progress {
    stage: String,
    version: Option<String>,
    notes: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    error: Option<String>,
    /// Apa yang menahan pemasangan sekarang, kalau ada. Ditampilkan popover
    /// supaya pengguna tahu mengapa pembaruan belum dipasang.
    hold: Option<String>,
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
    /// Apa yang menahan pemasangan sekarang (pekerjaan berjalan, isian belum
    /// disimpan, atau izin Windows yang menunggu aplikasi ditutup).
    hold: Option<String>,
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
        Some(update) if boleh_perbarui(&current, &update.version) => Ok(UpdateInfo {
            available: true,
            current_version: current,
            version: Some(update.version.clone()),
            notes: update.body.clone(),
        }),
        // Tawaran yang tidak lebih baru dari versi berjalan tidak ditawarkan.
        // Manifest yang salah unggah atau cache lama bisa menawarkan versi
        // mundur, dan memasangnya berarti memundurkan data pengguna.
        Some(update) => {
            log_line(
                &app,
                &format!(
                    "ignored the offer of {}: this install is already {current}",
                    update.version
                ),
            );
            Ok(UpdateInfo {
                available: false,
                current_version: current,
                version: None,
                notes: None,
            })
        }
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
        hold: inner.progress.hold.clone(),
    })
}

/// Mengunduh rilis terbaru tanpa memasangnya. Tombol "Download" di UI dan
/// pemeriksaan latar belakang memakai jalur yang sama.
#[tauri::command]
pub async fn download_update(app: AppHandle) -> Result<(), String> {
    download_latest(&app).await
}

/// Apakah ada unduhan yang siap dipasang. Dipakai `lib.rs` untuk memutuskan
/// apakah penutupan aplikasi perlu mencoba memasang lebih dulu.
pub fn has_pending_install(app: &AppHandle) -> bool {
    let state = app.state::<UpdateState>();
    // Kunci diikat ke variabel dulu: kalau `match` langsung memakai hasil
    // `lock()`, penjaganya hidup lebih lama daripada `state` yang dipinjamnya.
    let hasil = state.0.lock();
    match hasil {
        Ok(inner) => inner.pending.is_some(),
        Err(_) => false,
    }
}

/// UI melaporkan apakah ada isian formulir yang belum dikirim. Pemasangan
/// menutup proses, jadi isian seperti itu menahan pemasangan sampai pengguna
/// menyimpannya.
#[tauri::command]
pub fn set_unsaved_input(ada: bool, app_state: State<'_, AppState>) -> Result<(), String> {
    app_state.set_isian_belum_simpan(ada);
    Ok(())
}

/// Jenis pemasangan aplikasi ini, dibaca dari penanda di biner. MSI bersifat
/// per mesin sehingga Windows menampilkan jendela izin; NSIS menulis ke folder
/// pengguna dan tidak.
fn installer_kind() -> &'static str {
    match tauri::utils::platform::bundle_type() {
        Some(tauri::utils::config::BundleType::Nsis) => "nsis",
        Some(tauri::utils::config::BundleType::Msi) => "msi",
        _ => "unknown",
    }
}

/// Pesan untuk galat plugin pembaruan. Galat sistem yang dibungkus plugin
/// (`Error::Io`) dibaca sebagai `io::Error` supaya cakram penuh dikenali dari
/// kodenya, bukan dari teksnya; galat lain jatuh ke pemetaan teks.
fn pesan_galat_updater(err: &tauri_plugin_updater::Error, butuh: Option<u64>) -> String {
    match err {
        tauri_plugin_updater::Error::Io(io) => pesan_galat_io(io, butuh),
        lain => pesan_galat_teks(&lain.to_string(), butuh),
    }
}

fn attempt_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    let layout = app.state::<AppState>().layout().ok()?;
    Some(layout.data().join(ATTEMPT_FILE))
}

/// Versi yang pemasangannya sudah gagal, kalau ada.
///
/// Berkas catatan ini hanya **petunjuk**, bukan syarat: berkas yang rusak,
/// tidak terbaca, atau tidak bisa ditulis berarti "tidak ada catatan", dan
/// aplikasi berjalan seperti biasa. Membuat aplikasi gagal jalan karena berkas
/// catatan jauh lebih buruk daripada mencoba memasang satu versi dua kali.
fn read_attempt(app: &AppHandle) -> Option<String> {
    let path = attempt_path(app)?;
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["version"].as_str().map(|v| v.to_string())
}

fn write_attempt(app: &AppHandle, version: &str, reason: &str) {
    let Some(path) = attempt_path(app) else {
        return;
    };
    let value = serde_json::json!({
        "version": version,
        "at": larasan_core::state::timestamp_utc_iso(),
        "reason": reason,
    });
    // Gagal menulis tidak dilaporkan sebagai galat pemasangan: penyebab
    // aslinya sudah dicatat di log.
    if let Ok(text) = serde_json::to_string_pretty(&value) {
        let _ = std::fs::write(path, text);
    }
}

fn attempt_blocked(app: &AppHandle, version: &str) -> bool {
    read_attempt(app).as_deref() == Some(version)
}

/// Ubah tahap yang dibaca UI. `hold` selalu ikut diatur supaya popover tidak
/// menampilkan alasan yang sudah tidak berlaku.
fn set_stage(app: &AppHandle, stage: &str, hold: Option<String>) {
    let state = app.state::<UpdateState>();
    let hasil = state.0.lock();
    if let Ok(mut inner) = hasil {
        inner.progress.stage = stage.to_string();
        inner.progress.hold = hold;
    }
}

fn take_pending(app: &AppHandle) -> Option<Pending> {
    let state = app.state::<UpdateState>();
    let mut inner = state.0.lock().ok()?;
    inner.pending.take()
}

/// Satu percobaan pemasangan otomatis. Diam kalau tidak ada yang bisa
/// dipasang; alasan penahanan hanya ditulis ke status, bukan dialog.
fn try_auto_install(app: &AppHandle) {
    let versi = {
        let state = app.state::<UpdateState>();
        let inner = match state.0.lock() {
            Ok(inner) => inner,
            Err(_) => return,
        };
        match &inner.pending {
            Some(pending) => pending.update.version.clone(),
            None => return,
        }
    };

    // Unduhan yang tersimpan bisa berasal dari tawaran yang tidak lebih baru
    // dari versi berjalan (mis. aplikasi baru dipasang manual). Versi seperti
    // itu tidak dipasang.
    if !boleh_perbarui(&app.package_info().version.to_string(), &versi) {
        let _ = take_pending(app);
        set_stage(app, "uptodate", None);
        log_line(
            app,
            &format!(
                "dropped the saved update {versi}: this install is already {}",
                app.package_info().version
            ),
        );
        return;
    }

    // Versi yang sudah gagal dipasang tidak dicoba lagi; versi berikutnya
    // tetap jalan seperti biasa.
    if attempt_blocked(app, &versi) {
        let _ = take_pending(app);
        set_stage(
            app,
            "blocked",
            Some(format!(
                "Version {versi} could not be installed. Larasan will not try it again; the next release installs automatically."
            )),
        );
        log_line(
            app,
            &format!("update {versi} is not retried after a failed install"),
        );
        return;
    }

    // MSI meminta izin Windows, dan jendela izin itu tidak bisa dijawab tanpa
    // orang di depan layar: pemasangannya menunggu aplikasi ditutup.
    if installer_kind() == "msi" {
        set_stage(
            app,
            "ready",
            Some(
                "Windows asks for permission to install this update, so Larasan installs it when you close the app."
                    .to_string(),
            ),
        );
        return;
    }

    let app_state = app.state::<AppState>();
    if let Some(alasan) = app_state.alasan_menahan_pemasangan(true) {
        set_stage(
            app,
            "ready",
            Some(format!("The update installs as soon as {alasan} finishes.")),
        );
        return;
    }

    // Pemberitahuan singkat: jendela hilang beberapa detik setelah ini, dan
    // pengguna berhak tahu mengapa.
    set_stage(app, "installing", None);
    std::thread::sleep(NOTICE_DELAY);

    // Keadaan bisa berubah selama pemberitahuan tampil; periksa sekali lagi
    // alih-alih memotong pekerjaan yang baru dimulai.
    if let Some(alasan) = app_state.alasan_menahan_pemasangan(true) {
        set_stage(
            app,
            "ready",
            Some(format!("The update installs as soon as {alasan} finishes.")),
        );
        return;
    }

    let Some(pending) = take_pending(app) else {
        return;
    };
    let versi = pending.update.version.clone();
    // Jalur ini berjalan saat aplikasi dipakai, jadi aplikasi dibuka lagi
    // sesudah pemasangan.
    let update = pending.update.restart_after_install(true);
    match update.install(&pending.bytes) {
        Ok(()) => {
            set_stage(app, "installed", None);
        }
        Err(err) => {
            let pesan = pesan_galat_updater(&err, Some(pending.bytes.len() as u64));
            write_attempt(app, &versi, &pesan);
            let state = app.state::<UpdateState>();
            if let Ok(mut inner) = state.0.lock() {
                inner.progress.stage = "failed".to_string();
                inner.progress.error = Some(pesan.clone());
                inner.progress.hold = None;
            }
            log_line(app, &format!("automatic update install failed: {pesan}"));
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
        // Satu putaran tiap menit: pemasangan otomatis dicoba setiap putaran,
        // pemeriksaan/unduhan hanya saat jadwalnya tiba. Unduhan yang siap bisa
        // tertahan pekerjaan pengguna, dan pekerjaan itu selesai kapan saja.
        let mut berikutnya_pemeriksaan = Duration::ZERO;
        loop {
            try_auto_install(&app);
            if berikutnya_pemeriksaan.is_zero() {
                berikutnya_pemeriksaan = if automatic_cycle(&app) {
                    CHECK_INTERVAL
                } else {
                    RETRY_INTERVAL
                };
            }
            std::thread::sleep(INSTALL_RETRY);
            berikutnya_pemeriksaan = berikutnya_pemeriksaan.saturating_sub(INSTALL_RETRY);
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

    // Penjagaan versi mundur: unduhan tidak pernah dimulai untuk tawaran yang
    // tidak lebih baru dari versi berjalan.
    let berjalan = app.package_info().version.to_string();
    if !boleh_perbarui(&berjalan, &update.version) {
        log_line(
            app,
            &format!(
                "ignored the offer of {}: this install is already {berjalan}",
                update.version
            ),
        );
        let state = app.state::<UpdateState>();
        let mut inner = lock(&state)?;
        inner.progress.stage = "uptodate".to_string();
        return Ok(());
    }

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

    // Ukuran yang sedang diunduh dipakai untuk menyebut berapa ruang yang
    // perlu dikosongkan kalau cakramnya penuh.
    let butuh = {
        let state = app.state::<UpdateState>();
        let hasil = state.0.lock();
        hasil.ok().and_then(|inner| inner.progress.total)
    };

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
        .map_err(|err| pesan_galat_updater(&err, butuh))?;

    // B-21: unduhan disimpan ke folder data begitu selesai. Kalau pemasangan
    // gagal atau aplikasi ditutup, berkasnya masih ada dan tidak perlu diunduh
    // ulang.
    if let Some(data) = &data {
        // Galat penyimpanan dipetakan: cakram penuh di sini berarti unduhan
        // tetap bisa dipasang dari memori, tetapi pengguna harus tahu
        // mengapa berkasnya tidak tersimpan.
        match simpan_dengan_pesan(
            || simpan_unduhan(data, &update.version, &bytes).map(|_| ()),
            bytes.len() as u64,
        ) {
            Ok(()) => bersihkan_unduhan_lain(data, &update.version),
            Err(pesan) => log_line(
                app,
                &format!("the downloaded update could not be saved: {pesan}"),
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

/// Memasang unduhan yang sudah siap ketika aplikasi ditutup.
///
/// Dipakai untuk MSI (izin Windows hanya bisa dijawab kalau ada orang di depan
/// layar, dan saat aplikasi ditutup pengguna memang ada di sana) dan sebagai
/// kesempatan terakhir untuk NSIS yang tertahan pekerjaan sampai aplikasi
/// ditutup. Pemasangan di sini **tidak** membuka aplikasi lagi: pengguna baru
/// saja menutupnya.
pub fn install_on_exit(app: &AppHandle) {
    if !has_pending_install(app) {
        return;
    }
    // Service sudah dihentikan sebelum titik ini (`RunEvent::ExitRequested`),
    // jadi syarat service tidak diperiksa lagi.
    let app_state = app.state::<AppState>();
    if let Some(alasan) = app_state.alasan_menahan_pemasangan(false) {
        log_line(app, &format!("install on exit skipped: {alasan}"));
        return;
    }
    let Some(pending) = take_pending(app) else {
        return;
    };
    let versi = pending.update.version.clone();
    if !boleh_perbarui(&app.package_info().version.to_string(), &versi) {
        log_line(
            app,
            &format!("install on exit skipped: {versi} is not newer than this install"),
        );
        return;
    }
    if attempt_blocked(app, &versi) {
        log_line(
            app,
            &format!("install on exit skipped: {versi} already failed once"),
        );
        return;
    }
    let update = pending.update.restart_after_install(false);
    match update.install(&pending.bytes) {
        Ok(()) => log_line(app, &format!("installed {versi} while closing")),
        Err(err) => {
            let pesan = pesan_galat_updater(&err, Some(pending.bytes.len() as u64));
            write_attempt(app, &versi, &pesan);
            log_line(app, &format!("install on exit failed: {pesan}"));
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
