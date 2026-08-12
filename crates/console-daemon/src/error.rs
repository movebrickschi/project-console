//! Daemon error types.

use std::{io, path::PathBuf};

use thiserror::Error;

/// Result type used throughout the daemon.
pub type DaemonResult<T> = Result<T, DaemonError>;

/// Errors that can prevent the daemon from serving requests.
#[derive(Debug, Error)]
pub enum DaemonError {
    #[error("another daemon instance already owns {0}")]
    AlreadyRunning(PathBuf),
    #[error("application path discovery failed: {0}")]
    AppPaths(#[from] console_proto::AppPathsError),
    #[error("I/O operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("timestamp formatting failed: {0}")]
    TimeFormat(#[from] time::error::Format),
    #[error("secure random generation failed: {0}")]
    Random(#[from] getrandom::Error),
    #[error("storage initialization failed: {0}")]
    Storage(#[from] crate::storage::StorageError),
    #[error("process manager initialization failed: {0}")]
    ProcessInitialization(String),
    #[error("IPC frame exceeds the {0}-byte limit")]
    FrameTooLarge(usize),
    #[error("IPC stream ended in the middle of a frame")]
    UnterminatedFrame,
    #[error("daemon task failed: {0}")]
    TaskJoin(#[from] tokio::task::JoinError),
}
