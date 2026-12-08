//! Daemon-owned SFTP file-manager sessions.
//!
//! 每个 SFTP 会话独立建立一条 SSH 连接：终端会话的连接句柄被其后台任务
//! 独占（见 `manager.rs`），无法在其上再开 channel，而文件传输的吞吐也
//! 不应与交互终端争抢同一条 TCP 连接。连接与认证步骤复用 `connect.rs`，
//! 因此服务器指纹校验（TOFU）与凭据来源和终端会话完全一致。
//!
//! 上传/下载在 daemon 内直接做本地磁盘 I/O 与 SFTP 流式读写，文件字节
//! 不经过前端；进度通过 `sftp.transfer_changed` 事件推送。

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use console_proto::{
    DomainEvent, Host, HostId, SftpEntry, SftpSessionId, SftpSessionInfo, SftpTransfer,
    SftpTransferId, SftpTransferKind, SftpTransferState, SshAuthMethod, SshSessionState,
    UtcTimestamp,
};
use russh::client::Handle;
use russh_sftp::{
    client::SftpSession,
    protocol::{FileAttributes, OpenFlags},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::JoinHandle,
    time::{Instant, timeout},
};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::clock::utc_now;
use crate::events::DomainEventBus;
use crate::ssh::SshError;
use crate::ssh::archive::{pack_tar_gz, remove_file_silent, temp_archive, unpack_tar_gz};
use crate::ssh::connect::{TrustOnFirstUse, authenticate, connect_with_retry};
use crate::ssh::exec::{exec_command, posix_single_quote};
use crate::ssh::secret::{HostSecretStore, SecretError, SecretKind};
use crate::storage::{HostRepository, SshKnownHostRepository, StorageError};

/// Overall budget for connecting, authenticating and opening the subsystem.
const ESTABLISH_TIMEOUT: Duration = Duration::from_secs(60);
/// 在线编辑的单文件大小上限。
///
/// 读写内容以 base64 走 JSON-RPC 帧，而 NDJSON 帧上限是 1 MiB
/// （`MAX_FRAME_BYTES`）：512 KiB 原文编码后约 683 KiB，稳稳留在帧内。
/// 超限文件引导用户走下载而不是在线编辑。
pub(crate) const SFTP_EDIT_LIMIT_BYTES: u64 = 512 * 1024;
/// Buffer size for streaming transfers in either direction.
const TRANSFER_CHUNK_BYTES: usize = 64 * 1024;
/// Serialized budget for the entries of one `sftp.list` reply; half the IPC
/// frame keeps room for the envelope. Roughly 2,000+ typical entries.
const LISTING_REPLY_BYTE_LIMIT: usize = console_proto::MAX_FRAME_BYTES / 2;

/// Keeps the leading entries whose JSON fits `budget` and returns how many
/// were dropped. A huge directory (mail spools, caches) used to produce a
/// reply over the frame limit, which the GUI saw as a failed listing.
fn fit_listing(entries: &mut Vec<SftpEntry>, budget: usize) -> u32 {
    let mut used = 0_usize;
    let keep = entries
        .iter()
        .take_while(|entry| {
            used += serde_json::to_vec(entry).map_or(512, |encoded| encoded.len()) + 1;
            used <= budget
        })
        .count();
    let omitted = entries.len() - keep;
    entries.truncate(keep);
    u32::try_from(omitted).unwrap_or(u32::MAX)
}
/// Minimum pause between two progress events of one transfer.
const TRANSFER_EVENT_INTERVAL: Duration = Duration::from_millis(150);
/// How long daemon shutdown waits for session teardown.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Budget for a remote `rm -rf`. Large trees can take a while; SFTP walk is slower.
const QUICK_DELETE_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) type SftpOpResult<T> = Result<T, SftpError>;

/// Errors reported synchronously by SFTP RPC handlers.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SftpError {
    #[error("host was not found")]
    HostNotFound(HostId),
    #[error("SFTP session was not found")]
    SessionNotFound(SftpSessionId),
    #[error("SFTP transfer was not found")]
    TransferNotFound(SftpTransferId),
    #[error("SFTP transfer is no longer running")]
    TransferNotRunning(SftpTransferId),
    #[error("SFTP session is not connected")]
    SessionNotReady(SftpSessionId),
    #[error("no password is stored for this host")]
    MissingSecret,
    #[error("private key is unusable: {0}")]
    InvalidKey(String),
    #[error("SSH authentication failed")]
    AuthenticationFailed,
    #[error("SFTP connection failed: {0}")]
    Connect(String),
    #[error("remote file operation failed: {0}")]
    Remote(String),
    #[error("{message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("local file operation failed: {0}")]
    Local(String),
    #[error("the file exceeds the in-app edit limit")]
    FileTooLarge { size: u64, limit: u64 },
    #[error("the file changed on the host since it was read")]
    Conflict { modified_at: Option<UtcTimestamp> },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("credential store failure: {0}")]
    Secret(#[from] SecretError),
}

impl From<SshError> for SftpError {
    fn from(error: SshError) -> Self {
        match error {
            SshError::MissingSecret => Self::MissingSecret,
            SshError::InvalidKey(reason) => Self::InvalidKey(reason),
            SshError::AuthenticationFailed => Self::AuthenticationFailed,
            SshError::Connect(reason) => Self::Connect(reason),
            SshError::Remote(reason) => Self::Remote(reason),
            SshError::Storage(error) => Self::Storage(error),
            SshError::Secret(error) => Self::Secret(error),
            // 其余变体只属于终端会话路径，SFTP 建立流程不会产生。
            other => Self::Connect(other.to_string()),
        }
    }
}

/// The live connection behind one connected session.
struct SftpLink {
    handle: Handle<TrustOnFirstUse>,
    sftp: SftpSession,
}

struct SessionShared {
    info: Mutex<SftpSessionInfo>,
    /// `Some` once the connection is up; cleared when the session ends.
    link: Mutex<Option<Arc<SftpLink>>>,
}

impl SessionShared {
    fn snapshot(&self) -> SftpSessionInfo {
        lock(&self.info).clone()
    }
}

struct SessionEntry {
    shared: Arc<SessionShared>,
    /// The establish task; aborted when the session is closed early.
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
}

struct RunningTransfer {
    cancel: Arc<AtomicBool>,
    snapshot: Mutex<SftpTransfer>,
}

struct ManagerInner {
    sessions: Mutex<HashMap<SftpSessionId, SessionEntry>>,
    transfers: Mutex<HashMap<SftpTransferId, Arc<RunningTransfer>>>,
    hosts: HostRepository,
    known_hosts: SshKnownHostRepository,
    secrets: HostSecretStore,
    events: DomainEventBus,
}

/// Owns every SFTP file-manager session in the daemon.
#[derive(Clone)]
pub(crate) struct SftpSessionManager {
    inner: Arc<ManagerInner>,
}

