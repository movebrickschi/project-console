//! Interactive SSH and SFTP sessions owned by the daemon.

mod archive;
mod collector;
mod connect;
mod elevate;
mod exec;
mod input;
mod manager;
mod monitor;
mod process_inspect;
mod process_kind;
mod process_watch;
mod scrollback;
mod secret;
mod sftp;

use console_proto::{HostId, SshSessionId};
use thiserror::Error;

pub(crate) use manager::SshSessionManager;
pub(crate) use secret::{HostSecretStore, SecretError, SecretKind};
pub(crate) use sftp::{SftpError, SftpSessionManager};

pub(crate) type SshResult<T> = Result<T, SshError>;

/// Errors reported synchronously by SSH RPC handlers. Failures that happen
/// after a session is established surface through `ssh.session_changed`
/// events instead.
#[derive(Debug, Error)]
pub(crate) enum SshError {
    #[error("host was not found")]
    HostNotFound(HostId),
    #[error("SSH session was not found")]
    SessionNotFound(SshSessionId),
    #[error("SSH session is no longer active")]
    SessionNotActive(SshSessionId),
    #[error("no password is stored for this host")]
    MissingSecret,
    #[error("private key is unusable: {0}")]
    InvalidKey(String),
    #[error("SSH authentication failed")]
    AuthenticationFailed,
    #[error("SSH connection failed: {0}")]
    Connect(String),
    #[error("session input queue is full")]
    Busy,
    #[error("remote command failed: {0}")]
    Remote(String),
    #[error("{0}")]
    Validation(String),
    #[error(transparent)]
    Storage(#[from] crate::storage::StorageError),
    #[error("credential store failure: {0}")]
    Secret(#[from] SecretError),
}
