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
mod local_path;
mod logs;
mod process;
mod rpc;
mod runtime_file;
mod server;
mod services;
mod session;
mod shell;
mod ssh;
mod storage;
mod transport;

pub use console_proto::AppPaths;
pub use diagnostics::{
    DIAGNOSTICS_LOG_FILE, SESSION_RECORD_FILE, initialize_tracing, install_panic_hook,
};
pub use error::{DaemonError, DaemonResult};
pub use server::{DaemonShutdown, RunningDaemon};
pub use storage::{
    CommandDeleteOutcome, CommandRepository, HostRepository, NotifyChannelRepository,
    ProcessWatchRepository, ProjectRepository, Repositories, RunRepository, SettingsRepository,
    SshKnownHostRepository, Storage, StorageError, TerminalHistoryRepository,
};