impl SftpSessionManager {
    pub(crate) fn new(
        hosts: HostRepository,
        known_hosts: SshKnownHostRepository,
        secrets: HostSecretStore,
        events: DomainEventBus,
    ) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                sessions: Mutex::new(HashMap::new()),
                transfers: Mutex::new(HashMap::new()),
                hosts,
                known_hosts,
                secrets,
                events,
            }),
        }
    }

    /// Starts a new session for a registered host and returns its snapshot
    /// while the connection is still being established.
    pub(crate) async fn open(&self, host_id: &HostId) -> SftpOpResult<SftpSessionInfo> {
        let host = self
            .inner
            .hosts
            .get(host_id)
            .await?
            .ok_or_else(|| SftpError::HostNotFound(host_id.clone()))?;

        let secret = self.inner.secrets.get(host_id, SecretKind::Login).await?;
        if host.auth_method == SshAuthMethod::Password && secret.is_none() {
            return Err(SftpError::MissingSecret);
        }

        let session_id = SftpSessionId::new(Uuid::new_v4().to_string());
        let info = SftpSessionInfo {
            id: session_id.clone(),
            host_id: host.id.clone(),
            host_name: host.name.clone(),
            address: host.address.clone(),
            port: host.port,
            username: host.username.clone(),
            state: SshSessionState::Connecting,
            home_directory: None,
            started_at: utc_now(),
            ended_at: None,
            error: None,
        };
        let shared = Arc::new(SessionShared {
            info: Mutex::new(info.clone()),
            link: Mutex::new(None),
        });
        publish_session(&self.inner, &shared);

        let task = tokio::spawn(run_establish(
            Arc::clone(&self.inner),
            Arc::clone(&shared),
            host,
            secret,
        ));

        lock(&self.inner.sessions).insert(
            session_id,
            SessionEntry {
                shared,
                task: Arc::new(Mutex::new(Some(task))),
            },
        );
        Ok(info)
    }

    /// Lists every session the daemon still knows about, oldest first.
    pub(crate) fn list(&self) -> Vec<SftpSessionInfo> {
        let mut sessions: Vec<SftpSessionInfo> = lock(&self.inner.sessions)
            .values()
            .map(|entry| entry.shared.snapshot())
            .collect();
        sessions.sort_by(|a, b| {
            a.started_at
                .0
                .cmp(&b.started_at.0)
                .then(a.id.0.cmp(&b.id.0))
        });
        sessions
    }

    /// Resolves `~`, `.` and relative paths into a canonical absolute path.
    pub(crate) async fn realpath(
        &self,
        session_id: &SftpSessionId,
        path: &str,
    ) -> SftpOpResult<String> {
        let (link, home) = self.connected(session_id)?;
        resolve_path(&link.sftp, home.as_deref(), path).await
    }

    /// Lists a directory after resolving the requested path. Returns the
    /// canonical path together with its entries, directories first.
    pub(crate) async fn list_directory(
        &self,
        session_id: &SftpSessionId,
        path: &str,
    ) -> SftpOpResult<(String, Vec<SftpEntry>, u32)> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        let dir = link
            .sftp
            .read_dir(resolved.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("listing {resolved}: {error}")))?;

        let mut entries: Vec<SftpEntry> = dir
            .map(|entry| {
                let name = entry.file_name();
                let path = posix_join(&resolved, &name);
                to_sftp_entry(name, path, &entry.metadata())
            })
            .collect();
        // 目录在前，其余在后；同类按名称（不区分大小写）排序。
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        let omitted = fit_listing(&mut entries, LISTING_REPLY_BYTE_LIMIT);
        if omitted > 0 {
            warn!(path = %resolved, omitted, "truncated a directory listing to fit the IPC frame");
        }
        Ok((resolved, entries, omitted))
    }

    /// Reads a file for in-app editing. Files above the edit cap are refused
    /// so the response always fits inside one protocol frame.
    pub(crate) async fn read_file(
        &self,
        session_id: &SftpSessionId,
        path: &str,
    ) -> SftpOpResult<(Vec<u8>, u64, Option<UtcTimestamp>)> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        let meta = link
            .sftp
            .metadata(resolved.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("reading {resolved}: {error}")))?;
        if meta.is_dir() {
            return Err(SftpError::Remote(format!("{resolved} is a directory")));
        }
        if let Some(size) = meta.size
            && size > SFTP_EDIT_LIMIT_BYTES
        {
            return Err(SftpError::FileTooLarge {
                size,
                limit: SFTP_EDIT_LIMIT_BYTES,
            });
        }
        let bytes = link
            .sftp
            .read(resolved.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("reading {resolved}: {error}")))?;
        // 有的服务器不报大小；读完之后仍要守住帧预算。
        if bytes.len() as u64 > SFTP_EDIT_LIMIT_BYTES {
            return Err(SftpError::FileTooLarge {
                size: bytes.len() as u64,
                limit: SFTP_EDIT_LIMIT_BYTES,
            });
        }
        let size = meta.size.unwrap_or(bytes.len() as u64);
        Ok((bytes, size, mtime_timestamp(&meta)))
    }

    /// Replaces a file's contents through a temporary sibling file and returns
    /// the resulting size and mtime.
    ///
    /// 步骤：写入同目录临时文件 → `rename` 到目标。SFTP v3 的 RENAME 在目标
    /// 已存在时会失败（协议不允许覆盖），此时先删除目标再重试 rename。这在
    /// 「删除成功、rename 失败」之间留有一个非原子窗口，但临时文件始终保有
    /// 完整内容，绝不会出现半截文件——这是 v3 协议下能做到的最好保证。
    ///
    /// `expected_modified_at` 是编辑器上次读到/写出的 mtime：不一致说明文件
    /// 在此期间被别人改过，返回 [`SftpError::Conflict`] 而不是覆盖。
    pub(crate) async fn write_file(
        &self,
        session_id: &SftpSessionId,
        path: &str,
        bytes: &[u8],
        expected_modified_at: Option<&UtcTimestamp>,
    ) -> SftpOpResult<(u64, Option<UtcTimestamp>)> {
        if bytes.len() as u64 > SFTP_EDIT_LIMIT_BYTES {
            return Err(SftpError::FileTooLarge {
                size: bytes.len() as u64,
                limit: SFTP_EDIT_LIMIT_BYTES,
            });
        }
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        let temporary = temporary_sibling(&resolved);
        // The rename below replaces the inode, so whatever mode and owner the
        // original had must be carried over by hand; otherwise an executable
        // script or a 0600 secret comes back as the server's umask default.
        let original = link.sftp.metadata(resolved.clone()).await.ok();
        if let (Some(expected), Some(meta)) = (expected_modified_at, original.as_ref()) {
            let current = mtime_timestamp(meta);
            if current.as_ref() != Some(expected) {
                return Err(SftpError::Conflict {
                    modified_at: current,
                });
            }
        }

        let mut create_attrs = FileAttributes::empty();
        if let Some(mode) = original.as_ref().and_then(|meta| meta.permissions) {
            create_attrs.permissions = Some(mode & 0o7777);
        }
        let mut file = link
            .sftp
            .open_with_flags_and_attributes(
                temporary.clone(),
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
                create_attrs,
            )
            .await
            .map_err(|error| SftpError::Remote(format!("creating {temporary}: {error}")))?;
        let written: Result<(), russh_sftp::client::error::Error> = async {
            file.write_all(bytes).await?;
            file.shutdown().await?;
            Ok(())
        }
        .await;
        if let Err(error) = written {
            let _ = link.sftp.remove_file(temporary.clone()).await;
            return Err(SftpError::Remote(format!("writing {temporary}: {error}")));
        }
        if let Some(meta) = original.as_ref() {
            restore_attributes(&link.sftp, &temporary, meta).await;
        }

        rename_into_place(&link.sftp, &temporary, &resolved)
            .await
            .map_err(SftpError::Remote)?;
        let written = link.sftp.metadata(resolved.clone()).await.ok();
        Ok((
            written
                .as_ref()
                .and_then(|meta| meta.size)
                .unwrap_or(bytes.len() as u64),
            written.as_ref().and_then(mtime_timestamp),
        ))
    }

    /// Deletes a file or symlink directly, or a directory recursively.
    pub(crate) async fn delete(&self, session_id: &SftpSessionId, path: &str) -> SftpOpResult<()> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        delete_recursive(&link.sftp, &resolved).await
    }

    /// Creates an empty file or directory under `directory`.
    pub(crate) async fn create_entry(
        &self,
        session_id: &SftpSessionId,
        directory: &str,
        name: &str,
        is_dir: bool,
    ) -> SftpOpResult<()> {
        let (link, home) = self.connected(session_id)?;
        let target = resolve_child(&link.sftp, home.as_deref(), directory, name).await?;
        if is_dir {
            link.sftp
                .create_dir(target.clone())
                .await
                .map_err(|error| {
                    SftpError::Remote(format!("creating directory {target}: {error}"))
                })?;
            return Ok(());
        }
        match link.sftp.try_exists(target.clone()).await {
            Ok(true) => return Err(SftpError::Remote(format!("{target} already exists"))),
            Ok(false) => {}
            Err(error) => {
                return Err(SftpError::Remote(format!("checking {target}: {error}")));
            }
        }
        let mut file = link
            .sftp
            .create(target.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("creating {target}: {error}")))?;
        file.shutdown()
            .await
            .map_err(|error| SftpError::Remote(format!("closing {target}: {error}")))?;
        Ok(())
    }

    /// Renames a file or directory within its current directory.
    pub(crate) async fn rename(
        &self,
        session_id: &SftpSessionId,
        path: &str,
        new_name: &str,
    ) -> SftpOpResult<()> {
        let (link, home) = self.connected(session_id)?;
        let source = resolve_path(&link.sftp, home.as_deref(), path).await?;
        if source == "/" {
            return Err(SftpError::Validation {
                field: "path",
                message: "the filesystem root cannot be renamed".to_owned(),
            });
        }
        let name = validate_entry_name(new_name)?;
        let dest = posix_join(&posix_parent(&source), name);
        if dest == source {
            return Ok(());
        }
        match link.sftp.try_exists(dest.clone()).await {
            Ok(true) => return Err(SftpError::Remote(format!("{dest} already exists"))),
            Ok(false) => {}
            Err(error) => {
                return Err(SftpError::Remote(format!("checking {dest}: {error}")));
            }
        }
        link.sftp
            .rename(source.clone(), dest.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("renaming {source} to {dest}: {error}")))?;
        Ok(())
    }

    /// Sets Unix permission bits on a file or directory.
    pub(crate) async fn chmod(
        &self,
        session_id: &SftpSessionId,
        path: &str,
        mode: u32,
    ) -> SftpOpResult<()> {
        if mode > 0o7777 {
            return Err(SftpError::Validation {
                field: "mode",
                message: "mode must be a Unix permission (0..=0o7777)".to_owned(),
            });
        }
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        let attrs = FileAttributes {
            permissions: Some(mode & 0o7777),
            ..FileAttributes::empty()
        };
        link.sftp
            .set_metadata(resolved.clone(), attrs)
            .await
            .map_err(|error| SftpError::Remote(format!("changing mode of {resolved}: {error}")))?;
        Ok(())
    }

    /// Deletes a path with a remote `rm -rf`, which is much faster than walking
    /// a large tree over SFTP.
    pub(crate) async fn quick_delete(
        &self,
        session_id: &SftpSessionId,
        path: &str,
    ) -> SftpOpResult<()> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), path).await?;
        if is_forbidden_rm_target(&resolved) {
            return Err(SftpError::Validation {
                field: "path",
                message: "refusing to run rm against this path".to_owned(),
            });
        }
        let command = format!("rm -rf -- {}", posix_single_quote(&resolved));
        let output = exec_command(&link.handle, &command, None, QUICK_DELETE_TIMEOUT)
            .await
            .map_err(SftpError::Remote)?;
        if output.status != 0 {
            let detail = output.stderr_text();
            let detail = if detail.trim().is_empty() {
                format!("rm exited with status {}", output.status)
            } else {
                detail
            };
            return Err(SftpError::Remote(detail));
        }
        Ok(())
    }

    /// Starts an upload from a daemon-local file to the remote host and
    /// returns the initial transfer snapshot; progress arrives as events.
    pub(crate) async fn upload(
        &self,
        session_id: &SftpSessionId,
        local_path: &str,
        remote_path: &str,
    ) -> SftpOpResult<SftpTransfer> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), remote_path).await?;
        // 先在同步路径里核对本地文件，让「文件不存在」立刻报给调用方。
        let metadata = tokio::fs::metadata(local_path)
            .await
            .map_err(|error| SftpError::Local(format!("reading {local_path}: {error}")))?;
        if !metadata.is_file() {
            return Err(SftpError::Local(format!("{local_path} is not a file")));
        }

        let transfer = SftpTransfer {
            id: SftpTransferId::new(Uuid::new_v4().to_string()),
            session_id: session_id.clone(),
            kind: SftpTransferKind::Upload,
            file_name: posix_file_name(&resolved).to_owned(),
            remote_path: resolved,
            local_path: local_path.to_owned(),
            transferred_bytes: 0,
            total_bytes: Some(metadata.len()),
            state: SftpTransferState::Running,
            error: None,
            started_at: utc_now(),
        };
        self.spawn_transfer(link, transfer.clone());
        Ok(transfer)
    }

    /// Starts a download from the remote host to a daemon-local file and
    /// returns the initial transfer snapshot; progress arrives as events.
    pub(crate) async fn download(
        &self,
        session_id: &SftpSessionId,
        remote_path: &str,
        local_path: &str,
    ) -> SftpOpResult<SftpTransfer> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), remote_path).await?;
        let meta = link
            .sftp
            .metadata(resolved.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("reading {resolved}: {error}")))?;
        if meta.is_dir() {
            return Err(SftpError::Remote(format!("{resolved} is a directory")));
        }

        let transfer = SftpTransfer {
            id: SftpTransferId::new(Uuid::new_v4().to_string()),
            session_id: session_id.clone(),
            kind: SftpTransferKind::Download,
            file_name: posix_file_name(&resolved).to_owned(),
            remote_path: resolved,
            local_path: local_path.to_owned(),
            transferred_bytes: 0,
            total_bytes: meta.size,
            state: SftpTransferState::Running,
            error: None,
            started_at: utc_now(),
        };
        self.spawn_transfer(link, transfer.clone());
        Ok(transfer)
    }

    /// Packs a local file or directory, uploads the archive, and extracts it
    /// into `remote_dir` on the host.
    pub(crate) async fn pack_upload(
        &self,
        session_id: &SftpSessionId,
        local_path: &str,
        remote_dir: &str,
    ) -> SftpOpResult<SftpTransfer> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), remote_dir).await?;
        let metadata = tokio::fs::metadata(local_path)
            .await
            .map_err(|error| SftpError::Local(format!("reading {local_path}: {error}")))?;
        if !metadata.is_file() && !metadata.is_dir() {
            return Err(SftpError::Local(format!(
                "{local_path} is not a file or directory"
            )));
        }
        let file_name = std::path::Path::new(local_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("archive")
            .to_owned();
        let transfer = SftpTransfer {
            id: SftpTransferId::new(Uuid::new_v4().to_string()),
            session_id: session_id.clone(),
            kind: SftpTransferKind::PackUpload,
            file_name,
            remote_path: resolved,
            local_path: local_path.to_owned(),
            transferred_bytes: 0,
            total_bytes: None,
            state: SftpTransferState::Running,
            error: None,
            started_at: utc_now(),
        };
        self.spawn_transfer(link, transfer.clone());
        Ok(transfer)
    }

    /// Archives a remote file or directory, downloads it, and extracts it
    /// into `local_dir`.
    pub(crate) async fn pack_download(
        &self,
        session_id: &SftpSessionId,
        remote_path: &str,
        local_dir: &str,
    ) -> SftpOpResult<SftpTransfer> {
        let (link, home) = self.connected(session_id)?;
        let resolved = resolve_path(&link.sftp, home.as_deref(), remote_path).await?;
        let transfer = SftpTransfer {
            id: SftpTransferId::new(Uuid::new_v4().to_string()),
            session_id: session_id.clone(),
            kind: SftpTransferKind::PackDownload,
            file_name: posix_file_name(&resolved).to_owned(),
            remote_path: resolved,
            local_path: local_dir.to_owned(),
            transferred_bytes: 0,
            total_bytes: None,
            state: SftpTransferState::Running,
            error: None,
            started_at: utc_now(),
        };
        self.spawn_transfer(link, transfer.clone());
        Ok(transfer)
    }

    /// Closes a session and forgets it. The connection is torn down in the
    /// background; in-flight transfers on it fail with a transfer event.
    pub(crate) async fn close(&self, session_id: &SftpSessionId) -> SftpOpResult<()> {
        let entry = lock(&self.inner.sessions)
            .remove(session_id)
            .ok_or_else(|| SftpError::SessionNotFound(session_id.clone()))?;

        if let Some(task) = lock(&entry.task).take() {
            task.abort();
        }
        let link = lock(&entry.shared.link).take();
        if let Some(link) = link {
            tokio::spawn(async move {
                let _ = link.sftp.close().await;
                let _ = link
                    .handle
                    .disconnect(russh::Disconnect::ByApplication, "session closed", "en")
                    .await;
            });
        }
        let already_ended = {
            let info = lock(&entry.shared.info);
            !info.state.is_active()
        };
        if !already_ended {
            update_session(&self.inner, &entry.shared, |info| {
                info.state = SshSessionState::Closed;
                info.ended_at = Some(utc_now());
            });
        }
        debug!(session = %session_id, "SFTP session closed");
        Ok(())
    }

    /// Closes every session to `host_id`; used when the host is deleted.
    pub(crate) async fn close_host_sessions(&self, host_id: &HostId) {
        let session_ids: Vec<SftpSessionId> = lock(&self.inner.sessions)
            .iter()
            .filter(|(_, entry)| entry.shared.snapshot().host_id == *host_id)
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in session_ids {
            if let Err(error) = self.close(&session_id).await {
                warn!(%error, session = %session_id, "closing a session of a deleted host failed");
            }
        }
    }

    /// Ends every session; called once during daemon shutdown.
    pub(crate) async fn shutdown(&self) {
        let entries: Vec<SessionEntry> = lock(&self.inner.sessions)
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        if entries.is_empty() {
            return;
        }
        info!(count = entries.len(), "closing SFTP sessions for shutdown");
        let mut teardowns = Vec::new();
        for entry in &entries {
            if let Some(task) = lock(&entry.task).take() {
                task.abort();
            }
            if let Some(link) = lock(&entry.shared.link).take() {
                teardowns.push(tokio::spawn(async move {
                    let _ = link.sftp.close().await;
                    let _ = link
                        .handle
                        .disconnect(russh::Disconnect::ByApplication, "daemon shutdown", "en")
                        .await;
                }));
            }
        }
        let drain = async {
            for teardown in teardowns {
                let _ = teardown.await;
            }
        };
        if timeout(SHUTDOWN_TIMEOUT, drain).await.is_err() {
            warn!("SFTP session teardown exceeded the shutdown timeout");
        }
    }

    /// Returns the live link of a connected session plus its home directory.
    fn connected(
        &self,
        session_id: &SftpSessionId,
    ) -> SftpOpResult<(Arc<SftpLink>, Option<String>)> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SftpError::SessionNotFound(session_id.clone()))?;
        let link = lock(&entry.shared.link)
            .clone()
            .ok_or_else(|| SftpError::SessionNotReady(session_id.clone()))?;
        let home = lock(&entry.shared.info).home_directory.clone();
        Ok((link, home))
    }

    /// Requests cancellation of a running transfer. Returns the latest snapshot.
    pub(crate) fn cancel_transfer(
        &self,
        transfer_id: &SftpTransferId,
    ) -> SftpOpResult<SftpTransfer> {
        let running = {
            let guard = lock(&self.inner.transfers);
            guard.get(transfer_id).cloned()
        };
        let Some(running) = running else {
            return Err(SftpError::TransferNotFound(transfer_id.clone()));
        };
        let snapshot = lock(&running.snapshot).clone();
        if snapshot.state != SftpTransferState::Running {
            return Err(SftpError::TransferNotRunning(transfer_id.clone()));
        }
        running.cancel.store(true, Ordering::SeqCst);
        Ok(snapshot)
    }

    /// Runs one transfer to completion on a background task and publishes the
    /// terminal state as a final `sftp.transfer_changed` event.
    fn spawn_transfer(&self, link: Arc<SftpLink>, transfer: SftpTransfer) {
        let events = self.inner.events.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let running = Arc::new(RunningTransfer {
            cancel: Arc::clone(&cancel),
            snapshot: Mutex::new(transfer.clone()),
        });
        lock(&self.inner.transfers).insert(transfer.id.clone(), Arc::clone(&running));
        events.publish(DomainEvent::SftpTransferChanged {
            transfer: transfer.clone(),
        });
        let transfers = Arc::clone(&self.inner);
        let transfer_id = transfer.id.clone();
        tokio::spawn(async move {
            let mut transfer = transfer;
            let result = match transfer.kind {
                SftpTransferKind::Upload => {
                    run_upload(&link, &mut transfer, &events, &cancel).await
                }
                SftpTransferKind::Download => {
                    run_download(&link, &mut transfer, &events, &cancel).await
                }
                SftpTransferKind::PackUpload => {
                    run_pack_upload(&link, &mut transfer, &events, &cancel).await
                }
                SftpTransferKind::PackDownload => {
                    run_pack_download(&link, &mut transfer, &events, &cancel).await
                }
            };
            let cancelled = cancel.load(Ordering::SeqCst);
            match result {
                Ok(()) => transfer.state = SftpTransferState::Done,
                Err(reason) if cancelled || reason == "cancelled" => {
                    transfer.state = SftpTransferState::Cancelled;
                    transfer.error = None;
                }
                Err(reason) => {
                    transfer.state = SftpTransferState::Failed;
                    transfer.error = Some(reason);
                }
            }
            *lock(&running.snapshot) = transfer.clone();
            lock(&transfers.transfers).remove(&transfer_id);
            events.publish(DomainEvent::SftpTransferChanged { transfer });
        });
    }
}

