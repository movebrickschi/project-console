//! Atomic daemon runtime discovery file publication.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use console_proto::RuntimeInfo;

use crate::{AppPaths, DaemonResult};

/// Removes the published record on shutdown only when it still belongs to this daemon.
pub(crate) struct RuntimeFileGuard {
    path: PathBuf,
    token: String,
}

impl RuntimeFileGuard {
    pub(crate) fn publish(paths: &AppPaths, runtime: &RuntimeInfo) -> DaemonResult<Self> {
        let path = paths.runtime_file();
        let temporary_path = path.with_file_name(format!("runtime.{}.tmp", runtime.pid));
        let bytes = serde_json::to_vec_pretty(runtime)?;

        let mut temporary = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temporary_path)?;
        temporary.write_all(&bytes)?;
        temporary.write_all(b"\n")?;
        temporary.sync_all()?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary_path, fs::Permissions::from_mode(0o600))?;
        }

        // rename replaces an existing record on every platform (MoveFileEx with
        // REPLACE_EXISTING on Windows). Removing it first left a window in which
        // a connecting GUI found no runtime file and reported the daemon missing.
        fs::rename(&temporary_path, path)?;

        Ok(Self {
            path: path.to_path_buf(),
            token: runtime.token.clone(),
        })
    }
}

impl Drop for RuntimeFileGuard {
    fn drop(&mut self) {
        let belongs_to_this_daemon =
            read_runtime_info(&self.path).is_ok_and(|runtime| runtime.token == self.token);
        if belongs_to_this_daemon {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Reads a native daemon discovery record.
pub fn read_runtime_info(path: impl AsRef<Path>) -> DaemonResult<RuntimeInfo> {
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}
