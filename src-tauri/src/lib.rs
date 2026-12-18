//! Lapisan Tauri: jendela, tray, dan jembatan ke `larasan-core`.

mod commands;
mod setup;
mod state;
mod update;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

use state::AppState;

pub fn run() -> Result<(), String> {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(AppState::open())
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
                    let _ = state.with(|core| Ok(core.start_all()));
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
            commands::service_status,
            commands::start_all,
            commands::stop_all,
            commands::start_service,
            commands::stop_service,
            commands::restart_service,
            commands::sync_sites,
            commands::set_site_paused,
            commands::set_web_server,
            commands::sites,
            commands::components,
            commands::catalog_templates,
            commands::install_component,
            commands::switch_version,
            commands::profiles,
            commands::start_profile,
            commands::tail_log,
            commands::read_php_ini,
            commands::set_php_directive,
            commands::php_extensions,
            commands::set_php_extension,
            commands::quick_app,
            commands::make_cert,
            commands::backup_now,
            commands::ngrok_set_token,
            commands::ngrok_start,
            commands::ngrok_stop,
            commands::ngrok_url,
            commands::port_report,
            commands::hosts_preview,
            commands::save_settings,
            commands::window_action,
            commands::open_url,
            commands::open_path,
            update::check_update,
            update::install_update,
            update::update_progress,
            update::restart_app,
            setup::setup_plan,
            setup::setup_start,
            setup::setup_progress,
            setup::setup_use_system_php
        ])
        .build(tauri::generate_context!())
        .map_err(|e| format!("could not build the application: {e}"))?;

    app.run(|app_handle, event| {
        if let tauri::RunEvent::ExitRequested { .. } = event {
            app_handle.state::<AppState>().stop_all_quietly();
        }
    });

    Ok(())
}