fn transfer_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("cancelled".to_owned())
    } else {
        Ok(())
    }
}

/// Connects, authenticates, opens the SFTP subsystem and resolves home.
async fn establish(
    inner: &ManagerInner,
    host: &Host,
    secret: Option<String>,
) -> SftpOpResult<SftpLink> {
    let mut handle = connect_with_retry(&inner.known_hosts, host).await?;
    authenticate(&mut handle, host, secret).await?;

    let channel = handle
        .channel_open_session()
        .await
        .map_err(|error| SftpError::Connect(format!("opening the SFTP channel failed: {error}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|error| {
            SftpError::Connect(format!("requesting the SFTP subsystem failed: {error}"))
        })?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|error| SftpError::Connect(format!("initializing SFTP failed: {error}")))?;
    Ok(SftpLink { handle, sftp })
}

/// One session from connect to ready state; owns the establish budget.
async fn run_establish(
    inner: Arc<ManagerInner>,
    shared: Arc<SessionShared>,
    host: Host,
    secret: Option<String>,
) {
    let established = timeout(ESTABLISH_TIMEOUT, establish(&inner, &host, secret)).await;
    let link = match established {
        Ok(Ok(link)) => link,
        Ok(Err(error)) => {
            fail_session(&inner, &shared, error.to_string());
            return;
        }
        Err(_) => {
            fail_session(
                &inner,
                &shared,
                format!(
                    "connecting to {}:{} timed out after {}s",
                    host.address,
                    host.port,
                    ESTABLISH_TIMEOUT.as_secs()
                ),
            );
            return;
        }
    };

    // Home 目录用于展开 `~` 与作为初始目录；解析失败不致命，退回 "/"。
    let home = match link.sftp.canonicalize(".").await {
        Ok(path) => path,
        Err(error) => {
            warn!(%error, "resolving the SFTP home directory failed; falling back to /");
            "/".to_owned()
        }
    };

    *lock(&shared.link) = Some(Arc::new(link));
    update_session(&inner, &shared, |info| {
        info.state = SshSessionState::Connected;
        info.home_directory = Some(home.clone());
        info.error = None;
    });
    if let Err(error) = inner.hosts.touch_last_connected(&host.id, utc_now()).await {
        warn!(%error, "failed to record the host connection time");
    }
    watch_link(&inner, &shared).await;
}

