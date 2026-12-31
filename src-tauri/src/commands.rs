//! Command yang dipanggil dari UI.

use larasan_core::backup::RestoreReport;
use larasan_core::catalog::{self, ComponentTemplate};
use larasan_core::download::{CurlFetcher, InstallReport};
use larasan_core::engine::{
    ActionReport, ApacheSiap, ComponentView, SiteView, Snapshot, SyncReport,
};
use larasan_core::phpini::Extension;
use larasan_core::profiles::Profile;
use larasan_core::quicksite::{QuickAppKind, QuickAppPlan};
use larasan_core::state::Settings;
use tauri::{AppHandle, Manager, State};

use crate::state::{AppState, Kegiatan};

/// Memasang ulang satu komponen dan mengembalikan kalimat hasilnya.
///
/// Instalasi yang sudah lengkap tidak dipasang ulang: memasang ulang paket
/// yang sehat berarti menghapus folder yang bekerja lalu menulisnya lagi, dan
/// itu hanya menambah risiko tanpa manfaat. Untuk keadaan itu hasilnya adalah
/// kalimat "sudah lengkap", bukan pemasangan ulang.
#[tauri::command]
pub async fn repair_component(
    id: String,
    version: String,
    checksum: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Komponen);
    let template = catalog::find_template(&id)
        .ok_or_else(|| format!("component '{id}' is not in the catalog"))?;
    if let Some(pesan) = state.with(|core| Ok(core.apache_sudah_lengkap()))? {
        return Ok(pesan);
    }
    // Checksum boleh kosong: pakai yang tercatat saat dipasang, lalu yang
    // ditanam di aplikasi. Tanpa checksum sama sekali, pemasangan ulang tidak
    // dilakukan dan pesannya meminta nilai dari halaman vendor.
    let checksum = match checksum.map(|nilai| nilai.trim().to_string()) {
        Some(nilai) if !nilai.is_empty() => Some(nilai),
        _ => state.with(|core| Ok(core.checksum_perbaikan(&id, &version)))?,
    }
    .ok_or_else(|| {
        format!(
            "there is no SHA-256 for {id} {version} yet. Paste the value from the vendor's page to repair it."
        )
    })?;
    let mut component =
        catalog::resolve(&template, &version, Some(&checksum)).map_err(error_text)?;
    if let Some(url) = state.with(|core| Ok(core.url_tersimpan(&id, &version)))? {
        component.url = url;
    }
    // Unduhan tanpa memegang kunci state (B-32).
    let layout = state.layout()?;
    let prepared =
        larasan_core::download::prepare_component(&component, &layout, &CurlFetcher::system())
            .map_err(error_text)?;
    let laporan = state.with(|core| {
        core.repair_prepared(&component, &prepared)
            .map_err(error_text)
    })?;
    Ok(format!(
        "{} {} was reinstalled from a verified download, so its folder has the package's files again.",
        template.display, laporan.version
    ))
}

/// Menyimpan dan menerapkan skala tampilan antarmuka.
///
/// Nilai dijepit di backend (bukan hanya di UI): berkas state bisa disunting
/// tangan, dan antarmuka yang terbuka pada 300 persen tidak bisa dipakai.
/// Batasnya 100-150 persen; 100 persen selalu bisa dicapai dari menu.
#[tauri::command]
pub async fn set_ui_zoom(
    scale: f64,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<f64, String> {
    let skala = larasan_core::state::jepit_zoom(scale);
    state.with(|core| core.set_ui_zoom(skala).map_err(error_text))?;
    window.set_zoom(skala).map_err(|err| err.to_string())?;
    Ok(skala)
}

fn error_text(err: larasan_core::Error) -> String {
    err.to_string()
}

#[tauri::command]
pub async fn snapshot(state: State<'_, AppState>) -> Result<Snapshot, String> {
    let notes = state.startup_notes();
    state.with(|core| {
        let mut snapshot = core.snapshot();
        snapshot.notes.extend(notes);
        Ok(snapshot)
    })
}

/// Dipakai tombol "Start with default settings" saat berkas state tidak bisa
/// dibaca: berkas lama diganti nama, aplikasi dibuka dengan pengaturan bawaan.
#[tauri::command]
pub async fn start_with_defaults(
    state: State<'_, AppState>,
) -> Result<larasan_core::engine::Snapshot, crate::state::DefaultsError> {
    state.start_with_defaults()
}

/// Apakah tombol "mulai dengan pengaturan bawaan" masuk akal untuk ditawarkan.
///
/// False kalau galat pembukaan datang dari berkas state versi lebih baru:
/// berkasnya benar, jadi yang perlu dilakukan pengguna adalah memasang versi
/// Larasan yang lebih baru, bukan mengganti nama berkasnya.
#[tauri::command]
pub async fn can_start_with_defaults(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.can_start_with_defaults())
}

