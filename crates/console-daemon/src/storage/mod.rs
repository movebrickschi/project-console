//! SQLite storage, migrations, and repositories.

mod error;
mod migrations;
mod repositories;
mod worker;

pub use error::{StorageError, StorageResult};
pub use migrations::LATEST_SCHEMA_VERSION;
pub use repositories::{
    CommandDeleteOutcome, CommandRepository, ProjectRepository, Repositories, RunRepository,
    SettingsRepository,
};
pub use worker::Storage;

#[cfg(test)]
mod tests;
