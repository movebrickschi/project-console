//! System tray icon and its menu.
//!
//! Managed services outlive the window, so without a tray the only evidence
//! that anything is still running is the process list. The icon keeps the
//! console reachable after the window is closed, and its menu is the only
//! place that can stop the daemon once no WebView is left to ask.

use tauri::{
    AppHandle, Manager as _, Runtime,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tracing::{error, warn};

use crate::daemon;

/// Identifies the single tray icon; also the flag for "closing hides".
pub const TRAY_ID: &str = "main";

const SHOW_ITEM: &str = "show";
const QUIT_ITEM: &str = "quit";
const SHUTDOWN_ITEM: &str = "shutdown";
const MAIN_WINDOW: &str = "main";

/// Installs the tray icon. Failing to do so is not fatal: the window simply
/// keeps the classic close-to-exit behaviour.
pub fn initialize<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, SHOW_ITEM, "显示主窗口", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT_ITEM, "退出（服务继续运行）", true, None::<&str>)?;
    let shutdown = MenuItem::with_id(app, SHUTDOWN_ITEM, "退出并停止所有服务", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &show,
            &PredefinedMenuItem::separator(app)?,
            &quit,
            &shutdown,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("项目控制台")
        // Left click reopens the window; the menu stays on the right button so
        // reopening never costs two clicks.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            SHOW_ITEM => reveal(app),
            QUIT_ITEM => app.exit(0),
            SHUTDOWN_ITEM => shutdown_then_exit(app.clone()),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Brings the main window back from the tray.
pub fn reveal<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        warn!("the main window is gone; nothing to reveal");
        return;
    };
    if let Err(error) = window.show().and_then(|()| window.unminimize()) {
        warn!(%error, "failed to restore the main window");
    }
    if let Err(error) = window.set_focus() {
        warn!(%error, "failed to focus the main window");
    }
}

/// Stops every managed process, then quits. The exit is not conditional on the
/// request succeeding: the user asked to leave, and a daemon that cannot be
/// reached has nothing left to stop on its side.
fn shutdown_then_exit<R: Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = daemon::request_shutdown(&app).await {
            error!(?error, "failed to stop the daemon before exiting");
        }
        app.exit(0);
    });
}