#[tauri::command]
pub async fn service_status(
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::process::ServiceStatus>, String> {
    state.with(|core| Ok(core.service_statuses()))
}

/// Memeriksa paket Apache sebelum dinyalakan dan, kalau tidak lengkap,
/// memasang ulangnya sekali. Unduhan berjalan tanpa memegang kunci state
/// (B-32); pemeriksaan dan pemasangan ulangnya ada di engine.
fn perbaiki_apache_kalau_perlu(state: &AppState) -> Result<Option<String>, String> {
    match state.with(|core| Ok(core.periksa_apache()))? {
        ApacheSiap::Siap => return Ok(None),
        // Keadaan yang tidak bisa diperbaiki otomatis (mis. bin/httpd.exe
        // hilang) diteruskan sebagai catatan. Dulu pesannya dibuang, jadi
        // pengguna hanya melihat galat Apache mentah tanpa tahu sebabnya.
        // Apache yang belum dipasang bukan keadaan rusak: tidak ada catatan.
        ApacheSiap::TidakBisaDiperbaiki { pesan } => {
            return if state.with(|core| Ok(core.versi_aktif("apache")))?.is_some() {
                Ok(Some(pesan))
            } else {
                Ok(None)
            };
        }
        ApacheSiap::PerluPerbaikan { .. } => {}
    }
    let versi = state
        .with(|core| Ok(core.versi_aktif("apache")))?
        .ok_or_else(|| "Apache is not installed".to_string())?;
    let template = catalog::find_template("apache")
        .ok_or_else(|| "component 'apache' is not in the catalog".to_string())?;
    // Unduhan diverifikasi dengan checksum yang sama seperti saat dipasang.
    // Versi yang dipasang Larasan lama tidak mencatatnya, jadi checksum yang
    // ditanam di aplikasi (checksum_bawaan) dipakai. Kalau versi itu tidak ada
    // di tabel, pemasangan ulang otomatis tidak boleh menebak.
    let checksum = state
        .with(|core| Ok(core.checksum_perbaikan("apache", &versi)))?
        .ok_or_else(|| format!(
            "Apache {versi} was installed by an older Larasan that did not record the SHA-256 of its download, and this version has no checksum built into the app, so it cannot be reinstalled automatically without verifying it. Open Components, press Repair on Apache and paste the SHA-256 from the vendor's page."
        ))?;
    let mut component = catalog::resolve(&template, &versi, Some(&checksum)).map_err(error_text)?;
    // Arsip yang dulu dipakai mungkin sudah dipindahkan vendor; pakai URL yang
    // tercatat supaya tidak bergantung pada tebakan.
    if let Some(url) = state.with(|core| Ok(core.url_tersimpan("apache", &versi)))? {
        component.url = url;
    }
    let layout = state.layout()?;
    let prepared =
        larasan_core::download::prepare_component(&component, &layout, &CurlFetcher::system())
            .map_err(error_text)?;
    state.with(|core| {
        core.perbaiki_apache_dengan(&component, &prepared)
            .map_err(error_text)
    })
}

// B-30: menyalakan dan mematikan layanan menjalankan proses, menunggu port
// terbuka, dan kadang mengunduh komponen. Semua itu pekerjaan berat, dan
// menjalankannya di jalur async membuat jendela membeku sampai selesai.
// Perintah di bawah memindahkannya ke tugas latar; UI tetap bisa menggambar
// dan menampilkan kabar kemajuan selama menunggu.
#[tauri::command]
pub async fn start_all(urutan: u64, state: State<'_, AppState>) -> Result<ActionReport, String> {
    if !state.terima_perintah_layanan(urutan) {
        // Tidak ada yang dijalankan: perintah yang lebih baru menggantikan
        // yang ini, jadi tidak ada yang dimulai dan tidak ada yang dihentikan.
        // Medan yang tidak disebut di sini memakai Default, supaya medan baru
        // di ActionReport tidak memerahkan kompilasi crate ini - crate ini
        // tidak ikut dikompilasi di mesin pengembangan Linux.
        return Ok(larasan_core::engine::ActionReport {
            notes: vec!["a newer service command replaced this one, so it was not run".to_string()],
            ..Default::default()
        });
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let catatan = perbaiki_apache_kalau_perlu(&state)?;
        let mut report = state.with(|core| Ok(core.start_all(&CurlFetcher::system())))?;
        if let Some(note) = catatan {
            report.notes.insert(0, note);
        }
        Ok(report)
    })
    .await
    .map_err(|err| format!("could not start the services: {err}"))?
}

#[tauri::command]
pub async fn stop_all(urutan: u64, state: State<'_, AppState>) -> Result<ActionReport, String> {
    if !state.terima_perintah_layanan(urutan) {
        // Tidak ada yang dijalankan: perintah yang lebih baru menggantikan
        // yang ini, jadi tidak ada yang dimulai dan tidak ada yang dihentikan.
        // Medan yang tidak disebut di sini memakai Default, supaya medan baru
        // di ActionReport tidak memerahkan kompilasi crate ini - crate ini
        // tidak ikut dikompilasi di mesin pengembangan Linux.
        return Ok(larasan_core::engine::ActionReport {
            notes: vec!["a newer service command replaced this one, so it was not run".to_string()],
            ..Default::default()
        });
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.with(|core| Ok(core.stop_all())))
        .await
        .map_err(|err| format!("could not stop the services: {err}"))?
}

