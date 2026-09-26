//! Tauri host for the Project Console desktop interface.
//!
//! The host owns exactly one authenticated daemon connection and exposes it to
//! the WebView through three narrow commands. Closing the window tears down the
//! GUI only; the daemon and every managed process keep running.

#![forbid(unsafe_code)]

mod autostart;
mod daemon;
mod local_file;
mod path_allowlist;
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

/// The MIME type `bytes` actually are, or `None` when they are not an image.
///
/// The extension only says what the file is called. Trusting it would put an
/// arbitrary file's contents into a data URL under an image MIME type, so the
/// header has to agree before anything is handed to the WebView.
fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes[8..12] == *b"WEBP" {
        return Some("image/webp");
    }
    None
}

/// Reads a local image as a data URL so the terminal can use it as a backdrop
/// without granting the WebView filesystem access.
#[tauri::command]
fn read_local_image(path: String) -> Result<String, String> {
    let path = path_allowlist::require_allowed(Path::new(&path))?;
    let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("所选路径不是文件".to_owned());
    }
    if metadata.len() > TERMINAL_BACKGROUND_LIMIT_BYTES {
        return Err("图片超过 8 MiB".to_owned());
    }
    let bytes = fs::read(&path).map_err(|error| error.to_string())?;
    let mime = sniff_image_mime(&bytes).ok_or("只支持 png、jpeg、webp、gif 图片")?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// Runs the desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    initialize_tracing();

    tauri::Builder::default()
        // A second launch must not bring up a second daemon client and a second
        // tray icon; it hands the window back instead. Registered first so it
        // runs before anything else touches the daemon.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::reveal(app);
        }))
        // Dialogs only; no general filesystem plugin. ZMODEM uses dedicated
        // commands that read/write the path the operator just picked.
        .plugin(tauri_plugin_dialog::init())
        // Terminal paste. WebView2 never grants the WebView's own
        // `navigator.clipboard.readText`, so the read happens here instead.
        // Only reading is granted; copying still goes through the WebView.
        .plugin(tauri_plugin_clipboard_manager::init())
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
            read_local_image,
            local_file::pick_local_files,
            local_file::pick_local_directory,
            local_file::pick_save_file,
            local_file::pick_local_program,
            local_file::pick_local_image,
            local_file::stat_local_file,
            local_file::read_local_file_chunk,
            local_file::create_local_file,
            local_file::append_local_file,
            local_file::join_save_path,
            local_file::prepare_open_cache_path,
            local_file::open_local_path,
            local_file::remove_local_file,
            local_file::filter_known_program_ids
        ])
        .setup(|app| {
            // Drop leftover open-with cache folders from earlier sessions.
            local_file::cleanup_open_cache();
            if let Err(error) = daemon::initialize(app.handle()) {
                // The window still opens so the GUI can show the failure.
                error!(%error, "failed to initialize the daemon client");
            }
            let tray = match tray::initialize(app.handle()) {
                Ok(()) => true,
                Err(error) => {
                    warn!(%error, "the tray icon is unavailable; closing the window will exit");
                    false
                }
            };
            // The window is configured invisible so a login start never flashes
            // one up. Without a tray there would be no way to summon it back,
            // so in that case it opens regardless of how the app was started.
            if !autostart::started_hidden() || !tray {
                tray::reveal(app.handle());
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
        let log = paths.log_directory().join("gui.log");
        rotate_if_oversized(&log);
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&log) {
            let _ = subscriber.with_writer(Mutex::new(file)).try_init();
            return;
        }
    }

    let _ = subscriber.try_init();
}

/// Bytes of GUI log kept before the file is rolled over to `gui.log.1`.
const GUI_LOG_LIMIT_BYTES: u64 = 4 * 1024 * 1024;

/// Rolls the log over at startup when it has grown past the limit.
///
/// The file is only ever appended to, so across months of daily launches it
/// would otherwise grow without bound. One previous generation is kept, which
/// is enough to cover the run before the one being diagnosed.
fn rotate_if_oversized(log: &Path) {
    let Ok(metadata) = fs::metadata(log) else {
        return;
    };
    if metadata.len() <= GUI_LOG_LIMIT_BYTES {
        return;
    }
    let previous = log.with_extension("log.1");
    if let Err(error) = fs::rename(log, &previous) {
        // A rename can lose to another instance starting at the same moment;
        // the log is a diagnostic aid, so carry on appending either way.
        warn!(%error, "failed to rotate the GUI log");
    }
}
