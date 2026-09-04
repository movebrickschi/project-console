//! Typed repositories over the storage worker.

mod command;
mod history;
mod host;
mod notify_channel;
mod process_watch;
mod project;
mod run;
mod settings;

use serde::{Serialize, de::DeserializeOwned};

use super::{StorageError, StorageResult};

pub use command::{CommandDeleteOutcome, CommandRepository};
pub use history::TerminalHistoryRepository;
pub use host::{HostRepository, KnownHostKey, SshKnownHostRepository};
pub use notify_channel::NotifyChannelRepository;
pub(crate) use notify_channel::new_channel_id;
pub use process_watch::ProcessWatchRepository;
pub(crate) use process_watch::new_watch_id;
pub use project::ProjectRepository;
pub use run::RunRepository;
pub use settings::SettingsRepository;

use super::Storage;

/// Convenience container for every repository sharing one storage worker.
#[derive(Clone)]
pub struct Repositories {
    pub projects: ProjectRepository,
    pub commands: CommandRepository,
    pub runs: RunRepository,
    pub settings: SettingsRepository,
}

impl Repositories {
    /// Builds repositories over the daemon's exclusive database connection.
    pub fn new(storage: Storage) -> Self {
        Self {
            projects: ProjectRepository::new(storage.clone()),
            commands: CommandRepository::new(storage.clone()),
            runs: RunRepository::new(storage.clone()),
            settings: SettingsRepository::new(storage),
        }
    }
}

fn encode_json<T>(entity: &'static str, field: &'static str, value: &T) -> StorageResult<String>
where
    T: Serialize + ?Sized,
{
    serde_json::to_string(value).map_err(|source| StorageError::InvalidJson {
        entity,
        field,
        source,
    })
}

fn decode_json<T>(entity: &'static str, field: &'static str, value: &str) -> StorageResult<T>
where
    T: DeserializeOwned,
{
    serde_json::from_str(value).map_err(|source| StorageError::InvalidJson {
        entity,
        field,
        source,
    })
}
