//! Local interactive shell (PTY) sessions owned by the daemon.

mod manager;
mod scrollback;

use console_proto::ShellSessionId;
use thiserror::Error;

pub(crate) use manager::ShellSessionManager;

pub(crate) type ShellResult<T> = Result<T, ShellError>;

#[derive(Debug, Error)]
pub(crate) enum ShellError {
    #[error("shell session was not found")]
    SessionNotFound(ShellSessionId),
    #[error("shell session is no longer active")]
    SessionNotActive(ShellSessionId),
    #[error("working directory is not usable: {0}")]
    InvalidCwd(String),
    #[error("failed to spawn the local shell: {0}")]
    Spawn(String),
    #[error("session input queue is full")]
    Busy,
}