#[tauri::command]
pub async fn start_service(
    id: String,
    urutan: u64,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if !state.terima_perintah_layanan(urutan) {
        return Ok("a newer service command replaced this one, so it was not run".to_string());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let catatan = if id == "apache" {
            perbaiki_apache_kalau_perlu(&state)?
        } else {
            None
        };
        state.with(|core| {
            core.start_service(&id)
                .map(|status| match catatan {
                    Some(note) => format!("{note} {}", status.detail),
                    None => status.detail,
                })
                .map_err(error_text)
        })
    })
    .await
    .map_err(|err| format!("could not start the service: {err}"))?
}

#[tauri::command]
pub async fn stop_service(
    id: String,
    urutan: u64,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if !state.terima_perintah_layanan(urutan) {
        return Ok("a newer service command replaced this one, so it was not run".to_string());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.with(|core| {
            core.stop_service(&id)
                .map(|status| status.detail)
                .map_err(error_text)
        })
    })
    .await
    .map_err(|err| format!("could not stop the service: {err}"))?
}

#[tauri::command]
pub async fn restart_service(
    id: String,
    urutan: u64,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if !state.terima_perintah_layanan(urutan) {
        return Ok("a newer service command replaced this one, so it was not run".to_string());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let catatan = if id == "apache" {
            perbaiki_apache_kalau_perlu(&state)?
        } else {
            None
        };
        state.with(|core| {
            core.restart_service(&id)
                .map(|status| match catatan {
                    Some(note) => format!("{note} {}", status.detail),
                    None => status.detail,
                })
                .map_err(error_text)
        })
    })
    .await
    .map_err(|err| format!("could not restart the service: {err}"))?
}

/// Memilih ulang port web server dan database kalau port yang dikonfigurasi
/// sedang dipakai program lain. Port yang kosong tidak diubah.
#[tauri::command]
pub async fn choose_free_ports(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state.with(|core| core.choose_free_ports().map_err(error_text))
}

#[tauri::command]
pub async fn sync_sites(state: State<'_, AppState>) -> Result<SyncReport, String> {
    state.with(|core| core.sync_sites().map_err(error_text))
}

#[tauri::command]
pub async fn set_site_paused(
    name: String,
    paused: bool,
    state: State<'_, AppState>,
) -> Result<SyncReport, String> {
    state.with(|core| core.set_site_paused(&name, paused).map_err(error_text))
}

#[tauri::command]
pub async fn set_web_server(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.set_web_server(&id).map_err(error_text))
}

#[tauri::command]
pub async fn sites(state: State<'_, AppState>) -> Result<Vec<SiteView>, String> {
    state.with(|core| core.sites().map_err(error_text))
}

#[tauri::command]
pub async fn components(state: State<'_, AppState>) -> Result<Vec<ComponentView>, String> {
    state.with(|core| Ok(core.components()))
}

#[tauri::command]
pub async fn catalog_templates() -> Result<Vec<ComponentTemplate>, String> {
    Ok(catalog::templates())
}

#[tauri::command]
pub async fn install_component(
    id: String,
    version: String,
    checksum: Option<String>,
    state: State<'_, AppState>,
) -> Result<InstallReport, String> {
    // Unduhan dan penulisan folder komponen sama-sama panjang; pemasangan
    // pembaruan menunggu sampai keduanya selesai.
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Komponen);
    let template = catalog::find_template(&id)
        .ok_or_else(|| format!("component '{id}' is not in the catalog"))?;
    let component =
        catalog::resolve(&template, &version, checksum.as_deref()).map_err(error_text)?;
    // B-32: unduhan berjalan tanpa memegang kunci state aplikasi. Kalau
    // unduhan ada di dalam `state.with`, setiap perintah lain (status service,
    // snapshot) menunggu sampai unduhan selesai.
    let layout = state.layout()?;
    let prepared =
        larasan_core::download::prepare_component(&component, &layout, &CurlFetcher::system())
            .map_err(error_text)?;
    state.with(|core| {
        core.install_prepared(&component, &prepared)
            .map_err(error_text)
    })
}

