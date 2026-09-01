//! 终端与 SFTP 会话共用的 SSH 连接建立步骤。
//!
//! 从 `manager.rs` 提取而来：TOFU 服务器指纹校验、带重试的握手、以及
//! 密码/私钥认证。两类会话（交互终端、SFTP 文件管理器）各自持有独立的
//! TCP 连接，但必须走完全相同的信任与认证路径。

use std::{sync::Arc, time::Duration};

use console_proto::{Host, SshAuthMethod};
use russh::{
    client::{self, Handle},
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, load_secret_key},
};
use tokio::time::timeout;
use tracing::{info, warn};

use crate::clock::utc_now;
use crate::ssh::SshError;
use crate::storage::{KnownHostKey, SshKnownHostRepository, StorageError};

/// TCP connect and handshake budget for one attempt.
const CONNECT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(12);
/// Handshake attempts per session. Busy public sshd instances drop incoming
/// connections probabilistically under `MaxStartups` pressure, so one refusal
/// is not a verdict.
const CONNECT_ATTEMPTS: u32 = 3;
/// Pause between handshake attempts.
const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(1_500);

/// Trust-on-first-use server key verification backed by SQLite.
pub(crate) struct TrustOnFirstUse {
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) known_hosts: SshKnownHostRepository,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum HandlerError {
    #[error(transparent)]
    Ssh(#[from] russh::Error),
    #[error("storage failed while verifying the server key: {0}")]
    Storage(#[from] StorageError),
    #[error("server key mismatch for {address}:{port}: recorded {recorded}, presented {presented}")]
    KeyMismatch {
        address: String,
        port: u16,
        recorded: String,
        presented: String,
    },
}

impl client::Handler for TrustOnFirstUse {
    type Error = HandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        let key_type = server_public_key.algorithm().to_string();
        let fingerprint = server_public_key.fingerprint(HashAlg::Sha256).to_string();
        match self
            .known_hosts
            .get(&self.address, self.port, &key_type)
            .await?
        {
            Some(known) if known.fingerprint == fingerprint => Ok(true),
            Some(known) => Err(HandlerError::KeyMismatch {
                address: self.address.clone(),
                port: self.port,
                recorded: known.fingerprint,
                presented: fingerprint,
            }),
            None => {
                info!(
                    address = %self.address,
                    port = self.port,
                    %fingerprint,
                    "recording SSH server key on first use"
                );
                self.known_hosts
                    .insert(
                        &self.address,
                        self.port,
                        KnownHostKey {
                            key_type,
                            fingerprint,
                        },
                        utc_now(),
                    )
                    .await?;
                Ok(true)
            }
        }
    }
}

/// Dials and completes the SSH handshake, retrying transient drops.
///
/// Busy public sshd instances shed unauthenticated connections at the version
/// exchange (`MaxStartups`), so transport-level failures get a few attempts.
/// A rejected server key or a storage failure is final and never retried.
pub(crate) async fn connect_with_retry(
    known_hosts: &SshKnownHostRepository,
    host: &Host,
) -> Result<Handle<TrustOnFirstUse>, SshError> {
    let config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        ..client::Config::default()
    });

    let mut attempt = 0_u32;
    loop {
        attempt += 1;
        let handler = TrustOnFirstUse {
            address: host.address.clone(),
            port: host.port,
            known_hosts: known_hosts.clone(),
        };
        let connecting = client::connect(
            Arc::clone(&config),
            (host.address.as_str(), host.port),
            handler,
        );
        let reason = match timeout(CONNECT_ATTEMPT_TIMEOUT, connecting).await {
            Ok(Ok(handle)) => return Ok(handle),
            Ok(Err(error @ HandlerError::Ssh(_))) => {
                format!("establishing the connection failed (TCP/handshake): {error}")
            }
            // A mismatched server key or broken storage is a verdict, not noise.
            Ok(Err(error)) => {
                return Err(SshError::Connect(format!(
                    "establishing the connection failed: {error}"
                )));
            }
            Err(_) => format!(
                "the handshake did not complete within {}s",
                CONNECT_ATTEMPT_TIMEOUT.as_secs()
            ),
        };
        if attempt >= CONNECT_ATTEMPTS {
            return Err(SshError::Connect(format!(
                "{reason} (after {attempt} attempts)"
            )));
        }
        warn!(
            address = %host.address,
            port = host.port,
            attempt,
            %reason,
            "SSH handshake attempt failed; retrying"
        );
        tokio::time::sleep(CONNECT_RETRY_DELAY).await;
    }
}

/// Runs the password or private-key authentication exchange for a host.
pub(crate) async fn authenticate(
    handle: &mut Handle<TrustOnFirstUse>,
    host: &Host,
    secret: Option<String>,
) -> Result<(), SshError> {
    let auth_failure = |error: russh::Error| {
        SshError::Connect(format!("the authentication exchange failed: {error}"))
    };
    let authenticated = match host.auth_method {
        SshAuthMethod::Password => {
            let password = secret.ok_or(SshError::MissingSecret)?;
            handle
                .authenticate_password(host.username.clone(), password)
                .await
                .map_err(auth_failure)?
                .success()
        }
        SshAuthMethod::PrivateKey => {
            let path = host
                .private_key_path
                .clone()
                .ok_or_else(|| SshError::InvalidKey("no private key path is configured".into()))?;
            let passphrase = secret;
            let key =
                tokio::task::spawn_blocking(move || load_secret_key(&path, passphrase.as_deref()))
                    .await
                    .map_err(|error| SshError::InvalidKey(error.to_string()))?
                    .map_err(|error| SshError::InvalidKey(error.to_string()))?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(auth_failure)?
                .flatten();
            handle
                .authenticate_publickey(
                    host.username.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                )
                .await
                .map_err(auth_failure)?
                .success()
        }
    };
    if authenticated {
        Ok(())
    } else {
        Err(SshError::AuthenticationFailed)
    }
}