/// How often a connected session checks that its SSH transport is still up.
const LINK_POLL: Duration = Duration::from_secs(1);

/// Unlike a terminal, an SFTP session has no channel being pumped, so nothing
/// would notice the server going away (or the keepalive giving up) until the
/// next file operation failed. This keeps the session task alive after connect
/// to flip the state as soon as the transport closes. Ends when the manager
/// clears the link on `close`.
async fn watch_link(inner: &ManagerInner, shared: &SessionShared) {
    loop {
        tokio::time::sleep(LINK_POLL).await;
        let Some(link) = lock(&shared.link).clone() else {
            return;
        };
        if !link.handle.is_closed() {
            continue;
        }
        let was_connected = {
            let mut slot = lock(&shared.link);
            let live = slot.is_some() && lock(&shared.info).state == SshSessionState::Connected;
            if live {
                *slot = None;
            }
            live
        };
        if was_connected {
            fail_session(
                inner,
                shared,
                "the SSH connection was lost; reopen the file manager to reconnect".to_owned(),
            );
        }
        return;
    }
}

/// Streams one local file to the remote host, reporting progress.
///
/// The bytes land in a hidden sibling and only replace the destination once the
/// whole file is there. Writing straight onto the destination would truncate it
/// the instant the transfer began, so a dropped connection halfway through left
/// the host holding a ruined file and no way back.
async fn run_upload(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let temporary = temporary_sibling(&transfer.remote_path);
    if let Err(error) = stream_upload(link, transfer, events, &temporary, cancel).await {
        let _ = remote_remove(link, &temporary).await;
        return Err(error);
    }
    transfer_cancelled(cancel)?;
    rename_into_place(&link.sftp, &temporary, &transfer.remote_path).await
}