/// Daftar versi Node.js atau Python yang bisa dipasang, dari indeks vendor.
#[tauri::command]
pub async fn runtime_versions(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::runtime::VersiRuntime>, String> {
    state.with(|core| core.runtime_versions(&id).map_err(error_text))
}

/// Daftar versi Composer yang bisa dipasang, dari getcomposer.org.
#[tauri::command]
pub async fn composer_versions(
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::composer::VersiTersedia>, String> {
    state.with(|core| core.composer_versions().map_err(error_text))
}

/// Menjalankan backup otomatis kalau jadwalnya sudah tiba.
#[tauri::command]
pub async fn backup_otomatis(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state
        .with(|core| core.backup_otomatis().map_err(error_text))
        .map(|hasil| hasil.map(|path| path.to_string_lossy().to_string()))
}

/// Situs yang sedang diekspos ngrok, kalau tunnel menyala.
#[tauri::command]
pub async fn ngrok_situs(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state.with(|core| Ok(core.ngrok_situs()))
}

/// Menyalakan tunnel ngrok untuk satu situs, dengan host header situs itu.
#[tauri::command]
pub async fn ngrok_start_situs(
    name: String,
    state: State<'_, AppState>,
) -> Result<larasan_core::engine::NgrokTunnel, String> {
    state.with(|core| core.ngrok_start_situs(&name).map_err(error_text))
}

/// Daftar versi phpMyAdmin yang bisa dipasang, dari phpmyadmin.net.
#[tauri::command]
pub async fn phpmyadmin_versions(
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::runtime::VersiRuntime>, String> {
    state.with(|core| core.phpmyadmin_versions().map_err(error_text))
}

/// Versi Composer yang akan dipakai, kalau ada yang terpasang.
#[tauri::command]
pub async fn composer_terpasang(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state.with(|core| Ok(core.composer_terpasang()))
}

#[tauri::command]
pub async fn switch_version(
    id: String,
    version: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Komponen);
    state.with(|core| core.switch_version(&id, &version).map_err(error_text))
}

#[tauri::command]
pub async fn profiles(
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::engine::ProfileView>, String> {
    state.with(|core| Ok(core.profiles()))
}

/// Menyimpan profil: menambah yang baru atau mengubah isi yang sudah ada.
#[tauri::command]
pub async fn save_profile(
    name: String,
    profile: Profile,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.with(|core| core.save_profile(&name, profile).map_err(error_text))
}

/// Menghapus profil. Profil bawaan ditolak backend, bukan hanya di UI.
#[tauri::command]
pub async fn delete_profile(name: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.delete_profile(&name).map_err(error_text))
}

#[tauri::command]
pub async fn start_profile(
    name: String,
    urutan: u64,
    state: State<'_, AppState>,
) -> Result<ActionReport, String> {
    if !state.terima_perintah_layanan(urutan) {
        // Tidak ada yang dijalankan: perintah yang lebih baru menggantikan
        // yang ini, jadi tidak ada yang dimulai dan tidak ada yang dihentikan.
        // Medan yang tidak disebut di sini memakai Default, supaya medan baru
        // di ActionReport tidak memerahkan kompilasi crate ini - crate ini
        // tidak ikut dikompilasi di mesin pengembangan Linux.
        return Ok(larasan_core::engine::ActionReport {
            notes: vec!["a newer service command replaced this one, so it was not run".to_string()],
            ..Default::default()
        });
    }
    // B-30: satu profil menyalakan beberapa layanan sekaligus.
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.with(|core| {
            core.start_profile(&name, &CurlFetcher::system())
                .map_err(error_text)
        })
    })
    .await
    .map_err(|err| format!("could not start the profile: {err}"))?
}

#[tauri::command]
pub async fn tail_log(
    service: String,
    lines: usize,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    state.with(|core| core.tail_log(&service, lines).map_err(error_text))
}

#[tauri::command]
pub async fn read_php_ini(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.read_php_ini().map_err(error_text))
}

#[tauri::command]
pub async fn set_php_directive(
    key: String,
    value: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.with(|core| core.set_php_directive(&key, &value).map_err(error_text))
}

#[tauri::command]
pub async fn php_extensions(state: State<'_, AppState>) -> Result<Vec<Extension>, String> {
    state.with(|core| core.php_extensions().map_err(error_text))
}

#[tauri::command]
pub async fn set_php_extension(
    name: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.with(|core| core.set_php_extension(&name, enabled).map_err(error_text))
}

#[tauri::command]
pub async fn quick_app(
    kind: String,
    name: String,
    checksum: Option<String>,
    state: State<'_, AppState>,
) -> Result<QuickAppPlan, String> {
    let kind = QuickAppKind::from_id(&kind).map_err(error_text)?;
    state.with(|core| {
        core.quick_app(kind, &name, checksum.as_deref(), &CurlFetcher::system())
            .map_err(error_text)
    })
}

#[tauri::command]
pub async fn make_cert(name: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.make_cert(&name).map_err(error_text))
}

#[tauri::command]
pub async fn backup_now(
    engine: String,
    database: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    // Penjaga pemasangan pembaruan: backup yang sedang menulis tidak boleh
    // ditimpa versi baru di tengah jalan.
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Backup);
    state.with(|core| {
        core.backup_now(&engine, &database)
            .map(|path| path.to_string_lossy().to_string())
            .map_err(error_text)
    })
}

/// Satu backup untuk panel Database: `path` dikirim supaya UI tidak menyusun
/// jalur sendiri.
#[derive(serde::Serialize)]
pub struct BackupItem {
    pub file: String,
    pub path: String,
    pub engine: String,
    pub database: String,
    pub created_at: u64,
    /// Ukuran berkas backup dalam byte, dari metadata berkas.
    ///
    /// 0 berarti berkasnya tidak terbaca atau sudah tidak ada. Entri seperti
    /// itu tetap dikirim supaya UI bisa menampilkannya dengan jelas dan
    /// mematikan tombol Restore; restore yang dicoba tetap gagal dengan pesan
    /// yang menyebut berkasnya tidak ada. Backup yang hilang diam-diam lebih
    /// membingungkan daripada backup yang jelas tidak bisa dipulihkan.
    pub byte_size: u64,
}

/// Daftar backup di `data/backups`, terbaru dulu.
///
/// Manifest yang rusak atau belum ada menghasilkan daftar kosong, bukan galat:
/// panel Database menampilkan "belum ada backup" dan pengguna tetap bisa
/// membuat backup baru.
#[tauri::command]
pub async fn list_backups(state: State<'_, AppState>) -> Result<Vec<BackupItem>, String> {
    state.with(|core| {
        Ok(core
            .backups()
            .into_iter()
            .map(|(entry, path)| BackupItem {
                file: entry.file,
                byte_size: std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0),
                path: path.to_string_lossy().to_string(),
                engine: entry.engine,
                database: entry.database,
                created_at: entry.created_at,
            })
            .collect())
    })
}

