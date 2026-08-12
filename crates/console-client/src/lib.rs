//! Native daemon client used by the Project Console GUI process.
//!
//! The crate owns daemon discovery, optional sidecar launch, the authenticated
//! handshake, request correlation, timeouts, reconnect backoff and notification
//! fan-out. It deliberately knows nothing about Tauri or SQLite so it can be
//! integration tested without a WebView.

#![forbid(unsafe_code)]

mod client;
mod framing;
mod launch;
mod transport;

use std::{io, time::Duration};

use console_proto::{AppPathsError, RpcError};
use thiserror::Error;

pub use client::{ClientConfig, DaemonClient};
pub use console_proto::{ConnectionState, ConnectionStatus};

/// Everything that can go wrong while talking to the daemon.
#[derive(Debug, Error)]
pub enum ClientError {
    #[error("the daemon connection is not available")]
    Disconnected,
    #[error("the daemon did not answer within {0:?}")]
    Timeout(Duration),
    #[error("daemon rejected the request: {} ({})", .0.message, .0.code)]
    Rpc(RpcError),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error(
        "incompatible daemon protocol: this build speaks {expected}, the daemon speaks {actual}"
    )]
    IncompatibleProtocol { expected: u32, actual: u32 },
    #[error("daemon discovery failed: {0}")]
    Discovery(String),
    #[error("failed to launch the daemon sidecar: {0}")]
    Launch(String),
    #[error("I/O failure: {0}")]
    Io(#[from] io::Error),
    #[error("JSON failure: {0}")]
    Json(#[from] serde_json::Error),
    #[error("application path discovery failed: {0}")]
    Paths(#[from] AppPathsError),
}

impl ClientError {
    /// Maps the failure onto the stable wire error contract shared with the GUI.
    pub fn to_rpc_error(&self) -> RpcError {
        use console_proto::ErrorCode;

        match self {
            Self::Rpc(error) => error.clone(),
            Self::Disconnected => {
                RpcError::new(ErrorCode::ServerUnavailable, "the daemon is not connected")
            }
            Self::Timeout(_) => RpcError::new(ErrorCode::ServerUnavailable, self.to_string()),
            Self::IncompatibleProtocol { .. } => {
                RpcError::new(ErrorCode::IncompatibleProtocol, self.to_string())
            }
            Self::Discovery(_) | Self::Launch(_) => {
                RpcError::new(ErrorCode::ServerUnavailable, self.to_string())
            }
            Self::Protocol(_) | Self::Io(_) | Self::Json(_) | Self::Paths(_) => {
                RpcError::new(ErrorCode::InternalError, self.to_string())
            }
        }
    }
}