async fn stream_upload(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    temporary: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut local = tokio::fs::File::open(&transfer.local_path)
        .await
        .map_err(|error| format!("opening {}: {error}", transfer.local_path))?;
    let mut remote = link
        .sftp
        .open_with_flags(
            temporary.to_owned(),
            OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
        )
        .await
        .map_err(|error| format!("creating {}: {error}", transfer.remote_path))?;

    let mut buffer = vec![0_u8; TRANSFER_CHUNK_BYTES];
    let mut last_event = Instant::now();
    loop {
        transfer_cancelled(cancel)?;
        let count = local
            .read(&mut buffer)
            .await
            .map_err(|error| format!("reading {}: {error}", transfer.local_path))?;
        if count == 0 {
            break;
        }
        remote
            .write_all(&buffer[..count])
            .await
            .map_err(|error| format!("writing {}: {error}", transfer.remote_path))?;
        transfer.transferred_bytes += count as u64;
        publish_progress(events, transfer, &mut last_event);
    }
    remote
        .shutdown()
        .await
        .map_err(|error| format!("finalizing {}: {error}", transfer.remote_path))
}

/// Streams one remote file to local disk, reporting progress.
async fn run_download(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let result = stream_download(link, transfer, events, cancel).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&transfer.local_path).await;
    }
    result
}

async fn stream_download(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut remote = link
        .sftp
        .open(transfer.remote_path.clone())
        .await
        .map_err(|error| format!("opening {}: {error}", transfer.remote_path))?;
    let mut local = tokio::fs::File::create(&transfer.local_path)
        .await
        .map_err(|error| format!("creating {}: {error}", transfer.local_path))?;

    let mut buffer = vec![0_u8; TRANSFER_CHUNK_BYTES];
    let mut last_event = Instant::now();
    loop {
        transfer_cancelled(cancel)?;
        let count = remote
            .read(&mut buffer)
            .await
            .map_err(|error| format!("reading {}: {error}", transfer.remote_path))?;
        if count == 0 {
            break;
        }
        local
            .write_all(&buffer[..count])
            .await
            .map_err(|error| format!("writing {}: {error}", transfer.local_path))?;
        transfer.transferred_bytes += count as u64;
        publish_progress(events, transfer, &mut last_event);
    }
    transfer_cancelled(cancel)?;
    local
        .flush()
        .await
        .map_err(|error| format!("flushing {}: {error}", transfer.local_path))?;
    Ok(())
}