/// Restore database dari berkas backup Larasan. `confirmed` harus true dan
/// `database` harus sama dengan nama database yang tercatat di manifest
/// backup; tanpa itu perintah ini menolak berjalan.
#[tauri::command]
pub async fn restore_database(
    engine: String,
    database: String,
    dump: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> Result<RestoreReport, String> {
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Restore);
    state.with(|core| {
        core.restore_backup(&engine, &database, std::path::Path::new(&dump), confirmed)
            .map_err(error_text)
    })
}

/// Keadaan manifest cadangan yang tidak terbaca, beserta berkas `.sql` yang
/// ada di folder cadangan.
///
/// B-20: saat manifest rusak daftar biasa kosong, dan pengguna hanya melihat
/// "belum ada backup" padahal berkasnya utuh. Perintah ini memberi tahu sebab
/// kerusakannya dan berkas mana saja yang masih bisa dipulihkan lewat jalur
/// paksa.
#[derive(serde::Serialize)]
pub struct ManifestCadanganView {
    pub sebab: String,
    pub berkas: Vec<BackupItem>,
}

#[tauri::command]
pub async fn manifest_cadangan(
    state: State<'_, AppState>,
) -> Result<Option<ManifestCadanganView>, String> {
    state.with(|core| {
        let Some(sebab) = core.manifest_cadangan_rusak() else {
            return Ok(None);
        };
        let dir = core.layout().backups();
        let berkas = core
            .cadangan_tanpa_manifest()
            .into_iter()
            .map(|(file, byte_size)| BackupItem {
                path: dir.join(&file).to_string_lossy().to_string(),
                file,
                engine: larasan_core::backup::ENGINE.to_string(),
                // Nama database tidak tercatat: itulah sebabnya pengguna yang
                // menyebutkannya di jalur paksa.
                database: String::new(),
                created_at: 0,
                byte_size,
            })
            .collect();
        Ok(Some(ManifestCadanganView { sebab, berkas }))
    })
}

/// Pemulihan paksa saat manifest tidak terbaca. Pengguna menyebut sendiri
/// database tujuannya, dan `confirmed` wajib true. Isi berkasnya tetap
/// diverifikasi di larasan-core, jadi berkas terpotong ditolak.
#[tauri::command]
pub async fn restore_database_paksa(
    database: String,
    dump: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> Result<RestoreReport, String> {
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Restore);
    state.with(|core| {
        core.restore_backup_paksa(&database, std::path::Path::new(&dump), confirmed)
            .map_err(error_text)
    })
}

/// Apakah Larasan ikut dijalankan saat pengguna masuk. Dibaca dari sistem,
/// bukan dari state, supaya centang di Preferences mencerminkan kenyataan.
#[tauri::command]
pub fn autostart() -> bool {
    larasan_core::autostart::enabled()
}

/// Menyalakan atau mematikan autostart dan mengembalikan keadaan sebenarnya
/// sesudah ditulis. Gagal menulis registry/LaunchAgent dilaporkan sebagai
/// galat, bukan diam-diam dianggap berhasil.
#[tauri::command]
pub fn set_autostart(enabled: bool, state: State<'_, AppState>) -> Result<bool, String> {
    // P4: niat pengguna disimpan di state, bukan hanya di registry. Tanpa itu
    // entri yang dihapus uninstaller versi lama tidak bisa dipasang kembali.
    let hasil = larasan_core::autostart::set(enabled)?;
    state.with(|core| {
        let mut settings = core.settings();
        settings.autostart_app = Some(hasil);
        core.apply_settings(settings).map_err(error_text)
    })?;
    Ok(hasil)
}

/// Membuka SQLsan tersambung ke satu database.
///
/// Password tidak dikirim: argumen proses terlihat oleh pengguna lain, dan
/// SQLsan meminta sendiri kalau perlu. Kalau SQLsan tidak terpasang, atau
/// versinya belum menerima argumen koneksi, hasilnya galat yang bisa dibaca
/// pengguna; tidak ada jendela kosong yang dibuka.
/// Menjalankan Composer untuk satu situs. `action` hanya "install" atau
/// "update"; seluruh keluaran masuk logs/<situs>.log.
#[tauri::command]
pub async fn composer_run(
    name: String,
    action: String,
    state: State<'_, AppState>,
) -> Result<larasan_core::composer::ComposerReport, String> {
    // Composer bisa berjalan lama; jangan menahan thread UI. Salinan state
    // diambil lebih dulu: `State` meminjam aplikasi, sedangkan spawn_blocking
    // menuntut nilai yang bisa hidup sendiri.
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Penanda dibuat di dalam tugas ini, jadi ia hidup selama Composer
        // berjalan dan lepas lagi kalau Composer gagal.
        let _kegiatan = state.mulai_kegiatan(Kegiatan::Composer);
        state.with(|core| core.composer_run(&name, &action).map_err(error_text))
    })
    .await
    .map_err(|err| format!("could not run Composer: {err}"))?
}

