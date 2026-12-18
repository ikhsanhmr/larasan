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
                let mut notes: Vec<String> = core
                    .cleanup_orphans()
                    .into_iter()
                    .map(|item| {
                        format!("stopped a leftover process from a previous session: {item}")
                    })
                    .collect();
                // B-19: service yang menyala saat aplikasi terakhir ditutup
                // dinyalakan lagi, dan hasilnya dilaporkan sebagai catatan.
                notes.extend(core.resume_desired());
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

    /// Mengganti nama state.json yang rusak lalu membuka Larasan dengan
    /// pengaturan bawaan. Berkas lama tidak dihapus, hanya diganti nama, jadi
    /// pengguna tetap bisa memeriksanya nanti.
    pub fn start_with_defaults(&self) -> Result<larasan_core::engine::Snapshot, String> {
        let layout = Layout::discover().map_err(|err| err.to_string())?;
        let pindah = larasan_core::state::State::quarantine(&layout.state_file())
            .map_err(|err| err.to_string())?;
        let mut core = Larasan::open(layout).map_err(|err| err.to_string())?;
        let mut notes: Vec<String> = core
            .cleanup_orphans()
            .into_iter()
            .map(|item| format!("stopped a leftover process from a previous session: {item}"))
            .collect();
        if let Some(path) = pindah {
            notes.push(format!(
                "the unreadable state file was renamed to {}",
                path.display()
            ));
        }
        let mut snapshot = core.snapshot();
        snapshot.notes.extend(notes);
        {
            let mut guard = self.core.lock().map_err(|_| {
                "state aplikasi rusak (mutex poisoned), mulai ulang Larasan".to_string()
            })?;
            *guard = Some(core);
        }
        if let Ok(mut error) = self.startup_error.lock() {
            *error = None;
        }
        if let Ok(mut startup) = self.startup_notes.lock() {
            *startup = Vec::new();
        }
        Ok(snapshot)
    }

    /// Salinan `Layout`, diambil dengan kunci yang dilepas segera.
    ///
    /// Dipakai perintah yang harus bekerja di luar kunci state (mis. unduhan
    /// komponen) tetapi perlu tahu folder aplikasi.
    pub fn layout(&self) -> Result<Layout, String> {
        self.with(|core| Ok(core.layout().clone()))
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

    /// Menyalakan kembali service yang sebelumnya diminta menyala, tanpa
    /// mengembalikan galat. Dipakai jalur pembaruan: kalau pemasangan gagal,
    /// lingkungan kerja pengguna harus kembali seperti semula.
    // Jalur pembaruan belum memanggil ini; dibiarkan agar siap dipakai.
    #[allow(dead_code)]
    pub fn resume_desired_quietly(&self) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                let _ = core.resume_desired();
            }
        }
    }

    /// Apakah ada service yang menyala. Dipakai penjaga pemasangan pembaruan:
    /// berkas komponen dipegang proses yang sedang berjalan.
    pub fn any_service_running(&self) -> bool {
        self.with(|core| Ok(core.service_statuses().iter().any(|status| status.running)))
            .unwrap_or(false)
    }

    pub fn stop_all_quietly(&self) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                let _ = core.stop_all();
            }
        }
    }
}