async fn run_pack_upload(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let archive = temp_archive("pc-pack-up")?;
    // Compressing a directory tree is CPU- and disk-bound for as long as it
    // takes; it must not sit on a runtime worker where every other session
    // would queue behind it.
    let packed = {
        let source = std::path::PathBuf::from(&transfer.local_path);
        let archive = archive.clone();
        tokio::task::spawn_blocking(move || pack_tar_gz(&source, &archive))
            .await
            .map_err(|error| format!("packing task failed: {error}"))??
    };
    transfer_cancelled(cancel)?;
    transfer.total_bytes = Some(packed);
    publish_progress(events, transfer, &mut Instant::now());

    let remote_archive = posix_join(
        &transfer.remote_path,
        &format!(".pc-pack-{}.tar.gz", transfer.id.0),
    );
    let mut packed_transfer = transfer.clone();
    packed_transfer.local_path = archive.to_string_lossy().into_owned();
    packed_transfer.remote_path = remote_archive.clone();
    packed_transfer.kind = SftpTransferKind::Upload;
    transfer_cancelled(cancel)?;
    let result = run_upload(link, &mut packed_transfer, events, cancel).await;
    transfer.transferred_bytes = packed_transfer.transferred_bytes;
    if let Err(error) = result {
        remove_file_silent(&archive);
        let _ = remote_remove(link, &remote_archive).await;
        return Err(error);
    }
    remove_file_silent(&archive);

    let dest = posix_single_quote(&transfer.remote_path);
    let archive_arg = posix_single_quote(&remote_archive);
    let command =
        format!("mkdir -p {dest} && tar -xzf {archive_arg} -C {dest} && rm -f {archive_arg}");
    let output = exec_command(&link.handle, &command, None, Duration::from_secs(120))
        .await
        .map_err(|error| error.to_string())?;
    if output.status != 0 {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(if stderr.trim().is_empty() {
            format!("remote extract failed with status {}", output.status)
        } else {
            stderr.trim().to_owned()
        });
    }
    Ok(())
}

async fn run_pack_download(
    link: &SftpLink,
    transfer: &mut SftpTransfer,
    events: &DomainEventBus,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let remote_archive = format!("/tmp/.pc-pack-{}.tar.gz", transfer.id.0);
    let parent = posix_parent(&transfer.remote_path);
    let name = posix_file_name(&transfer.remote_path);
    let parent_arg = posix_single_quote(&parent);
    // Quoting stops the shell, not tar: a name like `-rf` or `--to-command=...`
    // would be read as an option. `./` keeps it a member name.
    let name_arg = if name.starts_with('-') {
        posix_single_quote(&format!("./{name}"))
    } else {
        posix_single_quote(name)
    };
    let archive_arg = posix_single_quote(&remote_archive);
    let pack_cmd = format!("tar -C {parent_arg} -czf {archive_arg} {name_arg}");
    let packed = exec_command(&link.handle, &pack_cmd, None, Duration::from_secs(120))
        .await
        .map_err(|error| error.to_string())?;
    if packed.status != 0 {
        let stderr = String::from_utf8_lossy(&packed.stderr);
        return Err(if stderr.trim().is_empty() {
            format!("remote pack failed with status {}", packed.status)
        } else {
            stderr.trim().to_owned()
        });
    }

    let local_archive = temp_archive("pc-pack-down")?;
    let mut packed_transfer = transfer.clone();
    packed_transfer.kind = SftpTransferKind::Download;
    packed_transfer.remote_path = remote_archive.clone();
    packed_transfer.local_path = local_archive.to_string_lossy().into_owned();
    transfer_cancelled(cancel)?;
    let result = run_download(link, &mut packed_transfer, events, cancel).await;
    transfer.transferred_bytes = packed_transfer.transferred_bytes;
    transfer.total_bytes = packed_transfer.total_bytes;
    let _ = remote_remove(link, &remote_archive).await;
    if let Err(error) = result {
        remove_file_silent(&local_archive);
        return Err(error);
    }
    let unpacked = {
        let archive = local_archive.clone();
        let destination = std::path::PathBuf::from(&transfer.local_path);
        tokio::task::spawn_blocking(move || unpack_tar_gz(&archive, &destination))
            .await
            .map_err(|error| format!("unpacking task failed: {error}"))
            .and_then(|result| result)
    };
    remove_file_silent(&local_archive);
    unpacked
}

async fn remote_remove(link: &SftpLink, path: &str) -> Result<(), String> {
    link.sftp
        .remove_file(path.to_owned())
        .await
        .map_err(|error| format!("removing {path}: {error}"))
}

/// Moves a completed temporary file onto its destination.
///
/// SFTP v3 的 RENAME 在目标已存在时会失败（协议不允许覆盖），此时先删除目标
/// 再重试。这在「删除成功、rename 失败」之间留有一个非原子窗口，但临时文件
/// 始终保有完整内容，绝不会出现半截文件——这是 v3 协议下能做到的最好保证。
async fn rename_into_place(
    sftp: &SftpSession,
    temporary: &str,
    destination: &str,
) -> Result<(), String> {
    if sftp
        .rename(temporary.to_owned(), destination.to_owned())
        .await
        .is_ok()
    {
        return Ok(());
    }
    if let Err(error) = sftp.remove_file(destination.to_owned()).await {
        let _ = sftp.remove_file(temporary.to_owned()).await;
        return Err(format!("replacing {destination}: {error}"));
    }
    sftp.rename(temporary.to_owned(), destination.to_owned())
        .await
        .map_err(|error| {
            format!(
                "renaming {temporary} to {destination}: {error} (the new contents remain at {temporary})"
            )
        })
}

/// Publishes a running-progress event, throttled per transfer.
fn publish_progress(events: &DomainEventBus, transfer: &SftpTransfer, last_event: &mut Instant) {
    if last_event.elapsed() < TRANSFER_EVENT_INTERVAL {
        return;
    }
    *last_event = Instant::now();
    events.publish(DomainEvent::SftpTransferChanged {
        transfer: transfer.clone(),
    });
}

/// Removes a file/symlink directly or walks a directory bottom-up.
///
/// SFTP 的 RMDIR 只能删空目录，所以这里自己做后序遍历：先删子项、再删
/// 目录本身。READDIR 返回的属性是 lstat 语义，符号链接呈现为链接自身，
/// 因而链接（含指向目录的链接）只会被 `remove_file` 摘掉，绝不跟进目标。
async fn delete_recursive(sftp: &SftpSession, root: &str) -> SftpOpResult<()> {
    let meta = sftp
        .symlink_metadata(root.to_owned())
        .await
        .map_err(|error| SftpError::Remote(format!("inspecting {root}: {error}")))?;
    if !meta.is_dir() || meta.is_symlink() {
        return sftp
            .remove_file(root.to_owned())
            .await
            .map_err(|error| SftpError::Remote(format!("deleting {root}: {error}")));
    }

    // 显式栈的后序遍历：`expanded=false` 表示还没列过子项；再次弹出
    // （`expanded=true`）时其子项都已删除，可以删目录本身。
    let mut stack: Vec<(String, bool)> = vec![(root.to_owned(), false)];
    while let Some((path, expanded)) = stack.pop() {
        if expanded {
            sftp.remove_dir(path.clone())
                .await
                .map_err(|error| SftpError::Remote(format!("deleting {path}: {error}")))?;
            continue;
        }
        let dir = sftp
            .read_dir(path.clone())
            .await
            .map_err(|error| SftpError::Remote(format!("listing {path}: {error}")))?;
        let mut subdirectories = Vec::new();
        for entry in dir {
            let child = posix_join(&path, &entry.file_name());
            let metadata = entry.metadata();
            if metadata.is_dir() && !metadata.is_symlink() {
                subdirectories.push(child);
            } else {
                sftp.remove_file(child.clone())
                    .await
                    .map_err(|error| SftpError::Remote(format!("deleting {child}: {error}")))?;
            }
        }
        stack.push((path, true));
        stack.extend(subdirectories.into_iter().map(|child| (child, false)));
    }
    Ok(())
}

