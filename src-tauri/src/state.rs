//! State yang dibagi ke seluruh command Tauri.

use std::sync::Mutex;

use larasan_core::engine::Larasan;
use larasan_core::Layout;

pub struct AppState {
    core: Mutex<Option<Larasan>>,
    startup_error: Mutex<Option<String>>,
    startup_notes: Mutex<Vec<String>>,
}

impl AppState {
    pub fn open() -> Self {
        match Layout::discover().and_then(Larasan::open) {
            Ok(mut core) => {
                // Sisa proses dari sesi yang crash dibersihkan saat aplikasi
                // dibuka, bukan dibiarkan memegang port 80/3306.
                let notes: Vec<String> = core
                    .cleanup_orphans()
                    .into_iter()
                    .map(|item| {
                        format!("stopped a leftover process from a previous session: {item}")
                    })
                    .collect();
                Self {
                    core: Mutex::new(Some(core)),
                    startup_error: Mutex::new(None),
                    startup_notes: Mutex::new(notes),
                }
            }
            Err(err) => Self {
                core: Mutex::new(None),
                startup_error: Mutex::new(Some(err.to_string())),
                startup_notes: Mutex::new(Vec::new()),
            },
        }
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Larasan) -> Result<T, String>) -> Result<T, String> {
        let mut guard = self.core.lock().map_err(|_| {
            "state aplikasi rusak (mutex poisoned), mulai ulang Larasan".to_string()
        })?;
        match guard.as_mut() {
            Some(core) => f(core),
            None => {
                let message = self
                    .startup_error
                    .lock()
                    .ok()
                    .and_then(|value| value.clone())
                    .unwrap_or_else(|| "Larasan could not be opened".to_string());
                Err(message)
            }
        }
    }

    /// Catatan dari pekerjaan yang dilakukan saat aplikasi dibuka.
    pub fn startup_notes(&self) -> Vec<String> {
        self.startup_notes
            .lock()
            .map(|notes| notes.clone())
            .unwrap_or_default()
    }

    pub fn stop_all_quietly(&self) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                let _ = core.stop_all();
            }
        }
    }
}
