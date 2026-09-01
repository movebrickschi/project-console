//! Host secrets (passwords and key passphrases) in the OS credential store.
//!
//! Secrets never touch SQLite or the wire protocol after they are stored; the
//! `hosts` table only records that one exists. Keyring calls can block on OS
//! services, so every operation runs on the blocking pool.

use console_proto::HostId;
use keyring::Entry;
use thiserror::Error;

/// Credential store service name shared by every host entry.
const SERVICE: &str = "project-console-ssh";

/// Errors surfaced by the OS credential store.
#[derive(Debug, Error)]
pub(crate) enum SecretError {
    #[error("credential store operation failed: {0}")]
    Keyring(String),
    #[error("credential store task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
}

/// Stores one secret per host under a stable service name.
#[derive(Clone, Default)]
pub(crate) struct HostSecretStore;

impl HostSecretStore {
    pub(crate) fn new() -> Self {
        Self
    }

    fn entry(host_id: &HostId) -> Result<Entry, SecretError> {
        Entry::new(SERVICE, host_id.as_str())
            .map_err(|error| SecretError::Keyring(error.to_string()))
    }

    /// Stores or replaces the secret for a host.
    pub(crate) async fn set(&self, host_id: &HostId, secret: String) -> Result<(), SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || {
            Self::entry(&host_id)?
                .set_password(&secret)
                .map_err(|error| SecretError::Keyring(error.to_string()))
        })
        .await?
    }

    /// Returns the stored secret, or `None` when nothing is recorded.
    pub(crate) async fn get(&self, host_id: &HostId) -> Result<Option<String>, SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || match Self::entry(&host_id)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(SecretError::Keyring(error.to_string())),
        })
        .await?
    }

    /// Removes the stored secret; missing entries are not an error.
    pub(crate) async fn delete(&self, host_id: &HostId) -> Result<(), SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || match Self::entry(&host_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(SecretError::Keyring(error.to_string())),
        })
        .await?
    }
}