/// Copies mode and ownership from `original` onto the freshly written
/// `temporary` before it is renamed into place. The mode was already requested
/// at create time, but the server applies its umask there, so an explicit
/// chmod pins the exact bits. Ownership usually needs privileges the login
/// lacks; it is attempted on its own so a refusal cannot undo the chmod.
async fn restore_attributes(sftp: &SftpSession, temporary: &str, original: &FileAttributes) {
    if let Some(mode) = original.permissions {
        let attrs = FileAttributes {
            permissions: Some(mode & 0o7777),
            ..FileAttributes::empty()
        };
        if let Err(error) = sftp.set_metadata(temporary.to_owned(), attrs).await {
            warn!(%error, path = temporary, "could not restore the file mode");
        }
    }
    if let (Some(uid), Some(gid)) = (original.uid, original.gid) {
        let attrs = FileAttributes {
            uid: Some(uid),
            gid: Some(gid),
            ..FileAttributes::empty()
        };
        if let Err(error) = sftp.set_metadata(temporary.to_owned(), attrs).await {
            debug!(%error, path = temporary, "could not restore the file owner");
        }
    }
}

/// Expands `~` against the session home, then canonicalizes on the server.
async fn resolve_path(sftp: &SftpSession, home: Option<&str>, path: &str) -> SftpOpResult<String> {
    let requested = expand_tilde(path, home);
    sftp.canonicalize(requested.clone())
        .await
        .map_err(|error| SftpError::Remote(format!("resolving {requested}: {error}")))
}

/// Resolves `directory` and joins a single validated name. The child itself
/// is not canonicalized: it may not exist yet (`mkdir` / `create`).
async fn resolve_child(
    sftp: &SftpSession,
    home: Option<&str>,
    directory: &str,
    name: &str,
) -> SftpOpResult<String> {
    let name = validate_entry_name(name)?;
    let parent = resolve_path(sftp, home, directory).await?;
    Ok(posix_join(&parent, name))
}

/// A single path segment: no slashes, no `.` / `..`, no NULs.
fn validate_entry_name(name: &str) -> SftpOpResult<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(SftpError::Validation {
            field: "name",
            message: "name must not be empty".to_owned(),
        });
    }
    if trimmed.len() > 255 {
        return Err(SftpError::Validation {
            field: "name",
            message: "name must be at most 255 characters".to_owned(),
        });
    }
    if trimmed == "." || trimmed == ".." {
        return Err(SftpError::Validation {
            field: "name",
            message: "name must not be . or ..".to_owned(),
        });
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(SftpError::Validation {
            field: "name",
            message: "name must be a single path segment".to_owned(),
        });
    }
    Ok(trimmed)
}

/// Paths `rm -rf` must never be pointed at, even if the operator asked.
fn is_forbidden_rm_target(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    trimmed.is_empty() || matches!(trimmed, "/" | "." | ".." | "~")
}

fn to_sftp_entry(name: String, path: String, meta: &FileAttributes) -> SftpEntry {
    SftpEntry {
        permissions: permission_string(meta.permissions),
        is_dir: meta.is_dir() && !meta.is_symlink(),
        is_symlink: meta.is_symlink(),
        size: meta.size.unwrap_or(0),
        modified_at: mtime_timestamp(meta),
        owner: meta.user.clone().unwrap_or_else(|| {
            meta.uid
                .map_or_else(|| "-".to_owned(), |uid| uid.to_string())
        }),
        group: meta.group.clone().unwrap_or_else(|| {
            meta.gid
                .map_or_else(|| "-".to_owned(), |gid| gid.to_string())
        }),
        name,
        path,
    }
}

fn mtime_timestamp(meta: &FileAttributes) -> Option<UtcTimestamp> {
    let mtime = meta.mtime?;
    let datetime = OffsetDateTime::from_unix_timestamp(i64::from(mtime)).ok()?;
    let formatted = datetime.format(&Rfc3339).ok()?;
    Some(UtcTimestamp::new(formatted))
}

/// 远端路径一律是 POSIX 语义，手写 `/` 拼接；绝不能用 `std::path`——
/// 在 Windows 上它会产出 `\` 分隔的本地风格路径。
pub(crate) fn posix_join(base: &str, name: &str) -> String {
    if base.is_empty() {
        return name.to_owned();
    }
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

/// Returns the parent of an absolute POSIX path; the root keeps itself.
pub(crate) fn posix_parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_owned();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_owned(),
        Some(index) => trimmed[..index].to_owned(),
        None => "/".to_owned(),
    }
}

/// Returns the last component of a POSIX path.
pub(crate) fn posix_file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    match trimmed.rfind('/') {
        Some(index) => &trimmed[index + 1..],
        None => trimmed,
    }
}

/// Expands a leading `~` against the home directory when one is known.
fn expand_tilde(path: &str, home: Option<&str>) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return home.unwrap_or(".").to_owned();
    }
    let Some(home) = home else {
        return trimmed.to_owned();
    };
    if trimmed == "~" {
        return home.to_owned();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return posix_join(home, rest);
    }
    trimmed.to_owned()
}

/// A hidden temporary sibling used by the safe-write path.
fn temporary_sibling(path: &str) -> String {
    let parent = posix_parent(path);
    let name = posix_file_name(path);
    let nonce = Uuid::new_v4().simple().to_string();
    posix_join(&parent, &format!(".{name}.{}.pc-tmp", &nonce[..8]))
}

/// Renders a mode word as the familiar `ls -l` string, e.g. `drwxr-xr-x`.
/// Unknown modes come back as ten dashes rather than a guess.
pub(crate) fn permission_string(mode: Option<u32>) -> String {
    let Some(mode) = mode else {
        return "----------".to_owned();
    };
    let kind = match mode & 0o170000 {
        0o140000 => 's',
        0o120000 => 'l',
        0o100000 => '-',
        0o060000 => 'b',
        0o040000 => 'd',
        0o020000 => 'c',
        0o010000 => 'p',
        _ => '-',
    };
    let mut result = String::with_capacity(10);
    result.push(kind);

    let triplet = |shift: u32| {
        let bits = (mode >> shift) & 0o7;
        [
            if bits & 0o4 != 0 { 'r' } else { '-' },
            if bits & 0o2 != 0 { 'w' } else { '-' },
            if bits & 0o1 != 0 { 'x' } else { '-' },
        ]
    };

    let [owner_read, owner_write, mut owner_exec] = triplet(6);
    let [group_read, group_write, mut group_exec] = triplet(3);
    let [other_read, other_write, mut other_exec] = triplet(0);

    // setuid/setgid/sticky 占用执行位的展示：有执行权限用小写，没有用大写。
    if mode & 0o4000 != 0 {
        owner_exec = if owner_exec == 'x' { 's' } else { 'S' };
    }
    if mode & 0o2000 != 0 {
        group_exec = if group_exec == 'x' { 's' } else { 'S' };
    }
    if mode & 0o1000 != 0 {
        other_exec = if other_exec == 'x' { 't' } else { 'T' };
    }

    for character in [
        owner_read,
        owner_write,
        owner_exec,
        group_read,
        group_write,
        group_exec,
        other_read,
        other_write,
        other_exec,
    ] {
        result.push(character);
    }
    result
}

