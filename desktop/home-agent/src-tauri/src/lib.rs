mod manager;
mod network;
mod store;
mod sysproxy;

use manager::{ConfigView, HomeAgentManager, StatusSnapshot};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, RunEvent, State, WindowEvent};

struct AppState(Arc<HomeAgentManager>);

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> StatusSnapshot {
    state.0.status()
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> ConfigView {
    state.0.config_view()
}

#[tauri::command]
fn save_config(
    state: State<'_, AppState>,
    config: store::Config,
    new_secret: Option<String>,
) -> Result<bool, String> {
    state.0.save_config(config, new_secret)
}

#[tauri::command]
fn start_gateway(state: State<'_, AppState>) -> Result<(), String> {
    state.0.start()
}

#[tauri::command]
fn stop_gateway(state: State<'_, AppState>) -> Result<(), String> {
    state.0.stop()
}

#[tauri::command]
fn recover_dns(state: State<'_, AppState>) -> Result<String, String> {
    state.0.recover_dns()
}

#[tauri::command]
fn get_logs(state: State<'_, AppState>) -> Vec<String> {
    state.0.logs()
}

#[tauri::command]
fn clear_logs(state: State<'_, AppState>) {
    state.0.clear_logs()
}

fn resolve_resources_dir(app: &tauri::App) -> PathBuf {
    let base = app.path().resource_dir().unwrap_or_else(|_| PathBuf::from("."));
    let nested = base.join("resources");
    if nested.join("easytier").is_dir() || nested.join("scripts").is_dir() {
        return nested;
    }
    base
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("home-agent"));
            let resources_dir = resolve_resources_dir(app);
            let mgr = Arc::new(HomeAgentManager::new(config_dir, resources_dir));
            app.manage(AppState(Arc::clone(&mgr)));

            let show_i = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let toggle_i =
                MenuItem::with_id(app, "toggle", "启动 / 停止回家网关", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出（自动恢复 DNS）", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &toggle_i, &quit_i])?;

            let mgr_tray = Arc::clone(&mgr);
            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("Home Agent — EasyTier 回家透明网关")
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "toggle" => {
                        let st = mgr_tray.status();
                        let mgr_c = Arc::clone(&mgr_tray);
                        std::thread::spawn(move || {
                            if st.running {
                                let _ = mgr_c.stop();
                            } else {
                                let _ = mgr_c.start();
                            }
                        });
                    }
                    "quit" => {
                        let _ = mgr_tray.stop();
                        app.exit(0);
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
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Hide to tray instead of quitting so TUN session keeps running seamlessly.
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_config,
            save_config,
            start_gateway,
            stop_gateway,
            recover_dns,
            get_logs,
            clear_logs,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Home Agent application");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = app_handle.try_state::<AppState>() {
                let _ = state.0.stop();
            }
        }
    });
}
