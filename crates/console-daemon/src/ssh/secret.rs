//! Host secrets (passwords, key passphrases, sudo passwords) in the OS
//! credential store.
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

/// Which of a host's secrets an operation is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SecretKind {
    /// The SSH password or private-key passphrase.
    Login,
    /// The login user's sudo password, for daemon-run scripts.
    Sudo,
}

impl SecretKind {
    /// The credential store account name. Login secrets keep the bare host
    /// id so entries stored before sudo passwords existed are still found.
    fn account(self, host_id: &HostId) -> String {
        match self {
            Self::Login => host_id.as_str().to_owned(),
            Self::Sudo => format!("{}#sudo", host_id.as_str()),
        }
    }
}

/// Stores one secret per host and kind under a stable service name.
#[derive(Clone, Default)]
pub(crate) struct HostSecretStore;

impl HostSecretStore {
    pub(crate) fn new() -> Self {
        Self
    }

    fn entry(host_id: &HostId, kind: SecretKind) -> Result<Entry, SecretError> {
        Entry::new(SERVICE, &kind.account(host_id))
            .map_err(|error| SecretError::Keyring(error.to_string()))
    }

    /// Stores or replaces a secret for a host.
    pub(crate) async fn set(
        &self,
        host_id: &HostId,
        kind: SecretKind,
        secret: String,
    ) -> Result<(), SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || {
            Self::entry(&host_id, kind)?
                .set_password(&secret)
                .map_err(|error| SecretError::Keyring(error.to_string()))
        })
        .await?
    }

    /// Returns the stored secret, or `None` when nothing is recorded.
    pub(crate) async fn get(
        &self,
        host_id: &HostId,
        kind: SecretKind,
    ) -> Result<Option<String>, SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || match Self::entry(&host_id, kind)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(SecretError::Keyring(error.to_string())),
        })
        .await?
    }

    /// Removes the stored secret; missing entries are not an error.
    pub(crate) async fn delete(
        &self,
        host_id: &HostId,
        kind: SecretKind,
    ) -> Result<(), SecretError> {
        let host_id = host_id.clone();
        tokio::task::spawn_blocking(move || {
            match Self::entry(&host_id, kind)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(error) => Err(SecretError::Keyring(error.to_string())),
            }
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use console_proto::HostId;

    use super::SecretKind;

    #[test]
    fn login_secrets_keep_the_bare_host_id_as_account() {
        // Entries written before sudo passwords existed must still be found.
        let host_id = HostId::new("host-1");
        assert_eq!(SecretKind::Login.account(&host_id), "host-1");
        assert_eq!(SecretKind::Sudo.account(&host_id), "host-1#sudo");
    }
}