fn publish_session(inner: &ManagerInner, shared: &SessionShared) {
    inner.events.publish(DomainEvent::SftpSessionChanged {
        session: shared.snapshot(),
    });
}

fn update_session(
    inner: &ManagerInner,
    shared: &SessionShared,
    apply: impl FnOnce(&mut SftpSessionInfo),
) {
    let session = {
        let mut info = lock(&shared.info);
        apply(&mut info);
        info.clone()
    };
    inner
        .events
        .publish(DomainEvent::SftpSessionChanged { session });
}

fn fail_session(inner: &ManagerInner, shared: &SessionShared, reason: String) {
    warn!(reason = %reason, "SFTP session failed");
    update_session(inner, shared, |info| {
        info.state = SshSessionState::Failed;
        info.error = Some(reason.clone());
        info.ended_at = Some(utc_now());
    });
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    #[test]
    fn huge_listings_are_trimmed_to_the_reply_budget() {
        let mut entries: Vec<SftpEntry> = (0..20_000)
            .map(|index| SftpEntry {
                name: format!("session-cache-{index:06}.json"),
                path: format!("/var/lib/app/cache/session-cache-{index:06}.json"),
                is_dir: false,
                is_symlink: false,
                size: 4_096,
                modified_at: None,
                permissions: "-rw-r--r--".to_owned(),
                owner: "www-data".to_owned(),
                group: "www-data".to_owned(),
            })
            .collect();
        let omitted = super::fit_listing(&mut entries, super::LISTING_REPLY_BYTE_LIMIT);
        assert!(omitted > 0);
        assert_eq!(entries.len() + omitted as usize, 20_000);
        assert!(serde_json::to_vec(&entries).unwrap().len() <= super::LISTING_REPLY_BYTE_LIMIT);
        assert_eq!(entries[0].name, "session-cache-000000.json");

        let mut small = entries[..3].to_vec();
        assert_eq!(
            super::fit_listing(&mut small, super::LISTING_REPLY_BYTE_LIMIT),
            0
        );
        assert_eq!(small.len(), 3);
    }

    use super::*;

    #[test]
    fn posix_join_handles_roots_and_trailing_slashes() {
        assert_eq!(posix_join("/", "etc"), "/etc");
        assert_eq!(posix_join("/var/www", "html"), "/var/www/html");
        assert_eq!(posix_join("/var/www/", "html"), "/var/www/html");
        assert_eq!(posix_join("", "relative"), "relative");
    }

    #[test]
    fn posix_parent_walks_up_to_the_root_and_stops() {
        assert_eq!(posix_parent("/var/www/html"), "/var/www");
        assert_eq!(posix_parent("/var/www/"), "/var");
        assert_eq!(posix_parent("/etc"), "/");
        assert_eq!(posix_parent("/"), "/");
        assert_eq!(posix_parent(""), "/");
        assert_eq!(posix_parent("relative"), "/");
    }

    #[test]
    fn posix_file_name_returns_the_last_component() {
        assert_eq!(posix_file_name("/var/www/html"), "html");
        assert_eq!(posix_file_name("/etc/"), "etc");
        assert_eq!(posix_file_name("/"), "/");
        assert_eq!(posix_file_name("name.txt"), "name.txt");
    }

    #[test]
    fn expand_tilde_uses_the_home_directory() {
        assert_eq!(expand_tilde("~", Some("/home/deploy")), "/home/deploy");
        assert_eq!(
            expand_tilde("~/logs/app", Some("/home/deploy")),
            "/home/deploy/logs/app"
        );
        assert_eq!(expand_tilde("/absolute", Some("/home/deploy")), "/absolute");
        // `~user` 形式不做展开，交给服务器 canonicalize 决定。
        assert_eq!(expand_tilde("~other", Some("/home/deploy")), "~other");
        assert_eq!(expand_tilde("", Some("/home/deploy")), "/home/deploy");
        assert_eq!(expand_tilde("~", None), "~");
    }

    #[test]
    fn temporary_sibling_stays_in_the_same_directory() {
        let temporary = temporary_sibling("/var/www/index.html");
        assert!(temporary.starts_with("/var/www/.index.html."));
        assert!(temporary.ends_with(".pc-tmp"));
        assert_ne!(temporary_sibling("/a/b"), temporary_sibling("/a/b"));
    }

    #[test]
    fn permission_string_renders_common_modes() {
        assert_eq!(permission_string(Some(0o100644)), "-rw-r--r--");
        assert_eq!(permission_string(Some(0o100755)), "-rwxr-xr-x");
        assert_eq!(permission_string(Some(0o040755)), "drwxr-xr-x");
        assert_eq!(permission_string(Some(0o120777)), "lrwxrwxrwx");
        assert_eq!(permission_string(Some(0o100000)), "----------");
        assert_eq!(permission_string(None), "----------");
    }

    #[test]
    fn validate_entry_name_rejects_escapes_and_empty() {
        assert_eq!(validate_entry_name("notes.txt").unwrap(), "notes.txt");
        assert_eq!(validate_entry_name("  notes.txt  ").unwrap(), "notes.txt");
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("   ").is_err());
        assert!(validate_entry_name(".").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("a\\b").is_err());
        assert!(validate_entry_name("a\0b").is_err());
    }

    #[test]
    fn rm_refuses_the_filesystem_root_and_relative_sentinels() {
        assert!(is_forbidden_rm_target("/"));
        assert!(is_forbidden_rm_target("///"));
        assert!(is_forbidden_rm_target(""));
        assert!(is_forbidden_rm_target("."));
        assert!(is_forbidden_rm_target(".."));
        assert!(is_forbidden_rm_target("~"));
        assert!(!is_forbidden_rm_target("/root"));
        assert!(!is_forbidden_rm_target("/tmp/app"));
    }

    #[test]
    fn permission_string_renders_special_bits() {
        // setuid + 执行位 → s；无执行位 → S。
        assert_eq!(permission_string(Some(0o104755)), "-rwsr-xr-x");
        assert_eq!(permission_string(Some(0o104655)), "-rwSr-xr-x");
        // setgid。
        assert_eq!(permission_string(Some(0o102755)), "-rwxr-sr-x");
        // sticky 目录（如 /tmp）。
        assert_eq!(permission_string(Some(0o041777)), "drwxrwxrwt");
        assert_eq!(permission_string(Some(0o041776)), "drwxrwxrwT");
        // 设备与管道的类型字符。
        assert_eq!(permission_string(Some(0o020666)), "crw-rw-rw-");
        assert_eq!(permission_string(Some(0o060660)), "brw-rw----");
        assert_eq!(permission_string(Some(0o010644)), "prw-r--r--");
        assert_eq!(permission_string(Some(0o140755)), "srwxr-xr-x");
    }
}
