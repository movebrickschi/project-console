//! Persistent Project Console daemon.
//!
//! The daemon is the sole owner of application storage and managed process lifetimes.

#![forbid(unsafe_code)]

mod clock;
mod diagnostics;
mod error;
mod events;
mod framing;
mod instance;
mod logs;
mod process;
mod rpc;
mod runtime_file;
mod server;
mod services;
mod session;
mod storage;
mod transport;

pub use console_proto::AppPaths;
pub use diagnostics::{
    DIAGNOSTICS_LOG_FILE, DiagnosticsLog, SESSION_RECORD_FILE, initialize_tracing,
    install_panic_hook, open_diagnostics_log,
};
pub use error::{DaemonError, DaemonResult};
pub use runtime_file::read_runtime_info;
pub use server::{DaemonShutdown, RunningDaemon};
pub use storage::{
    CommandDeleteOutcome, CommandRepository, LATEST_SCHEMA_VERSION, ProjectRepository,
    Repositories, RunRepository, SettingsRepository, Storage, StorageError, StorageResult,
};
