//! Penyiapan komponen pertama kali: rencana, unduhan berprogres, dan pemakaian
//! PHP yang sudah terpasang di Windows.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use larasan_core::bootstrap::{self, BootstrapItem};
use larasan_core::download::Fetcher;
use larasan_core::error::{Error, Result};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::state::AppState;

#[derive(Debug, Default, Clone)]
pub struct SetupProgress {
    pub running: bool,
    pub component: String,
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub finished: Vec<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct SetupState(Mutex<SetupProgress>);

#[derive(Serialize)]
pub struct SetupView {
    running: bool,
    component: String,
    stage: String,
    downloaded: u64,
    total: Option<u64>,
    finished: Vec<String>,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct PlanView {
    missing: Vec<String>,
    items: Vec<BootstrapItem>,
    system_php: Option<String>,
    error: Option<String>,
}

fn update(state: &SetupState, f: impl FnOnce(&mut SetupProgress)) {
    if let Ok(mut guard) = state.0.lock() {
        f(&mut guard);
    }
}

/// Pengunduh yang melaporkan kemajuan ke state penyiapan.
struct ProgressFetcher<'a> {
    state: &'a SetupState,
}

impl ProgressFetcher<'_> {
    fn curl() -> String {
        "curl.exe".to_string()
    }

    fn head_size(&self, url: &str) -> Option<u64> {
        let output = Command::new(Self::curl())
            .args(["-sIL", "--max-time", "20", url])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("content-length:"))
            .filter_map(|line| line.split(':').nth(1))
            .filter_map(|value| value.trim().parse::<u64>().ok())
            .next_back()
    }
}

impl Fetcher for ProgressFetcher<'_> {
    fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
        }
        let total = self.head_size(url);
        update(self.state, |progress| {
            progress.downloaded = 0;
            progress.total = total;
            progress.stage = "downloading".to_string();
        });

        let mut child = Command::new(Self::curl())
            .args(["-L", "--fail", "--silent", "--show-error", "-o"])
            .arg(dest)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| Error::config(format!("could not start curl.exe: {err}")))?;

        loop {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let written = std::fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0);
            update(self.state, |progress| progress.downloaded = written);
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        return Ok(());
                    }
                    let mut message = String::new();
                    if let Some(mut stderr) = child.stderr.take() {
                        let _ = std::io::Read::read_to_string(&mut stderr, &mut message);
                    }
                    return Err(Error::config(format!(
                        "download failed ({status}): {}",
                        message.trim()
                    )));
                }
                Ok(None) => {}
                Err(err) => return Err(Error::config(format!("curl.exe did not finish: {err}"))),
            }
        }
    }

    fn fetch_text(&self, url: &str) -> Result<String> {
        let output = Command::new(Self::curl())
            .args(["-sSL", "--fail", "--max-time", "60", url])
            .output()
            .map_err(|err| Error::config(format!("could not start curl.exe: {err}")))?;
        if !output.status.success() {
            return Err(Error::config(format!(
                "could not read {url} ({})",
                output.status
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

#[tauri::command]
pub async fn setup_plan(app: AppHandle) -> Result<PlanView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let missing = state.with(|core| Ok(core.missing_components()))?;
        let system_php = std::env::var("PATH")
            .ok()
            .and_then(|path| bootstrap::find_in_path("php-cgi.exe", &path))
            .map(|file| {
                Path::new(&file)
                    .parent()
                    .map(|dir| dir.to_string_lossy().to_string())
                    .unwrap_or(file)
            });
        let setup = app.state::<SetupState>();
        let fetcher = ProgressFetcher { state: &setup };
        let items = state.with(|core| {
            core.bootstrap_items(&fetcher)
                .map_err(|err| err.to_string())
        });
        match items {
            Ok(items) => Ok(PlanView {
                missing,
                items,
                system_php,
                error: None,
            }),
            Err(err) => Ok(PlanView {
                missing,
                items: Vec::new(),
                system_php,
                error: Some(err),
            }),
        }
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn setup_start(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    let setup = app.state::<SetupState>();
    if setup.0.lock().map(|guard| guard.running).unwrap_or(false) {
        return Err("a setup run is already in progress".to_string());
    }
    update(&setup, |progress| {
        *progress = SetupProgress {
            running: true,
            stage: "starting".to_string(),
            ..SetupProgress::default()
        };
    });

    tauri::async_runtime::spawn_blocking(move || {
        let setup = app.state::<SetupState>();
        let app_state = app.state::<AppState>();
        let fetcher = ProgressFetcher { state: &setup };

        let plan = app_state.with(|core| core.bootstrap_items(&fetcher).map_err(|e| e.to_string()));
        let items = match plan {
            Ok(items) => items,
            Err(err) => {
                update(&setup, |progress| {
                    progress.running = false;
                    progress.error = Some(err);
                });
                return;
            }
        };

        for item in items {
            if !ids.is_empty() && !ids.contains(&item.id) {
                continue;
            }
            update(&setup, |progress| {
                progress.component = item.id.clone();
                progress.stage = "preparing".to_string();
                progress.downloaded = 0;
                progress.total = None;
            });
            let outcome = app_state.with(|core| {
                core.bootstrap_install(&item, &fetcher)
                    .map(|report| report.version)
                    .map_err(|err| err.to_string())
            });
            match outcome {
                Ok(version) => update(&setup, |progress| {
                    progress.finished.push(format!("{} {version}", item.id));
                    progress.stage = "installed".to_string();
                }),
                Err(err) => {
                    update(&setup, |progress| {
                        progress.running = false;
                        progress.error = Some(format!("{}: {err}", item.id));
                    });
                    return;
                }
            }
        }

        update(&setup, |progress| {
            progress.running = false;
            progress.stage = "done".to_string();
            progress.component.clear();
        });
    })
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn setup_progress(state: State<'_, SetupState>) -> Result<SetupView, String> {
    let progress = state
        .0
        .lock()
        .map_err(|_| "the setup state is locked".to_string())?;
    Ok(SetupView {
        running: progress.running,
        component: progress.component.clone(),
        stage: progress.stage.clone(),
        downloaded: progress.downloaded,
        total: progress.total,
        finished: progress.finished.clone(),
        error: progress.error.clone(),
    })
}

#[tauri::command]
pub fn setup_use_system_php(app: AppHandle, path: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.with(|core| {
        let mut settings = core.settings();
        settings.system_php_dir = Some(std::path::PathBuf::from(path));
        core.apply_settings(settings).map_err(|err| err.to_string())
    })
}
