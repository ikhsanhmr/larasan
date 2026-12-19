//! Penyiapan komponen pertama kali: rencana, unduhan berprogres, dan pemakaian
//! PHP yang sudah terpasang di Windows.
//!
//! Semua perintah di sini mengembalikan `Result<_, String>` seperti perintah
//! lain, karena `larasan_core::Error` bukan tipe respons IPC Tauri.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use larasan_core::bootstrap::{self, BootstrapItem};
use larasan_core::download::Fetcher;
use larasan_core::error::Error;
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

#[derive(Clone, Default)]
pub struct SetupState(Arc<Mutex<SetupProgress>>);

impl SetupState {
    fn update(&self, f: impl FnOnce(&mut SetupProgress)) {
        if let Ok(mut guard) = self.0.lock() {
            f(&mut guard);
        }
    }

    fn snapshot(&self) -> SetupProgress {
        self.0.lock().map(|guard| guard.clone()).unwrap_or_default()
    }
}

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
    /// Komponen yang folder versinya ada di disk tetapi berkas programnya
    /// tidak. UI menyebut keadaan itu apa adanya, bukan "not installed".
    tanpa_program: Vec<String>,
    items: Vec<BootstrapItem>,
    system_php: Option<String>,
    error: Option<String>,
}

/// Pengunduh yang melaporkan kemajuan ke state penyiapan.
struct ProgressFetcher {
    progress: Arc<Mutex<SetupProgress>>,
}

impl ProgressFetcher {
    fn report(&self, f: impl FnOnce(&mut SetupProgress)) {
        if let Ok(mut guard) = self.progress.lock() {
            f(&mut guard);
        }
    }

    fn head_size(&self, url: &str) -> Option<u64> {
        let output = Command::new("curl.exe")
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

impl ProgressFetcher {
    /// Satu unduhan, dengan laporan kemajuan.
    ///
    /// `lanjut` menambahkan `-C -`, yang menyambung ke berkas tujuan kalau
    /// sudah ada isinya. Itu yang membuat unduhan 35 MB yang terputus tidak
    /// diulang dari nol. Server yang menolak melanjutkan membuat curl keluar
    /// dengan kode 33; kode itu ikut di pesan galat, dan inti yang memutuskan
    /// membuang sisa berkas lalu mengambil ulang dari awal.
    fn unduh(&self, url: &str, dest: &Path, lanjut: bool) -> larasan_core::error::Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
        }
        let total = self.head_size(url);
        let sudah = if lanjut {
            std::fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0)
        } else {
            0
        };
        self.report(|progress| {
            progress.downloaded = sudah;
            progress.total = total;
            progress.stage = "downloading".to_string();
        });

        let mut command = Command::new("curl.exe");
        command.args(["-L", "--fail", "--silent", "--show-error"]);
        if lanjut {
            command.args(["-C", "-"]);
        }
        let mut child = command
            .arg("-o")
            .arg(dest)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| Error::config(format!("could not start curl.exe: {err}")))?;

        loop {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let written = std::fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0);
            self.report(|progress| progress.downloaded = written);
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        return Ok(());
                    }
                    let mut message = String::new();
                    // Kegagalan membaca stderr tidak boleh menghasilkan pesan
                    // tanpa sebab ("download failed (exit status: 1): ").
                    // Kalau curl tidak meninggalkan keterangan, katakan itu,
                    // supaya pengguna tahu yang hilang adalah keterangannya,
                    // bukan sebabnya.
                    let terbaca = match child.stderr.take() {
                        Some(mut stderr) => {
                            std::io::Read::read_to_string(&mut stderr, &mut message).is_ok()
                        }
                        None => false,
                    };
                    let sebab = message.trim();
                    let sebab = if !terbaca {
                        "curl.exe left no error text (its stderr could not be read)"
                    } else if sebab.is_empty() {
                        "curl.exe left no error text, so the cause is not known from curl; check the network, the download URL, and free disk space"
                    } else {
                        sebab
                    };
                    return Err(Error::config(format!(
                        "download failed ({status}): {sebab}"
                    )));
                }
                Ok(None) => {}
                Err(err) => return Err(Error::config(format!("curl.exe did not finish: {err}"))),
            }
        }
    }
}

impl Fetcher for ProgressFetcher {
    fn fetch(&self, url: &str, dest: &Path) -> larasan_core::error::Result<()> {
        self.unduh(url, dest, false)
    }

    /// Melanjutkan unduhan yang terputus, memakai sisa berkas di folder data.
    fn fetch_resume(&self, url: &str, dest: &Path) -> larasan_core::error::Result<()> {
        self.unduh(url, dest, true)
    }

