//! Storage-specific error types.

use std::io;

use thiserror::Error;

/// Result type returned by storage operations.
pub type StorageResult<T> = Result<T, StorageError>;

/// Errors from connection setup, migrations, repositories, or the worker thread.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite operation failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database filesystem operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("storage worker is no longer available")]
    WorkerStopped,
    #[error("invalid JSON in {entity}.{field}: {source}")]
    InvalidJson {
        entity: &'static str,
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("invalid value in {entity}.{field}: {value}")]
    InvalidEnum {
        entity: &'static str,
        field: &'static str,
        value: String,
    },
    #[error("database schema version {found} is newer than supported version {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("storage invariant failed: {0}")]
    Invariant(String),
}
