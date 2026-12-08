//! Operating-system-specific application data and runtime paths.
//!
//! Both the daemon and native clients resolve locations through this type so
//! discovery can never drift between the two processes.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use thiserror::Error;

#[cfg(windows)]
const DATA_DIRECTORY_NAME: &str = "ProjectConsole";

/// Errors raised while discovering or preparing application directories.
#[derive(Debug, Error)]
pub enum AppPathsError {
    #[error("required environment variable is unavailable: {0}")]
    MissingEnvironment(&'static str),
    #[error("I/O operation failed: {0}")]
    Io(#[from] io::Error),
}

/// All persistent and ephemeral filesystem locations used by one daemon.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppPaths {
    data_directory: PathBuf,
    runtime_directory: PathBuf,
    log_directory: PathBuf,
    database_file: PathBuf,
    runtime_file: PathBuf,
    lock_file: PathBuf,
}

impl AppPaths {
    /// Discovers paths for the current OS user.
    pub fn discover() -> Result<Self, AppPathsError> {
        if let Some(override_directory) = env::var_os("PROJECT_CONSOLE_DATA_DIR") {
            return Ok(Self::from_root(override_directory));
        }

        #[cfg(windows)]
        {
            let root = env::var_os("LOCALAPPDATA")
                .ok_or(AppPathsError::MissingEnvironment("LOCALAPPDATA"))?;
            Ok(Self::from_root(
                PathBuf::from(root).join(DATA_DIRECTORY_NAME),
            ))
        }

        #[cfg(unix)]
        {
            let data_root = if let Some(xdg_data_home) = env::var_os("XDG_DATA_HOME") {
                PathBuf::from(xdg_data_home)
            } else {
                let home = env::var_os("HOME").ok_or(AppPathsError::MissingEnvironment("HOME"))?;
                PathBuf::from(home).join(".local").join("share")
            };
            let data_directory = data_root.join("project-console");
            let runtime_directory = env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .map(|directory| directory.join("project-console"))
                .unwrap_or_else(|| data_directory.join("runtime"));
            Ok(Self::new(data_directory, runtime_directory))
        }

        #[cfg(not(any(windows, unix)))]
        compile_error!("project-console supports only Windows and Unix targets");
    }

    /// Creates an isolated path set rooted below `root`, primarily for tests and portable runs.
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let data_directory = root.into();
        let runtime_directory = data_directory.join("runtime");
        Self::new(data_directory, runtime_directory)
    }

    fn new(data_directory: PathBuf, runtime_directory: PathBuf) -> Self {
        let log_directory = data_directory.join("logs");
        let database_file = data_directory.join("project-console.db");
        let runtime_file = runtime_directory.join("runtime.json");
        let lock_file = data_directory.join("daemon.lock");
        Self {
            data_directory,
            runtime_directory,
            log_directory,
            database_file,
            runtime_file,
            lock_file,
        }
    }

    /// Creates required directories and applies owner-only permissions where supported.
    pub fn prepare(&self) -> Result<(), AppPathsError> {
        fs::create_dir_all(&self.data_directory)?;
        fs::create_dir_all(&self.runtime_directory)?;
        fs::create_dir_all(&self.log_directory)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.runtime_directory, fs::Permissions::from_mode(0o700))?;
        }

        Ok(())
    }

    pub fn data_directory(&self) -> &Path {
        &self.data_directory
    }

    pub fn runtime_directory(&self) -> &Path {
        &self.runtime_directory
    }

    pub fn log_directory(&self) -> &Path {
        &self.log_directory
    }

    pub fn database_file(&self) -> &Path {
        &self.database_file
    }

    pub fn runtime_file(&self) -> &Path {
        &self.runtime_file
    }

    pub fn lock_file(&self) -> &Path {
        &self.lock_file
    }
}