/// Membuka phpMyAdmin di peramban. Gagal dengan pesan jelas kalau phpMyAdmin
/// belum terpasang atau MariaDB belum menyala.
#[tauri::command]
pub async fn open_phpmyadmin(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.open_phpmyadmin().map_err(error_text))
}

/// Proses dari `Procfile` satu situs, beserta keadaannya.
#[tauri::command]
pub async fn list_site_services(
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::engine::SiteService>, String> {
    state.with(|core| core.site_services(&name).map_err(error_text))
}

/// Menyalakan satu entri Procfile sebuah situs. Nama situs dan nama entri
/// diteruskan apa adanya; yang memvalidasi keduanya adalah larasan-core.
#[tauri::command]
pub async fn start_site_service(
    name: String,
    service: String,
    state: State<'_, AppState>,
) -> Result<ActionReport, String> {
    state.with(|core| core.start_site_service(&name, &service).map_err(error_text))
}

/// Menghentikan satu entri Procfile sebuah situs.
#[tauri::command]
pub async fn stop_site_service(
    name: String,
    service: String,
    state: State<'_, AppState>,
) -> Result<ActionReport, String> {
    state.with(|core| core.stop_site_service(&name, &service).map_err(error_text))
}

/// Menghentikan layanan yang dinyalakan sebuah profil.
#[tauri::command]
pub async fn stop_profile(
    name: String,
    urutan: u64,
    state: State<'_, AppState>,
) -> Result<ActionReport, String> {
    if !state.terima_perintah_layanan(urutan) {
        // Tidak ada yang dijalankan: perintah yang lebih baru menggantikan
        // yang ini, jadi tidak ada yang dimulai dan tidak ada yang dihentikan.
        // Medan yang tidak disebut di sini memakai Default, supaya medan baru
        // di ActionReport tidak memerahkan kompilasi crate ini - crate ini
        // tidak ikut dikompilasi di mesin pengembangan Linux.
        return Ok(larasan_core::engine::ActionReport {
            notes: vec!["a newer service command replaced this one, so it was not run".to_string()],
            ..Default::default()
        });
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.with(|core| core.stop_profile(&name).map_err(error_text))
    })
    .await
    .map_err(|err| format!("could not stop the profile: {err}"))?
}

/// Berkas di folder satu situs, untuk halaman detail situs.
///
/// Entri yang tidak bisa dikirim (symlink ke luar folder situs, entri yang
/// tidak terbaca, atau lebih dari batas 500) dicatat di log aplikasi supaya
/// daftar yang terpotong tidak terlihat seperti folder yang memang sedikit.
/// Menyetel versi PHP satu situs dan menulis ulang vhost-nya.
///
/// Hasilnya laporan yang sama bentuknya dengan sync_sites, jadi UI memakai
/// tampilan hasil yang sudah ada. Versi yang belum terpasang, atau versi yang
/// belum aktif selama beberapa PHP-FPM belum bisa berjalan berdampingan,
/// ditolak dengan pesan yang menyebut versinya.
#[tauri::command]
pub async fn tulis_hosts_ulang(
    state: State<'_, AppState>,
) -> Result<larasan_core::engine::SyncReport, String> {
    state.with(|core| core.tulis_hosts_ulang().map_err(error_text))
}

#[tauri::command]
pub async fn bersihkan_hanya_baca_hosts(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.bersihkan_hanya_baca_hosts().map_err(error_text))
}

#[tauri::command]
pub async fn ukuran_data_lama(state: State<'_, AppState>) -> Result<u64, String> {
    state.with(|core| Ok(core.ukuran_data_lama()))
}

#[tauri::command]
pub async fn pilih_folder_data(
    folder: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state.with(|core| core.pilih_folder_data(&folder).map_err(error_text))
}

#[tauri::command]
pub async fn pilih_folder_proyek(
    folder: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state.with(|core| core.pilih_folder_proyek(&folder).map_err(error_text))
}

#[tauri::command]
pub async fn setujui_onedrive(state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.setujui_onedrive().map_err(error_text))
}

#[tauri::command]
pub async fn pakai_folder_lama(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.pakai_folder_lama().map_err(error_text))
}

#[tauri::command]
pub fn instance_conflict(state: State<'_, AppState>) -> Option<crate::state::Konflik> {
    state.konflik()
}

/// K-02: jalan keluar untuk berkas kunci yang dipegang program lain.
///
/// Jendela terblokir hanya boleh memberi tahu dan menghapus berkas kunci; ia
/// tidak membuka engine, jadi tidak ada state, vhost, atau hosts yang disentuh.
#[tauri::command]
pub fn hapus_kunci_instance(state: State<'_, AppState>) -> Result<(), String> {
    let konflik = state.konflik().ok_or("this window is not blocked")?;
    let jalur = konflik
        .kunci
        .ok_or("the lock file path is unknown, so it cannot be deleted from here")?;
    larasan_core::instance::hapus_kunci(std::path::Path::new(&jalur))
}

