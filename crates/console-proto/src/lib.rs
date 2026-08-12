//! Versioned wire contract shared by the Project Console GUI and daemon.
//!
//! The crate owns the wire types and the OS path discovery both processes must
//! agree on. It intentionally has no database, Tauri, transport, or
//! process-management dependencies.

#![forbid(unsafe_code)]

mod export;
mod ids;
mod method;
mod model;
mod paths;
mod rpc;

pub use export::{BindingExportError, export_types, verify_types};
pub use ids::*;
pub use method::*;
pub use model::*;
pub use paths::{AppPaths, AppPathsError};
pub use rpc::*;

/// JSON-RPC version emitted and accepted by the protocol.
pub const JSON_RPC_VERSION: &str = "2.0";
/// Project Console wire protocol version.
pub const PROTOCOL_VERSION: u32 = 1;
/// Maximum accepted NDJSON frame size.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Maximum decoded log line size before the daemon splits it.
pub const MAX_LOG_LINE_BYTES: usize = 64 * 1024;
/// Maximum number of log records in one push notification.
pub const MAX_LOG_BATCH_ENTRIES: usize = 256;
/// Notification method used for subscribed domain events.
pub const EVENT_NOTIFICATION_METHOD: &str = "event";
