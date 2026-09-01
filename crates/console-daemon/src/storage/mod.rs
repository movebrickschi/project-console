//! SQLite storage, migrations, and repositories.

mod error;
mod migrations;
mod repositories;
mod worker;

pub use error::{StorageError, StorageResult};
pub use repositories::{
    CommandDeleteOutcome, CommandRepository, HostRepository, KnownHostKey, ProjectRepository,
    Repositories, RunRepository, SettingsRepository, SshKnownHostRepository,
    TerminalHistoryRepository,
};
pub use worker::Storage;

#[cfg(test)]
mod tests;
