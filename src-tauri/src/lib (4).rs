//! Lapisan Tauri: jendela, tray, dan jembatan ke `larasan-core`.

mod commands;
pub mod copot;
mod setup;
mod state;
mod update;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

use state::AppState;

pub fn run() -> Result<(), String> {
    // Kunci satu instance diambil sebelum state dibuka. Tanpa ini jendela
    // kedua membaca state yang sama, menimpanya, dan pembersihan proses sisa
    // di jendela kedua mematikan service yang sedang dipakai jendela pertama.
    let layout = larasan_core::Layout::discover()
        .map_err(|e| format!("could not find the Larasan folder: {e}"))?;
    // Salinan kedua tidak lagi langsung keluar: jendelanya dibuka dalam mode
    // terblokir, tanpa engine, supaya pengguna melihat penjelasan (keadaan 2
    // katalog) dan bisa menutupnya sendiri. Tidak ada state atau berkas hosts
    // yang disentuh karena AppState::blocked tidak membuka engine.
    // Kunci harus hidup selama proses. Dulu kunci dilepas sesudah diambil
    // (drop(lock)), jadi jendela kedua yang dibuka beberapa saat kemudian
    // lolos, membuka engine pada folder data yang sama, lalu cleanup_orphans
    // di jendela kedua mematikan Apache/MySQL milik jendela pertama. Kunci
    // disimpan di variabel yang hidup sampai run() selesai.
    let (kunci_instance, konflik) =
        match larasan_core::instance::InstanceLock::acquire(layout.lock_file()) {
            Ok(lock) => (Some(lock), None),
            Err(larasan_core::instance::LockError::AlreadyRunning(pid)) => {
                // K-07: yang ditunjuk adalah exe PEMEGANG kunci, bukan exe
                // jendela yang diblokir. Menunjuk exe sendiri membuat dialog
                // menyalahkan berkas pengguna.
                let exe =
                    larasan_core::platform::process_exe(pid).map(|path| path.display().to_string());
                (
                    None,
                    Some(state::Konflik {
                        pid,
                        exe,
                        data: Some(layout.data().display().to_string()),
                        alasan: "larasan".to_string(),
                        kunci: Some(layout.lock_file().display().to_string()),
                    }),
                )
            }
            // K-02: berkas kunci dipegang program lain. Bukan "Larasan sudah
            // berjalan", jadi jendela terblokir menampilkan sebab yang benar
            // dan menawarkan jalan keluar.
            Err(larasan_core::instance::LockError::DitahanProgramLain { path, pid }) => (
                None,
                Some(state::Konflik {
                    pid: pid.unwrap_or(0),
                    exe: pid
                        .and_then(larasan_core::platform::process_exe)
                        .map(|path| path.display().to_string()),
                    data: Some(layout.data().display().to_string()),
                    alasan: "program_lain".to_string(),
                    kunci: Some(path.display().to_string()),
                }),
            ),
            Err(err) => return Err(err.to_string()),
        };
    // Kunci dipegang sampai proses selesai, bukan dilepas di sini.
    let _kunci_instance = kunci_instance;

    // Sisa folder unduhan pembaruan di %TEMP%\larasan-<versi>-updater-<acak>:
    // proses keluar sebelum folder itu dihapus, dan plugin updater sengaja
    // tidak menghapusnya. Hanya pola nama itu yang disentuh.
    // K-06: instance yang terblokir tidak boleh membersihkan apa pun. Dulu
    // pembersihan ini jalan tanpa peduli hasil kunci, jadi jendela kedua yang
    // dibuka saat jendela pertama sedang mengunduh paket pembaruan menghapus
    // folder paket milik jendela pertama.
    let sisa_updater = if konflik.is_some() {
        Vec::new()
    } else {
        larasan_core::cleanup::bersihkan_updater(&std::env::temp_dir())
    };
    if !sisa_updater.is_empty() {
        larasan_core::cleanup::catat(
            &layout,
            &format!(
                "removed {} leftover update folder(s) from the temp folder",
                sisa_updater.len()
            ),
        );
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(match &konflik {
            Some(info) => AppState::blocked(info.clone()),
            None => AppState::open(),
        })
        .manage(update::UpdateState::default())
        .manage(setup::SetupState::default())
        .setup(|app| {
            let start = MenuItem::with_id(app, "start_all", "Start All", true, None::<&str>)?;
            let stop = MenuItem::with_id(app, "stop_all", "Stop All", true, None::<&str>)?;
            let show = MenuItem::with_id(app, "show", "Buka Larasan", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Keluar", true, None::<&str>)?;
            let separator_one = PredefinedMenuItem::separator(app)?;
            let separator_two = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(
                app,
                &[&start, &stop, &separator_one, &show, &separator_two, &quit],
            )?;

            let mut tray = TrayIconBuilder::with_id("larasan")
                .menu(&menu)
                .show_menu_on_left_click(true)
                .tooltip("Larasan");

            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }

            tray.on_menu_event(|app_handle, event| match event.id.as_ref() {
                "start_all" => {
                    let state = app_handle.state::<AppState>();
                    let _ = state.with(|core| {
                        Ok(core.start_all(&larasan_core::download::CurlFetcher::system()))
                    });
                }
                "stop_all" => {
                    let state = app_handle.state::<AppState>();
                    let _ = state.with(|core| Ok(core.stop_all()));
                }
                "show" => {
                    if let Some(window) = app_handle.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "quit" => {
                    app_handle.state::<AppState>().stop_all_quietly();
                    app_handle.exit(0);
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let app_handle = tray.app_handle();
                    if let Some(window) = app_handle.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            })
            .build(app)?;

            // Ukuran jendela dan skala tampilan dipulihkan dari state, lalu
            // dijepit ke area kerja layar: ukuran tersimpan yang lebih besar
            // dari layar (mis. dari monitor eksternal) membuat judul dan tepi
            // jendela berada di luar layar dan tidak bisa dijangkau.
            if let Some(window) = app.get_webview_window("main") {
                jepit_ukuran_jendela(&window);
                let skala = app
                    .state::<AppState>()
                    .with(|core| Ok(core.state().settings.ui_zoom))
                    .unwrap_or(1.0);
                let _ = window.set_zoom(skala);
            }

            // Pemeriksaan pembaruan berjalan di latar belakang setelah jendela
            // siap, jadi jaringan tidak pernah menahan startup.
            update::spawn_background(app.handle().clone());

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Menutup jendela hanya menyembunyikan ke tray; service tetap
                // running sampai pengguna memilih Keluar.
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::start_with_defaults,
            commands::can_start_with_defaults,
            commands::service_status,
            commands::start_all,
            commands::stop_all,
            commands::start_service,
            commands::stop_service,
            commands::restart_service,
            commands::choose_free_ports,
            commands::sync_sites,
            commands::set_site_paused,
            commands::set_web_server,
            commands::sites,
            commands::components,
            commands::catalog_templates,
            commands::install_component,
            commands::repair_component,
            commands::runtime_versions,
            commands::backup_otomatis,
            commands::ngrok_situs,
            commands::ngrok_start_situs,
            commands::phpmyadmin_versions,
            commands::composer_versions,
            commands::composer_terpasang,
            commands::switch_version,
            commands::profiles,
            commands::save_profile,
            commands::delete_profile,
            commands::start_profile,
            commands::stop_profile,
            commands::tail_log,
            commands::read_php_ini,
            commands::set_php_directive,
            commands::php_extensions,
            commands::set_php_extension,
            commands::quick_app,
            commands::make_cert,
            commands::backup_now,
            commands::list_backups,
            commands::restore_database,
            commands::manifest_cadangan,
            commands::restore_database_paksa,
            commands::ngrok_set_token,
            commands::ngrok_start,
            commands::ngrok_stop,
            commands::ngrok_url,
            commands::ngrok_has_token,
            commands::port_report,
            commands::hosts_preview,
            commands::create_postgres_database,
            commands::save_settings,
            commands::clean_postgres_remnants,
            commands::autostart,
            commands::set_autostart,
            commands::open_sqlsan,
            commands::tulis_hosts_ulang,
            commands::bersihkan_hanya_baca_hosts,
            commands::ukuran_data_lama,
            commands::pilih_folder_data,
            commands::pilih_folder_proyek,
            commands::setujui_onedrive,
            commands::pakai_folder_lama,
            commands::instance_conflict,
            commands::hapus_kunci_instance,
            commands::periksa_kunci_instance,
            commands::close_window,
            commands::migrasi_ulang,
            commands::setujui_pengaturan_bawaan,
            commands::set_site_document_root,
            commands::php_extension_status,
            commands::set_site_php,
            commands::open_phpmyadmin,
            commands::composer_run,
            commands::list_site_services,
            commands::start_site_service,
            commands::stop_site_service,
            commands::list_site_files,
            commands::read_site_notes,
            commands::write_site_notes,
            commands::cek_linux,
            commands::paket_hosting,
            commands::window_action,
            commands::window_state,
            commands::open_url,
            commands::open_path,
            update::check_update,
            update::update_status,
            update::download_update,
            update::set_unsaved_input,
            update::restart_app,
            commands::set_ui_zoom,
            setup::setup_plan,
            setup::setup_start,
            setup::setup_progress,
            setup::setup_use_system_php
        ])
        .build(tauri::generate_context!())
        .map_err(|e| format!("could not build the application: {e}"))?;

    app.run(|app_handle, event| match event {
        tauri::RunEvent::ExitRequested { .. } => {
            app_handle.state::<AppState>().stop_all_quietly();
        }
        tauri::RunEvent::Exit => {
            // Kesempatan terakhir memasang pembaruan: MSI memang menunggu
            // aplikasi ditutup (izin Windows), dan NSIS yang tertahan pekerjaan
            // sampai penutupan dipasang di sini juga. Service sudah dihentikan
            // di `ExitRequested` di atas.
            update::install_on_exit(app_handle);
        }
        _ => {}
    });

    Ok(())
}

/// Mengecilkan jendela kalau ukurannya melebihi area kerja monitor yang sekarang.
///
/// Ukuran jendela yang tersimpan bisa berasal dari layar yang lebih besar, dan
/// jendela yang lebih besar dari layar kehilangan judul serta tepinya: pengguna
/// tidak bisa lagi menggeser atau memperkecilnya. Area kerja dipakai (bukan
/// ukuran monitor) supaya taskbar tidak tertutup.
fn jepit_ukuran_jendela(window: &tauri::WebviewWindow) {
    // Jendela yang maximize atau minimize tidak boleh diubah ukurannya:
    // set_size/set_position pada keadaan itu meninggalkan jendela di keadaan
    // yang tidak sinkron, dan gejalanya tombol minimize sesudah maximize
    // berhenti bekerja.
    if window.is_maximized().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let area = monitor.work_area();
    let lebar_maks = area.size.width as f64;
    let tinggi_maks = area.size.height as f64;
    let Ok(ukuran) = window.outer_size() else {
        return;
    };
    let lebar = (ukuran.width as f64).min(lebar_maks);
    let tinggi = (ukuran.height as f64).min(tinggi_maks);
    if lebar < ukuran.width as f64 || tinggi < ukuran.height as f64 {
        let _ = window.set_size(tauri::LogicalSize::new(lebar, tinggi));
    }
    // Posisi juga dijepit: jendela yang dibuka di luar area kerja tidak bisa
    // digeser karena judulnya tidak terlihat.
    if let Ok(posisi) = window.outer_position() {
        let kiri_maks = area.position.x as f64 + lebar_maks - lebar;
        let atas_maks = area.position.y as f64 + tinggi_maks - tinggi;
        let x = (posisi.x as f64).clamp(
            area.position.x as f64,
            kiri_maks.max(area.position.x as f64),
        );
        let y = (posisi.y as f64).clamp(
            area.position.y as f64,
            atas_maks.max(area.position.y as f64),
        );
        if x != posisi.x as f64 || y != posisi.y as f64 {
            let _ = window.set_position(tauri::LogicalPosition::new(x, y));
        }
    }
}
