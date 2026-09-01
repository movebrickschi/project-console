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

use std::{
    fs::{self, OpenOptions},
    path::Path,
    sync::Mutex,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::AppPaths;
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

const TERMINAL_BACKGROUND_LIMIT_BYTES: u64 = 8 * 1024 * 1024;

/// Reads a local image as a data URL so the terminal can use it as a backdrop
/// without granting the WebView filesystem access.
#[tauri::command]
fn read_local_image(path: String) -> Result<String, String> {
    let path = Path::new(&path);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return Err("只支持 png、jpeg、webp、gif 图片".to_owned()),
    };
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("所选路径不是文件".to_owned());
    }
    if metadata.len() > TERMINAL_BACKGROUND_LIMIT_BYTES {
        return Err("图片超过 8 MiB".to_owned());
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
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
        // OS toasts so a run that succeeds while the window is in the tray
        // still shows up at the bottom-right of the desktop.
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            daemon::daemon_status,
            daemon::daemon_reconnect,
            daemon::daemon_call,
            locate::open_project_directory,
            set_launch_at_login,
            launch_at_login_enabled,
            read_local_image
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
        .unwrap_or_else(|_| EnvFilter::new("info,project_console_lib=debug,console_client=debug"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_ansi(false);

    // Release builds are a Windows GUI subsystem binary: stdout goes nowhere.
    // Mirror tracing into the data directory so a stuck handshake is diagnosable.
    if let Ok(paths) = AppPaths::discover() {
        let _ = fs::create_dir_all(paths.log_directory());
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(paths.log_directory().join("gui.log"))
        {
            let _ = subscriber.with_writer(Mutex::new(file)).try_init();
            return;
        }
    }

    let _ = subscriber.try_init();
}
