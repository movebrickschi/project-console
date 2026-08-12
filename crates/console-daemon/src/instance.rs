//! Per-user daemon single-instance lock.

use std::{
    fs::{File, OpenOptions},
    io,
};

use fs2::FileExt;

use crate::{AppPaths, DaemonError, DaemonResult};

/// Holds the exclusive daemon lock until dropped.
pub(crate) struct InstanceGuard {
    _file: File,
}

impl InstanceGuard {
    pub(crate) fn acquire(paths: &AppPaths) -> DaemonResult<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(paths.lock_file())?;

        match file.try_lock_exclusive() {
            Ok(()) => Ok(Self { _file: file }),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.raw_os_error() == Some(33) =>
            {
                // Windows reports ERROR_LOCK_VIOLATION as `Uncategorized`.
                Err(DaemonError::AlreadyRunning(paths.lock_file().to_path_buf()))
            }
            Err(error) => Err(error.into()),
        }
    }
}
