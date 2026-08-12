//! Handing a registered project directory to the file manager or a terminal.
//!
//! The WebView passes a project id, never a path: the directory is looked up
//! through the daemon, so this cannot be used to open somewhere arbitrary.

use std::{io, path::Path, process::Command};

use serde::Deserialize;
use tauri::{AppHandle, Runtime};

use crate::daemon::{self, CommandError};

/// Where the user asked to open the project.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    FileManager,
    Terminal,
}

#[tauri::command]
pub async fn open_project_location<R: Runtime>(
    app: AppHandle<R>,
    project_id: String,
    target: Target,
) -> Result<(), CommandError> {
    let root = daemon::project_root(&app, &project_id).await?;
    match target {
        Target::FileManager => {
            tauri_plugin_opener::open_path(root.to_string_lossy().into_owned(), None::<&str>)
                .map_err(|error| CommandError::internal(error.to_string()))
        }
        Target::Terminal => {
            open_terminal(&root).map_err(|error| CommandError::internal(error.to_string()))
        }
    }
}

/// Opens Windows Terminal when it is installed, the classic console otherwise.
///
/// `cmd.exe` is spawned with its own console rather than through `start`, which
/// would flash an extra window on the way and need the path quoted twice.
#[cfg(windows)]
fn open_terminal(root: &Path) -> io::Result<()> {
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    use std::os::windows::process::CommandExt as _;

    if Command::new("wt.exe").arg("-d").arg(root).spawn().is_ok() {
        return Ok(());
    }
    Command::new("cmd.exe")
        .current_dir(root)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
}

#[cfg(target_os = "macos")]
fn open_terminal(root: &Path) -> io::Result<()> {
    Command::new("open")
        .arg("-a")
        .arg("Terminal")
        .arg(root)
        .spawn()
        .map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_terminal(root: &Path) -> io::Result<()> {
    for program in ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"] {
        if Command::new(program).current_dir(root).spawn().is_ok() {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no supported terminal emulator was found",
    ))
}
