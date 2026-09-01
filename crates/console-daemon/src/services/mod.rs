//! Domain services that enforce business rules above repositories.

use std::sync::Arc;

use tokio::sync::Mutex;

mod commands;
mod detect;
mod hosts;
mod projects;

pub(crate) use commands::{CommandService, CommandServiceError};
pub(crate) use hosts::{HostService, HostServiceError};
pub(crate) use projects::{ProjectService, ProjectServiceError};

pub(crate) type MutationLock = Arc<Mutex<()>>;

pub(crate) fn mutation_lock() -> MutationLock {
    Arc::new(Mutex::new(()))
}