    fn fetch_text(&self, url: &str) -> larasan_core::error::Result<String> {
        let output = Command::new("curl.exe")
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

fn system_php_dir(app_root: &Path) -> Option<String> {
    std::env::var("PATH").ok().and_then(|path| {
        bootstrap::find_in_path("php-cgi.exe", &path).and_then(|file| {
            let dir = Path::new(&file)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(file));
            // Tawaran hanya ditampilkan kalau foldernya benar-benar bisa
            // dipakai sebagai PHP sistem.
            bootstrap::validate_system_php_dir(&dir, app_root)
                .ok()
                .map(|dir| dir.to_string_lossy().to_string())
        })
    })
}

#[tauri::command]
pub async fn setup_plan(app: AppHandle) -> Result<PlanView, String> {
    let setup = app.state::<SetupState>();
    let app_state = app.state::<AppState>();
    let fetcher = ProgressFetcher {
        progress: setup.0.clone(),
    };

    let app_root = app_state.with(|core| Ok(core.layout().root().to_path_buf()))?;
    let missing = app_state.with(|core| Ok(core.missing_components()))?;
    let tanpa_program = app_state.with(|core| Ok(core.komponen_tanpa_program()))?;
    let items = app_state.with(|core| {
        core.bootstrap_items(&fetcher)
            .map_err(|err| err.to_string())
    });
    Ok(match items {
        Ok(items) => PlanView {
            missing,
            tanpa_program,
            items,
            system_php: system_php_dir(&app_root),
            error: None,
        },
        Err(err) => PlanView {
            missing,
            tanpa_program,
            items: Vec::new(),
            system_php: system_php_dir(&app_root),
            error: Some(err),
        },
    })
}

fn run_setup(app: AppHandle, ids: Vec<String>) {
    let setup = app.state::<SetupState>();
    let app_state = app.state::<AppState>();
    let fetcher = ProgressFetcher {
        progress: setup.0.clone(),
    };

    let plan = app_state.with(|core| {
        core.bootstrap_items(&fetcher)
            .map_err(|err| err.to_string())
    });
    let items = match plan {
        Ok(items) => items,
        Err(err) => {
            setup.update(|progress| {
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
        setup.update(|progress| {
            progress.component = item.id.clone();
            progress.stage = "preparing".to_string();
            progress.downloaded = 0;
            progress.total = None;
        });
        // Paket yang ikut installer dipasang dari folder aplikasi lebih dulu:
        // tidak ada yang perlu diunduh, dan pemasangan tetap jalan tanpa
        // jaringan. Arsip yang tidak ikut installer membuat alurnya kembali ke
        // unduhan biasa, dan arsip yang rusak dilaporkan apa adanya.
        let dari_bawaan = app_state.with(|core| {
            core.pasang_komponen_dari_bawaan(&item.id)
                .map_err(|err| err.to_string())
        });
        match dari_bawaan {
            Ok(Some(version)) => {
                setup.update(|progress| {
                    progress.finished.push(format!("{} {version}", item.id));
                    progress.stage = "installed".to_string();
                });
                continue;
            }
            Ok(None) => {}
            Err(err) => {
                setup.update(|progress| {
                    progress.running = false;
                    progress.error = Some(format!("{}: {err}", item.id));
                });
                return;
            }
        }

        let outcome = app_state.with(|core| {
            core.bootstrap_install(&item, &fetcher)
                .map(|report| report.version)
                .map_err(|err| err.to_string())
        });
        match outcome {
            Ok(version) => setup.update(|progress| {
                progress.finished.push(format!("{} {version}", item.id));
                progress.stage = "installed".to_string();
            }),
            Err(err) => {
                setup.update(|progress| {
                    progress.running = false;
                    progress.error = Some(format!("{}: {err}", item.id));
                });
                return;
            }
        }
    }

    setup.update(|progress| {
        progress.running = false;
        progress.stage = "done".to_string();
        progress.component.clear();
    });
}

#[tauri::command]
pub fn setup_start(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    let setup = app.state::<SetupState>();
    if setup.snapshot().running {
        return Err("a setup run is already in progress".to_string());
    }
    setup.update(|progress| {
        *progress = SetupProgress {
            running: true,
            stage: "starting".to_string(),
            ..SetupProgress::default()
        };
    });

    let handle = app.clone();
    std::thread::spawn(move || run_setup(handle, ids));
    Ok(())
}

#[tauri::command]
pub async fn setup_progress(state: State<'_, SetupState>) -> Result<SetupView, String> {
    let progress = state.snapshot();
    Ok(SetupView {
        running: progress.running,
        component: progress.component,
        stage: progress.stage,
        downloaded: progress.downloaded,
        total: progress.total,
        finished: progress.finished,
        error: progress.error,
    })
}

#[tauri::command]
pub async fn setup_use_system_php(app: AppHandle, path: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.with(|core| {
        // Path datang dari webview: validasi dulu di sisi Rust supaya folder
        // yang tidak berisi php-cgi.exe tidak pernah tersimpan.
        let validated = larasan_core::bootstrap::validate_system_php_dir(
            std::path::Path::new(&path),
            core.layout().root(),
        )
        .map_err(|err| err.to_string())?;
        let mut settings = core.settings();
        settings.system_php_dir = Some(validated);
        core.apply_settings(settings).map_err(|err| err.to_string())
    })
}
