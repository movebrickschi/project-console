//! Tauri host for the Project Console desktop interface.
//!
//! The host owns exactly one authenticated daemon connection and exposes it to
//! the WebView through three narrow commands. Closing the window tears down the
//! GUI only; the daemon and every managed process keep running.

#![forbid(unsafe_code)]

mod autostart;
mod daemon;
mod locate;
mod tray;

use tauri::{Manager as _, WindowEvent};
use tracing::{error, warn};
use tracing_subscriber::EnvFilter;

/// Adds or removes the login entry for this executable.
///
/// The daemon persists the preference; only the GUI knows where it lives on
/// disk, so registering the OS entry belongs here.
#[tauri::command]
fn set_launch_at_login(enabled: bool) -> Result<(), autostart::AutostartError> {
    autostart::apply(enabled)
}

/// Reports whether the login entry currently points at this executable.
#[tauri::command]
fn launch_at_login_enabled() -> Result<bool, autostart::AutostartError> {
    autostart::is_enabled()
}

/// Runs the desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    initialize_tracing();

    tauri::Builder::default()
        // Only the directory picker is exposed; no filesystem read/write plugin.
        .plugin(tauri_plugin_dialog::init())
        // Hands a managed service's own address to the system browser. The
        // capability restricts it to http/https so no local path can be opened.
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            daemon::daemon_status,
            daemon::daemon_reconnect,
            daemon::daemon_call,
            locate::open_project_directory,
            set_launch_at_login,
            launch_at_login_enabled
        ])
        .setup(|app| {
            if let Err(error) = daemon::initialize(app.handle()) {
                // The window still opens so the GUI can show the failure.
                error!(%error, "failed to initialize the daemon client");
            }
            if let Err(error) = tray::initialize(app.handle()) {
                warn!(%error, "the tray icon is unavailable; closing the window will exit");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides only while the tray can bring the window back;
            // without it the window would vanish with no way to reopen it.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.app_handle().tray_by_id(tray::TRAY_ID).is_some()
            {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    warn!(%error, "failed to hide the main window");
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to run the Project Console desktop application");
}

fn initialize_tracing() {
    let filter = EnvFilter::try_from_env("PROJECT_CONSOLE_LOG")
        .unwrap_or_else(|_| EnvFilter::new("info,project_console_lib=debug"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}