/// Memeriksa ulang apakah kunci sudah bisa diambil. Kunci yang berhasil
/// diambil langsung dilepas lagi: jendela ini tetap jendela terblokir, dan
/// pengguna tinggal membuka Larasan lagi.
#[tauri::command]
pub fn periksa_kunci_instance() -> Result<bool, String> {
    let layout = larasan_core::Layout::discover().map_err(|e| e.to_string())?;
    match larasan_core::instance::InstanceLock::acquire(layout.lock_file()) {
        Ok(kunci) => {
            drop(kunci);
            Ok(true)
        }
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
pub fn close_window(app: tauri::AppHandle) -> Result<(), String> {
    // Jendela salinan kedua hanya untuk memberi tahu; menutupnya bukan
    // perubahan apa pun pada data.
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn migrasi_ulang(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state.with(|core| Ok(core.migrasi_ulang()))
}

#[tauri::command]
pub async fn setujui_pengaturan_bawaan(state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.setujui_pengaturan_bawaan().map_err(error_text))
}

#[tauri::command]
pub async fn set_site_document_root(
    name: String,
    root: Option<String>,
    state: State<'_, AppState>,
) -> Result<larasan_core::engine::SyncReport, String> {
    state.with(|core| core.set_site_document_root(&name, root).map_err(error_text))
}

#[tauri::command]
pub async fn php_extension_status(
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::engine::EkstensiPhp>, String> {
    // Pemeriksaan dijalankan saat panel dibuka: `php -m` hanya membaca
    // keadaan, dan hasilnya harus yang sekarang, bukan yang tersimpan.
    state.with(|core| Ok(core.periksa_ekstensi_php()))
}

#[tauri::command]
pub async fn set_site_php(
    name: String,
    version: String,
    state: State<'_, AppState>,
) -> Result<larasan_core::engine::SyncReport, String> {
    state.with(|core| core.set_site_php(&name, &version).map_err(error_text))
}

#[tauri::command]
pub async fn list_site_files(
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<larasan_core::sitefiles::SiteFile>, String> {
    state.with(|core| {
        let (daftar, dilewati) = core.site_files(&name).map_err(error_text)?;
        if dilewati > 0 {
            core.catat_log(&format!(
                "site {name}: {dilewati} entri tidak dikirim ke UI (symlink ke luar folder situs, tidak terbaca, atau melewati batas {} entri)",
                larasan_core::sitefiles::BATAS_ENTRI
            ));
        }
        Ok(daftar)
    })
}

/// Catatan situs. Berkas yang belum ada menghasilkan string kosong, bukan galat.
#[tauri::command]
pub async fn read_site_notes(name: String, state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.site_notes(&name).map_err(error_text))
}

/// Menulis catatan situs. Ditolak kalau lebih dari 1 MB atau targetnya symlink.
#[tauri::command]
pub async fn write_site_notes(
    name: String,
    text: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.with(|core| core.write_site_notes(&name, &text).map_err(error_text))
}

/// Cek Linux: rujukan berkas yang ejaannya berbeda dari nama di disk.
///
/// Tidak ada argumen keadaan di sini: yang dikirim balik hanya temuan, dan
/// UI menampilkannya apa adanya.
#[tauri::command]
pub async fn cek_linux(
    name: String,
    state: State<'_, AppState>,
) -> Result<larasan_core::cek_linux::LaporanCek, String> {
    state.with(|core| core.cek_linux_situs(&name).map_err(error_text))
}

/// Paket hosting: zip berisi berkas situs dan dump yang sudah dirapikan.
#[tauri::command]
pub async fn paket_hosting(
    name: String,
    url_live: String,
    sql: Option<String>,
    state: State<'_, AppState>,
) -> Result<larasan_core::paket_hosting::Laporan, String> {
    state.with(|core| {
        core.paket_hosting_situs(&name, &url_live, sql.as_deref())
            .map_err(error_text)
    })
}

#[tauri::command]
pub async fn open_sqlsan(
    host: String,
    port: u16,
    user: String,
    database: String,
) -> Result<(), String> {
    let koneksi = larasan_core::sqlsan::Koneksi {
        host,
        port,
        user,
        database,
    };
    // Menjalankan proses dan menunggu sebentar tidak boleh menahan thread UI.
    tauri::async_runtime::spawn_blocking(move || larasan_core::sqlsan::buka(&koneksi))
        .await
        .map_err(|err| format!("could not open SQLsan: {err}"))?
}

#[tauri::command]
pub async fn ngrok_set_token(token: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.set_ngrok_token(&token).map_err(error_text))
}

#[tauri::command]
pub async fn ngrok_start(
    domain: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state.with(|core| core.ngrok_start(domain.as_deref()).map_err(error_text))
}

#[tauri::command]
pub async fn ngrok_stop(state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| core.ngrok_stop().map_err(error_text))
}

#[tauri::command]
pub async fn ngrok_url(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state.with(|core| core.ngrok_public_url().map_err(error_text))
}

/// Apakah token ngrok sudah disimpan.
///
/// Hanya keadaannya, bukan tokennya: token tidak pernah dikirim balik ke UI,
/// tidak ditulis ke log, dan tidak ditampilkan lagi setelah disimpan.
#[tauri::command]
pub async fn ngrok_has_token(state: State<'_, AppState>) -> Result<bool, String> {
    state.with(|core| Ok(larasan_core::ngrok::has_token(core.layout())))
}

#[tauri::command]
pub async fn port_report(state: State<'_, AppState>) -> Result<Vec<PortInfo>, String> {
    state.with(|core| {
        Ok(core
            .port_report()
            .into_iter()
            .map(|(port, state)| PortInfo {
                port,
                free: state == larasan_core::ports::PortState::Free,
                state: match state {
                    larasan_core::ports::PortState::Free => "free",
                    larasan_core::ports::PortState::InUse => "in-use",
                    larasan_core::ports::PortState::NeedsPrivilege => "needs-privilege",
                }
                .to_string(),
            })
            .collect())
    })
}

#[tauri::command]
pub async fn hosts_preview(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.hosts_block_preview().map_err(error_text))
}

