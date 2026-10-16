//! Handing a registered project directory to the file manager.
//!
//! The WebView passes a project id, never a path: the directory is looked up
//! through the daemon, so this cannot be used to open somewhere arbitrary.

use tauri::{AppHandle, Runtime};

use crate::daemon::{self, CommandError};

#[tauri::command]
pub async fn open_project_directory<R: Runtime>(
    app: AppHandle<R>,
    project_id: String,
) -> Result<(), CommandError> {
    let root = daemon::project_root(&app, &project_id).await?;
    // The opener launches files, so a root that is no longer a directory (or a
    // project created over a file) must not reach it.
    if !root.is_dir() {
        return Err(CommandError::internal(format!(
            "project root is not a directory: {}",
            root.display()
        )));
    }
    tauri_plugin_opener::open_path(root.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|error| CommandError::internal(error.to_string()))
}
