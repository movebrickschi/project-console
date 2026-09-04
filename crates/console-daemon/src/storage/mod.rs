//! SQLite storage, migrations, and repositories.

mod error;
mod migrations;
mod repositories;
mod worker;

pub use error::{StorageError, StorageResult};
pub use repositories::{
    CommandDeleteOutcome, CommandRepository, HostRepository, KnownHostKey, NotifyChannelRepository,
    ProcessWatchRepository, ProjectRepository, Repositories, RunRepository, SettingsRepository,
    SshKnownHostRepository, TerminalHistoryRepository,
};
pub(crate) use repositories::{new_channel_id, new_watch_id};
pub use worker::Storage;

#[cfg(test)]
mod tests;
