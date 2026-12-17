//! State yang dibagi ke seluruh command Tauri.

use std::sync::Mutex;

use larasan_core::engine::Larasan;
use larasan_core::Layout;

pub struct AppState {
    core: Mutex<Option<Larasan>>,
    startup_error: Mutex<Option<String>>,
}

impl AppState {
    pub fn open() -> Self {
        match Layout::discover().and_then(Larasan::open) {
            Ok(core) => Self {
                core: Mutex::new(Some(core)),
                startup_error: Mutex::new(None),
            },
            Err(err) => Self {
                core: Mutex::new(None),
                startup_error: Mutex::new(Some(err.to_string())),
            },
        }
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Larasan) -> Result<T, String>) -> Result<T, String> {
        let mut guard = self
            .core
            .lock()
            .map_err(|_| "state aplikasi rusak (mutex poisoned), mulai ulang Larasan".to_string())?;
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

    pub fn stop_all_quietly(&self) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                let _ = core.stop_all();
            }
        }
    }
}