/// Membersihkan sisa PostgreSQL dari versi sebelumnya: folder `data/postgres`
/// dan berkas `data/secrets/postgres-*.txt`. Pembersihan yang sama berjalan
/// sekali saat aplikasi dibuka; perintah ini untuk tombol di Preferences.
#[tauri::command]
pub async fn clean_postgres_remnants(
    state: State<'_, AppState>,
) -> Result<larasan_core::cleanup::CleanupReport, String> {
    let _kegiatan = state.mulai_kegiatan(Kegiatan::Pembersihan);
    state.with(|core| Ok(larasan_core::cleanup::bersihkan(core.layout())))
}

/// Membuat database contoh dan pengguna PostgreSQL dari panel Database.
#[tauri::command]
pub async fn create_postgres_database(state: State<'_, AppState>) -> Result<String, String> {
    state.with(|core| core.buat_database_postgres().map_err(error_text))
}

#[tauri::command]
pub async fn save_settings(settings: Settings, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| {
        if settings.tld.trim().is_empty() {
            return Err("TLD must not be empty".to_string());
        }
        if settings.http_port == settings.php_fastcgi_port {
            return Err("the HTTP port and the PHP FastCGI port must differ".to_string());
        }
        core.apply_settings(settings).map_err(error_text)
    })
}

#[tauri::command]
pub async fn window_action(app: AppHandle, action: String) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "the main window is gone".to_string())?;
    match action.as_str() {
        // Geser jendela diminta eksplisit dari bilah judul. Penanda
        // data-tauri-drag-region tetap dipasang, tetapi pemilik melaporkan
        // jendela tidak bisa dipindahkan di Windows, jadi jalur ini tidak
        // bergantung pada penanda itu saja.
        "drag" => window.start_dragging().map_err(|err| err.to_string()),
        // Minimize harus bekerja pada keadaan apa pun: normal, maximize, dan
        // sesudah keluar dari maximize. Pada jendela tanpa bingkai, satu
        // panggilan kadang diabaikan kalau jendela baru saja berpindah keadaan,
        // jadi hasilnya diperiksa dan dicoba sekali lagi sebelum menyerah.
        "minimize" => {
            window.minimize().map_err(|err| err.to_string())?;
            if !window.is_minimized().unwrap_or(true) {
                window.minimize().map_err(|err| err.to_string())?;
            }
            Ok(())
        }
        "maximize" => {
            // Tombol ini mengubah keadaan, bukan hanya memaksimalkan: jendela
            // yang sudah maximize harus kembali ke ukuran normal. Dulu cabang
            // ini memanggil unminimize(), sehingga tombolnya tidak pernah
            // mengembalikan jendela maximize ke keadaan normal.
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize().map_err(|err| err.to_string())
            } else {
                window.maximize().map_err(|err| err.to_string())
            }
        }
        "close" => window.close().map_err(|err| err.to_string()),
        other => Err(format!("unknown window action: {other}")),
    }
}

/// Keadaan maximize jendela, supaya UI bisa menampilkan tombol Restore.
///
/// Tanpa ini tombol maximize tidak pernah berubah rupa sesudah jendela
/// maximize: pemilik melihat tombol maximize, menekannya, jendela sudah
/// maximize, dan tidak ada tanda apa pun bahwa jendela sekarang bisa
/// dikembalikan.
#[tauri::command]
pub async fn window_state(app: AppHandle) -> Result<bool, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "the main window is gone".to_string())?;
    Ok(window.is_maximized().unwrap_or(false))
}

#[tauri::command]
pub async fn open_url(url: String) -> Result<(), String> {
    larasan_core::platform::open_url(&url).map_err(error_text)
}

#[tauri::command]
pub async fn open_path(kind: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with(|core| {
        let path = match kind.as_str() {
            "root" => core.layout().root().to_path_buf(),
            "www" => core.layout().www(),
            "logs" => core.layout().logs(),
            "data" => core.layout().data(),
            "data-lama" => core.layout().root().join("data"),
            "etc" => core.layout().etc(),
            "bin" => core.layout().bin(),
            "apache-bin" => core
                .folder_komponen_aktif("apache")
                .ok_or_else(|| "Apache is not installed".to_string())?,
            "terminal" => {
                let root = core.layout().root().to_path_buf();
                let path = core.path_proses();
                return larasan_core::platform::open_terminal(&root, path.as_deref())
                    .map_err(error_text);
            }
            other => return Err(format!("unknown folder: {other}")),
        };
        larasan_core::platform::open_path(&path).map_err(error_text)
    })
}

#[derive(serde::Serialize)]
pub struct PortInfo {
    pub port: u16,
    pub free: bool,
    /// N-05: "free", "in-use", atau "needs-privilege".
    pub state: String,
}
