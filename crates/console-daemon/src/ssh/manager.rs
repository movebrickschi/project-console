//! Daemon-owned interactive SSH sessions.
//!
//! Sessions outlive GUI connections on purpose: the WebView can close and
//! reconnect while the SSH channel keeps running, then replay missed output
//! from the scrollback buffer via `ssh.attach`. Terminal output is coalesced
//! into sequenced chunks so the event pipeline's drop reporting (`ssh.gap`)
//! stays meaningful.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    DomainEvent, Host, HostConnection, HostContainerDetails, HostId, HostLogSource,
    HostMonitorSnapshot, HostProcess, HostProcessDetails, NotifyChannelId, ProcessWatch,
    ProcessWatchId, RemotePathEntry, SshAuthMethod, SshDataChunk, SshSessionId, SshSessionInfo,
    SshSessionState, TerminalHistoryEntry, TerminalHistoryKind,
};
use russh::{
    ChannelMsg, Disconnect,
    client::{self, Handle},
};
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::clock::utc_now;
use crate::events::DomainEventBus;
use crate::ssh::collector::{
    POSIX_CONNECTIONS, parse_connections, parse_path_listing, parse_pcm1, posix_list_paths_command,
    posix_processes_script,
};
use crate::ssh::connect::{TrustOnFirstUse, authenticate, connect_with_retry};
use crate::ssh::elevate::{SUDO_REJECTED_NOTICE, ScriptRunner, SudoCredential, sudo_prelude};
use crate::ssh::exec::{exec_command, posix_single_quote};
use crate::ssh::input::{InputLineParser, path_from_cd};
use crate::ssh::monitor;
use crate::ssh::process_watch::{
    DeploySpec, SyncEntry, WatchConf, deploy_script, is_windows_os, parse_action_output,
    parse_deploy_output, resolve_watch_target, sync_confs_script, undeploy_script, watch_conf_body,
    watch_hash,
};
use crate::ssh::scrollback::ScrollbackBuffer;
use crate::ssh::secret::{HostSecretStore, SecretKind};
use crate::ssh::{SshError, SshResult};
use crate::ssh::{process_inspect, process_kind};
use crate::storage::{
    HostRepository, NotifyChannelRepository, ProcessWatchRepository, SshKnownHostRepository,
    TerminalHistoryRepository, new_watch_id,
};

/// Encoded scrollback retained per session for re-attachment.
const SCROLLBACK_LIMIT_BYTES: usize = 2 * 1024 * 1024;
/// What an ended session keeps: enough for the last screens and the error that
/// ended it, without holding the full buffer until the tab is dismissed.
const ENDED_SCROLLBACK_LIMIT_BYTES: usize = 128 * 1024;
/// Output younger than this is held back so bursts become one chunk.
const OUTPUT_FLUSH_INTERVAL: Duration = Duration::from_millis(8);
/// Output larger than this is flushed immediately.
const OUTPUT_FLUSH_BYTES: usize = 32 * 1024;
/// Encoded payload budget for one `ssh.attach` reply, far below the frame cap.
/// Serialized size budget for the chunks of one attach page. Half the IPC
/// frame limit leaves ample room for the session snapshot and the envelope.
const ATTACH_REPLY_BYTE_LIMIT: usize = console_proto::MAX_FRAME_BYTES / 2;
/// Queued keystrokes and pastes per session.
const INPUT_QUEUE_CAPACITY: usize = 256;
/// How long a write may wait for queue space before reporting backpressure.
const INPUT_SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Overall budget for connecting, authenticating and opening the PTY.
const ESTABLISH_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a closing session waits for the server to confirm the channel end.
const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// How long daemon shutdown waits for sessions to end gracefully.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Marks a watch `last_error` written by the credential sync so a later
/// successful sync knows it may clear it.
const WATCH_SYNC_ERROR_PREFIX: &str = "webhook sync failed: ";

enum SessionInput {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close,
}

struct SessionShared {
    info: Arc<Mutex<SshSessionInfo>>,
    scrollback: Mutex<ScrollbackBuffer>,
}

impl SessionShared {
    fn snapshot(&self) -> SshSessionInfo {
        lock(self.info.as_ref()).clone()
    }
}

struct SessionEntry {
    shared: Arc<SessionShared>,
    input: mpsc::Sender<SessionInput>,
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
    monitor: Arc<Mutex<Option<JoinHandle<()>>>>,
    handle: Arc<Mutex<Option<Arc<Handle<TrustOnFirstUse>>>>>,
    /// The host's sudo password for the scripts this session runs.
    sudo: Arc<SudoCredential>,
}

struct ManagerInner {
    sessions: Mutex<HashMap<SshSessionId, SessionEntry>>,
    snapshots: Arc<Mutex<HashMap<SshSessionId, HostMonitorSnapshot>>>,
    hosts: HostRepository,
    known_hosts: SshKnownHostRepository,
    secrets: HostSecretStore,
    history: TerminalHistoryRepository,
    channels: NotifyChannelRepository,
    watches: ProcessWatchRepository,
    events: DomainEventBus,
}

/// Owns every interactive SSH session in the daemon.
#[derive(Clone)]
pub(crate) struct SshSessionManager {
    inner: Arc<ManagerInner>,
}

impl SshSessionManager {
    pub(crate) fn new(
        hosts: HostRepository,
        known_hosts: SshKnownHostRepository,
        secrets: HostSecretStore,
        history: TerminalHistoryRepository,
        channels: NotifyChannelRepository,
        watches: ProcessWatchRepository,
        events: DomainEventBus,
    ) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                sessions: Mutex::new(HashMap::new()),
                snapshots: Arc::new(Mutex::new(HashMap::new())),
                hosts,
                known_hosts,
                secrets,
                history,
                channels,
                watches,
                events,
            }),
        }
    }

    /// Starts a new session for a registered host and returns its snapshot
    /// while the connection is still being established.
    pub(crate) async fn open(
        &self,
        host_id: &HostId,
        cols: u16,
        rows: u16,
    ) -> SshResult<SshSessionInfo> {
        let host = self
            .inner
            .hosts
            .get(host_id)
            .await?
            .ok_or_else(|| SshError::HostNotFound(host_id.clone()))?;

        let secret = self.inner.secrets.get(host_id, SecretKind::Login).await?;
        if host.auth_method == SshAuthMethod::Password && secret.is_none() {
            return Err(SshError::MissingSecret);
        }
        let sudo = Arc::new(SudoCredential::new(self.stored_sudo_secret(&host).await?));

        let session_id = SshSessionId::new(Uuid::new_v4().to_string());
        let info = SshSessionInfo {
            id: session_id.clone(),
            host_id: host.id.clone(),
            host_name: host.name.clone(),
            address: host.address.clone(),
            port: host.port,
            username: host.username.clone(),
            state: SshSessionState::Connecting,
            started_at: utc_now(),
            ended_at: None,
            error: None,
            last_seq: 0,
        };
        let shared = Arc::new(SessionShared {
            info: Arc::new(Mutex::new(info.clone())),
            scrollback: Mutex::new(ScrollbackBuffer::new(SCROLLBACK_LIMIT_BYTES)),
        });
        let (input_tx, input_rx) = mpsc::channel(INPUT_QUEUE_CAPACITY);

        self.publish_session(&shared);

        let task = tokio::spawn(run_session(
            Arc::clone(&self.inner),
            Arc::clone(&shared),
            host,
            secret,
            input_rx,
            cols,
            rows,
        ));

        lock(&self.inner.sessions).insert(
            session_id,
            SessionEntry {
                shared,
                input: input_tx,
                task: Arc::new(Mutex::new(Some(task))),
                monitor: Arc::new(Mutex::new(None)),
                handle: Arc::new(Mutex::new(None)),
                sudo,
            },
        );
        Ok(info)
    }

    /// The host's sudo password from the credential store, when the row says
    /// one is there; the store is not consulted otherwise.
    async fn stored_sudo_secret(&self, host: &Host) -> SshResult<Option<String>> {
        if !host.has_sudo_secret {
            return Ok(None);
        }
        Ok(self.inner.secrets.get(&host.id, SecretKind::Sudo).await?)
    }

    /// Hands a host's current sudo password to its live sessions after the
    /// operator changed or removed it, so the fix takes effect on the next
    /// refresh rather than the next connection. A password the host had
    /// rejected is forgiven: the new one deserves its own attempt.
    pub(crate) async fn refresh_sudo_secret(&self, host_id: &HostId) -> SshResult<()> {
        let Some(host) = self.inner.hosts.get(host_id).await? else {
            return Ok(());
        };
        let credentials: Vec<Arc<SudoCredential>> = lock(&self.inner.sessions)
            .values()
            .filter(|entry| entry.shared.snapshot().host_id == *host_id)
            .map(|entry| Arc::clone(&entry.sudo))
            .collect();
        if credentials.is_empty() {
            return Ok(());
        }
        let secret = self.stored_sudo_secret(&host).await?;
        for credential in credentials {
            credential.replace(secret.clone());
        }
        Ok(())
    }

    /// Queues raw terminal input for an active session.
    pub(crate) async fn write(&self, session_id: &SshSessionId, data: Vec<u8>) -> SshResult<()> {
        let sender = self.active_input(session_id)?;
        match timeout(INPUT_SEND_TIMEOUT, sender.send(SessionInput::Data(data))).await {
            Ok(Ok(())) => Ok(()),
            // A closed queue means the session ended while the write waited.
            Ok(Err(_)) => Err(SshError::SessionNotActive(session_id.clone())),
            Err(_) => Err(SshError::Busy),
        }
    }

    /// Propagates a terminal size change to the remote PTY.
    pub(crate) async fn resize(
        &self,
        session_id: &SshSessionId,
        cols: u16,
        rows: u16,
    ) -> SshResult<()> {
        let sender = self.active_input(session_id)?;
        match timeout(
            INPUT_SEND_TIMEOUT,
            sender.send(SessionInput::Resize { cols, rows }),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(SshError::SessionNotActive(session_id.clone())),
            Err(_) => Err(SshError::Busy),
        }
    }

    /// Closes a session and forgets it. Active sessions are asked to end
    /// gracefully and force-aborted shortly after as a fallback.
    pub(crate) async fn close(&self, session_id: &SshSessionId) -> SshResult<()> {
        let entry = lock(&self.inner.sessions)
            .remove(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;

        if let Some(task) = lock(&entry.monitor).take() {
            task.abort();
        }
        lock(&entry.handle).take();
        monitor::drop_snapshot(&self.inner.snapshots, session_id);
        let _ = entry.input.try_send(SessionInput::Close);
        let task = Arc::clone(&entry.task);
        tokio::spawn(async move {
            tokio::time::sleep(CLOSE_DRAIN_TIMEOUT + Duration::from_secs(1)).await;
            if let Some(task) = lock(&task).take() {
                task.abort();
            }
        });
        Ok(())
    }

    /// Lists every session the daemon still knows about, oldest first.
    pub(crate) fn list(&self) -> Vec<SshSessionInfo> {
        let mut sessions: Vec<SshSessionInfo> = lock(&self.inner.sessions)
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

    /// Replays retained scrollback after a sequence watermark.
    pub(crate) fn attach(
        &self,
        session_id: &SshSessionId,
        after_seq: Option<u64>,
    ) -> SshResult<(SshSessionInfo, Vec<SshDataChunk>, Option<u64>, bool)> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;
        let scrollback = lock(&entry.shared.scrollback);
        let (chunks, more) = scrollback.chunks_after(after_seq, ATTACH_REPLY_BYTE_LIMIT);
        let first_available = scrollback.first_available_seq();
        Ok((entry.shared.snapshot(), chunks, first_available, more))
    }

    pub(crate) fn monitor(
        &self,
        session_id: &SshSessionId,
    ) -> SshResult<Option<HostMonitorSnapshot>> {
        self.require_session(session_id)?;
        Ok(monitor::latest_snapshot(&self.inner.snapshots, session_id))
    }

    /// Every process on the host, plus a note when the container runtime
    /// would not name its containers for the login user.
    pub(crate) async fn processes(
        &self,
        session_id: &SshSessionId,
    ) -> SshResult<(Vec<HostProcess>, Option<String>)> {
        let runner = self.runner(session_id)?;
        let output = runner
            .run(posix_processes_script, Duration::from_secs(15))
            .await
            .map_err(SshError::Remote)?;
        let mut text = String::from("PCM1\n");
        text.push_str(&output.stdout_text());
        let sample = parse_pcm1(&text);
        // Once the host has turned the stored password down, the reason the
        // runtime still refuses is that, whatever this refresh's attempt said.
        let notice = sample.runtime_notice.map(|notice| {
            if runner.sudo_rejected() {
                SUDO_REJECTED_NOTICE.to_owned()
            } else {
                notice
            }
        });
        Ok((sample.processes, notice))
    }

    pub(crate) async fn connections(
        &self,
        session_id: &SshSessionId,
    ) -> SshResult<Vec<HostConnection>> {
        let handle = self.live_handle(session_id)?;
        let output = exec_command(
            handle.as_ref(),
            "sh -s",
            Some(POSIX_CONNECTIONS.as_bytes()),
            Duration::from_secs(10),
        )
        .await
        .map_err(SshError::Remote)?;
        Ok(parse_connections(&output.stdout_text()))
    }

    pub(crate) async fn kill_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
        signal: Option<&str>,
    ) -> SshResult<()> {
        // `kill 0` would signal the script's own process group (sudo's, when
        // elevated), and PID 1 is init: neither is a process-level fix.
        if pid <= 1 {
            return Err(SshError::Validation(format!(
                "refusing to signal pid {pid}"
            )));
        }
        let runner = self.runner(session_id)?;
        let signal = match signal {
            Some(value) if value.eq_ignore_ascii_case("KILL") => "KILL",
            _ => "TERM",
        };
        let output = runner
            .run(
                |sudo| kill_script(pid, signal, sudo),
                Duration::from_secs(10),
            )
            .await
            .map_err(SshError::Remote)?;
        if output.status != 0 {
            if output.sudo_rejected() {
                return Err(SshError::Remote(SUDO_REJECTED_NOTICE.to_owned()));
            }
            let reason = output.stderr_text();
            return Err(SshError::Remote(if reason.trim().is_empty() {
                format!("kill {pid} failed with status {}", output.status)
            } else {
                reason.trim().to_owned()
            }));
        }
        Ok(())
    }

    pub(crate) async fn inspect_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
    ) -> SshResult<HostProcessDetails> {
        let runner = self.runner(session_id)?;
        let stub = HostProcess {
            pid,
            ppid: None,
            user: String::new(),
            cpu_percent_milli: 0,
            mem_percent_milli: 0,
            rss_bytes: 0,
            state: String::new(),
            etime_secs: None,
            command: String::new(),
            kind: "process".to_owned(),
            family: console_proto::ProcessFamily::Process,
            label: "进程".to_owned(),
            name: None,
            program: None,
            image: None,
            container_id: None,
            unit: None,
        };
        process_inspect::inspect_process(&runner, &stub)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn restart_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        process_inspect::restart_process(&runner, pid)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn inspect_container(
        &self,
        session_id: &SshSessionId,
        container_id: &str,
    ) -> SshResult<HostContainerDetails> {
        let runner = self.runner(session_id)?;
        let id = container_id.trim();
        if id.is_empty() {
            return Err(SshError::Remote("container id is empty".to_owned()));
        }
        let mut details = process_inspect::inspect_container(&runner, id)
            .await
            .map_err(SshError::Remote)?;
        let (items, _) = self.processes(session_id).await?;
        details.members = items
            .into_iter()
            .filter(|process| {
                process
                    .container_id
                    .as_deref()
                    .is_some_and(|member| process_kind::same_container_id(member, id))
            })
            .collect();
        if details.id.is_empty() {
            details.id = id.to_owned();
        }
        Ok(details)
    }

    pub(crate) async fn restart_container(
        &self,
        session_id: &SshSessionId,
        container_id: &str,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        let id = container_id.trim();
        if id.is_empty() {
            return Err(SshError::Remote("container id is empty".to_owned()));
        }
        process_inspect::restart_container(&runner, id)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn stop_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        process_inspect::stop_process(&runner, pid)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn reload_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        process_inspect::reload_process(&runner, pid)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn stop_container(
        &self,
        session_id: &SshSessionId,
        container_id: &str,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        let id = container_id.trim();
        if id.is_empty() {
            return Err(SshError::Remote("container id is empty".to_owned()));
        }
        process_inspect::stop_container(&runner, id)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn tail_log(
        &self,
        session_id: &SshSessionId,
        source: HostLogSource,
        target: &str,
        lines: u32,
    ) -> SshResult<String> {
        let runner = self.runner(session_id)?;
        process_inspect::tail_log(&runner, source, target, lines)
            .await
            .map_err(SshError::Remote)
    }

    pub(crate) async fn list_paths(
        &self,
        session_id: &SshSessionId,
        path: &str,
    ) -> SshResult<(String, Vec<RemotePathEntry>)> {
        let handle = self.live_handle(session_id)?;
        let script = posix_list_paths_command(path);
        let output = exec_command(
            handle.as_ref(),
            "sh -s",
            Some(script.as_bytes()),
            Duration::from_secs(8),
        )
        .await
        .map_err(SshError::Remote)?;
        parse_path_listing(&output.stdout_text()).map_err(|reason| {
            SshError::Remote(match reason.as_str() {
                "missing" => format!("{path} does not exist on the host"),
                other => format!("listing {path} failed: {other}"),
            })
        })
    }

    pub(crate) async fn history_list(
        &self,
        host_id: &HostId,
        kind: Option<TerminalHistoryKind>,
        query: Option<&str>,
        limit: u32,
    ) -> SshResult<Vec<TerminalHistoryEntry>> {
        Ok(self
            .inner
            .history
            .list(host_id, kind, query, if limit == 0 { 200 } else { limit })
            .await?)
    }

    pub(crate) async fn history_record(
        &self,
        host_id: &HostId,
        kind: TerminalHistoryKind,
        value: &str,
    ) -> SshResult<Option<TerminalHistoryEntry>> {
        Ok(self
            .inner
            .history
            .record(host_id, kind, value, utc_now())
            .await?)
    }

    pub(crate) async fn history_clear(
        &self,
        host_id: &HostId,
        kind: Option<TerminalHistoryKind>,
    ) -> SshResult<u32> {
        Ok(self.inner.history.clear(host_id, kind).await?)
    }

    pub(crate) async fn watch_process(
        &self,
        session_id: &SshSessionId,
        pid: u32,
        channel_id: &NotifyChannelId,
    ) -> SshResult<ProcessWatch> {
        let info = self.session_snapshot(session_id)?;
        if is_windows_os(
            monitor::latest_snapshot(&self.inner.snapshots, session_id)
                .as_ref()
                .and_then(|snapshot| snapshot.os.as_deref()),
        ) {
            return Err(SshError::Validation(
                "Windows hosts do not support process watches".to_owned(),
            ));
        }
        let details = self.inspect_process(session_id, pid).await?;
        let resolved = resolve_watch_target(&details).map_err(SshError::Validation)?;
        let channel = self.inner.channels.get(channel_id).await?.ok_or_else(|| {
            SshError::Validation("the selected notification channel is gone".to_owned())
        })?;
        let handle = self.live_handle(session_id)?;
        let script = deploy_script(&DeploySpec {
            resolved: resolved.clone(),
            scope: None,
            host_name: info.host_name.clone(),
            host_address: format!("{}:{}", info.address, info.port),
            channel_name: channel.name.clone(),
            webhook: channel.webhook_url.clone(),
            secret: channel.secret.clone(),
            send_test: true,
        });
        let output = exec_command(
            handle.as_ref(),
            "sh -s",
            Some(script.as_bytes()),
            Duration::from_secs(30),
        )
        .await
        .map_err(SshError::Remote)?;
        let deployed = parse_deploy_output(&output.stdout_text()).map_err(SshError::Remote)?;
        let now = utc_now();
        let existing = self
            .inner
            .watches
            .list_for_host(&info.host_id)
            .await?
            .into_iter()
            .find(|item| item.kind == resolved.kind && item.target == resolved.target);
        let last_error = deployed.warning();
        let watch = ProcessWatch {
            id: existing
                .as_ref()
                .map(|item| item.id.clone())
                .unwrap_or_else(new_watch_id),
            host_id: info.host_id,
            channel_id: channel.id,
            kind: resolved.kind,
            target: resolved.target,
            label: resolved.label,
            scope: deployed.scope,
            created_at: existing
                .as_ref()
                .map(|item| item.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
            last_error,
        };
        Ok(self.inner.watches.upsert(watch).await?)
    }

    pub(crate) async fn unwatch_process(
        &self,
        session_id: &SshSessionId,
        watch_id: &ProcessWatchId,
    ) -> SshResult<ProcessWatch> {
        let info = self.session_snapshot(session_id)?;
        let watch = self
            .inner
            .watches
            .get(watch_id)
            .await?
            .ok_or_else(|| SshError::Validation("process watch was not found".to_owned()))?;
        if watch.host_id != info.host_id {
            return Err(SshError::Validation(
                "process watch does not belong to this host".to_owned(),
            ));
        }
        let handle = self.live_handle(session_id)?;
        let hash = watch_hash(watch.kind, &watch.target);
        let script = undeploy_script(&hash);
        let output = exec_command(
            handle.as_ref(),
            "sh -s",
            Some(script.as_bytes()),
            Duration::from_secs(30),
        )
        .await
        .map_err(SshError::Remote)?;
        parse_action_output(&output.stdout_text(), "undeploy").map_err(SshError::Remote)?;
        if !self.inner.watches.delete(watch_id).await? {
            return Err(SshError::Validation(
                "process watch was not found".to_owned(),
            ));
        }
        Ok(watch)
    }

    pub(crate) async fn list_process_watches(
        &self,
        session_id: Option<&SshSessionId>,
        host_id: Option<&HostId>,
    ) -> SshResult<Vec<ProcessWatch>> {
        let host_id = match (session_id, host_id) {
            (Some(session_id), Some(expected)) => {
                let info = self.session_snapshot(session_id)?;
                if &info.host_id != expected {
                    return Err(SshError::Validation(
                        "session host does not match the requested host".to_owned(),
                    ));
                }
                info.host_id
            }
            (Some(session_id), None) => self.session_snapshot(session_id)?.host_id,
            (None, Some(host_id)) => host_id.clone(),
            (None, None) => {
                return Err(SshError::Validation(
                    "sessionId or hostId is required".to_owned(),
                ));
            }
        };
        Ok(self.inner.watches.list_for_host(&host_id).await?)
    }

    /// Tears down everything the daemon holds for a host that is being deleted:
    /// the watch deployments on the remote machine, then every terminal
    /// session to it.
    ///
    /// The deployments are cron jobs / user timers on the host itself, so the
    /// database row going away would otherwise leave them alerting forever.
    /// Removing them needs a live connection; without one the deletion is
    /// refused and the operator is told to connect first.
    pub(crate) async fn release_host(&self, host_id: &HostId) -> SshResult<()> {
        let watches = self.inner.watches.list_for_host(host_id).await?;
        if !watches.is_empty() {
            let handle = self.live_handle_for_host(host_id).ok_or_else(|| {
                SshError::Validation(
                    "this host still has process alerts deployed; open a terminal to it first so they can be removed"
                        .to_owned(),
                )
            })?;
            for watch in watches {
                let hash = watch_hash(watch.kind, &watch.target);
                let output = exec_command(
                    handle.as_ref(),
                    "sh -s",
                    Some(undeploy_script(&hash).as_bytes()),
                    Duration::from_secs(30),
                )
                .await
                .map_err(SshError::Remote)?;
                parse_action_output(&output.stdout_text(), "undeploy").map_err(SshError::Remote)?;
                self.inner.watches.delete(&watch.id).await?;
            }
        }
        let session_ids: Vec<SshSessionId> = lock(&self.inner.sessions)
            .iter()
            .filter(|(_, entry)| entry.shared.snapshot().host_id == *host_id)
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in session_ids {
            if let Err(error) = self.close(&session_id).await {
                warn!(%error, session = %session_id, "closing a session of a deleted host failed");
            }
        }
        Ok(())
    }

    fn live_handle_for_host(&self, host_id: &HostId) -> Option<Arc<Handle<TrustOnFirstUse>>> {
        let sessions = lock(&self.inner.sessions);
        sessions.values().find_map(|entry| {
            let info = entry.shared.snapshot();
            if info.host_id != *host_id || !info.state.is_active() {
                return None;
            }
            lock(&entry.handle).clone()
        })
    }

    /// Pushes every watch's config again to each host with a live session.
    ///
    /// Hosts that are offline pick the change up when they next connect; this
    /// covers the ones that are online now, so editing a channel takes effect
    /// without reconnecting. One sync per host, however many sessions it has.
    pub(crate) fn resync_watches_on_live_hosts(&self) {
        let mut by_host: HashMap<HostId, Arc<Handle<TrustOnFirstUse>>> = HashMap::new();
        {
            let sessions = lock(&self.inner.sessions);
            for entry in sessions.values() {
                let info = entry.shared.snapshot();
                if !info.state.is_active() || by_host.contains_key(&info.host_id) {
                    continue;
                }
                if let Some(handle) = lock(&entry.handle).clone() {
                    by_host.insert(info.host_id, handle);
                }
            }
        }
        for (host_id, handle) in by_host {
            let inner = Arc::clone(&self.inner);
            tokio::spawn(async move { sync_watch_env(&inner, &handle, &host_id).await });
        }
    }

    fn session_snapshot(&self, session_id: &SshSessionId) -> SshResult<SshSessionInfo> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;
        Ok(entry.shared.snapshot())
    }

    fn require_session(&self, session_id: &SshSessionId) -> SshResult<()> {
        let sessions = lock(&self.inner.sessions);
        if sessions.contains_key(session_id) {
            Ok(())
        } else {
            Err(SshError::SessionNotFound(session_id.clone()))
        }
    }

    fn live_handle(&self, session_id: &SshSessionId) -> SshResult<Arc<Handle<TrustOnFirstUse>>> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;
        if !entry.shared.snapshot().state.is_active() {
            return Err(SshError::SessionNotActive(session_id.clone()));
        }
        lock(&entry.handle)
            .clone()
            .ok_or_else(|| SshError::SessionNotActive(session_id.clone()))
    }

    /// The live connection together with the host's sudo password, for
    /// scripts that may need to act beyond the login user's own rights.
    fn runner(&self, session_id: &SshSessionId) -> SshResult<ScriptRunner> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;
        if !entry.shared.snapshot().state.is_active() {
            return Err(SshError::SessionNotActive(session_id.clone()));
        }
        let handle = lock(&entry.handle)
            .clone()
            .ok_or_else(|| SshError::SessionNotActive(session_id.clone()))?;
        Ok(ScriptRunner::new(handle, Arc::clone(&entry.sudo)))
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
        info!(count = entries.len(), "closing SSH sessions for shutdown");
        for entry in &entries {
            if let Some(task) = lock(&entry.monitor).take() {
                task.abort();
            }
            lock(&entry.handle).take();
            monitor::drop_snapshot(&self.inner.snapshots, &entry.shared.snapshot().id);
            let _ = entry.input.try_send(SessionInput::Close);
        }
        let tasks: Vec<JoinHandle<()>> = entries
            .iter()
            .filter_map(|entry| lock(&entry.task).take())
            .collect();
        let drain = async {
            for task in &tasks {
                while !task.is_finished() {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
        };
        if timeout(SHUTDOWN_TIMEOUT, drain).await.is_err() {
            warn!("aborting SSH sessions that exceeded the shutdown timeout");
            for task in &tasks {
                task.abort();
            }
        }
    }

    fn active_input(&self, session_id: &SshSessionId) -> SshResult<mpsc::Sender<SessionInput>> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| SshError::SessionNotFound(session_id.clone()))?;
        if !entry.shared.snapshot().state.is_active() {
            return Err(SshError::SessionNotActive(session_id.clone()));
        }
        Ok(entry.input.clone())
    }

    fn publish_session(&self, shared: &SessionShared) {
        self.inner.events.publish(DomainEvent::SshSessionChanged {
            session: shared.snapshot(),
        });
    }
}

/// One session from connect to teardown; owns the SSH handle and channel.
async fn run_session(
    inner: Arc<ManagerInner>,
    shared: Arc<SessionShared>,
    host: Host,
    secret: Option<String>,
    input_rx: mpsc::Receiver<SessionInput>,
    cols: u16,
    rows: u16,
) {
    let session_id = shared.snapshot().id;
    let established = timeout(
        ESTABLISH_TIMEOUT,
        establish(&inner, &host, secret, cols, rows),
    )
    .await;

    let (handle, channel) = match established {
        Ok(Ok(connection)) => connection,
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

    update_session(&inner, &shared, |info| {
        info.state = SshSessionState::Connected;
        info.error = None;
    });
    if let Err(error) = inner.hosts.touch_last_connected(&host.id, utc_now()).await {
        warn!(%error, "failed to record the host connection time");
    }

    let handle = Arc::new(handle);
    {
        let sessions = lock(&inner.sessions);
        if let Some(entry) = sessions.get(&session_id) {
            *lock(&entry.handle) = Some(Arc::clone(&handle));
            let task = tokio::spawn(monitor::run_monitor(
                Arc::clone(&handle),
                Arc::clone(&shared.info),
                inner.events.clone(),
                Arc::clone(&inner.snapshots),
            ));
            *lock(&entry.monitor) = Some(task);
        }
    }
    // Off the critical path: the terminal must not wait on a remote exec.
    tokio::spawn({
        let inner = Arc::clone(&inner);
        let handle = Arc::clone(&handle);
        let host_id = host.id.clone();
        async move { sync_watch_env(&inner, &handle, &host_id).await }
    });

    let end = pump(&inner, &shared, &session_id, channel, input_rx).await;

    {
        let sessions = lock(&inner.sessions);
        if let Some(entry) = sessions.get(&session_id) {
            if let Some(task) = lock(&entry.monitor).take() {
                task.abort();
            }
            lock(&entry.handle).take();
        }
    }
    monitor::drop_snapshot(&inner.snapshots, &session_id);

    let _ = handle
        .disconnect(Disconnect::ByApplication, "session closed", "en")
        .await;

    lock(&shared.scrollback).shrink_to(ENDED_SCROLLBACK_LIMIT_BYTES);
    match end {
        PumpEnd::Closed => update_session(&inner, &shared, |info| {
            info.state = SshSessionState::Closed;
            info.ended_at = Some(utc_now());
        }),
        PumpEnd::Failed(reason) => update_session(&inner, &shared, |info| {
            info.state = SshSessionState::Failed;
            info.error = Some(reason.clone());
            info.ended_at = Some(utc_now());
        }),
    }
    debug!(session = %session_id, "SSH session ended");
}

/// Connects, authenticates and opens an interactive shell channel.
async fn establish(
    inner: &ManagerInner,
    host: &Host,
    secret: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<(Handle<TrustOnFirstUse>, russh::Channel<client::Msg>), SshError> {
    let mut handle = connect_with_retry(&inner.known_hosts, host).await?;
    authenticate(&mut handle, host, secret).await?;

    let channel_failure = |error: russh::Error| {
        SshError::Connect(format!("opening the terminal channel failed: {error}"))
    };
    let channel = handle
        .channel_open_session()
        .await
        .map_err(channel_failure)?;
    channel
        .request_pty(
            false,
            "xterm-256color",
            u32::from(cols),
            u32::from(rows),
            0,
            0,
            &[],
        )
        .await
        .map_err(channel_failure)?;
    channel.request_shell(true).await.map_err(channel_failure)?;

    Ok((handle, channel))
}

enum PumpEnd {
    Closed,
    Failed(String),
}

/// Shuttles input and output until either side ends the channel.
async fn pump(
    inner: &ManagerInner,
    shared: &SessionShared,
    session_id: &SshSessionId,
    mut channel: russh::Channel<client::Msg>,
    mut input_rx: mpsc::Receiver<SessionInput>,
) -> PumpEnd {
    let mut pending: Vec<u8> = Vec::new();
    let mut flush_at: Option<Instant> = None;
    let mut close_deadline: Option<Instant> = None;
    let mut parser = InputLineParser::new();

    let end = loop {
        tokio::select! {
            input = input_rx.recv(), if close_deadline.is_none() => {
                match input {
                    Some(SessionInput::Data(bytes)) => {
                        for line in parser.push(&bytes) {
                            record_history(inner, shared, &line);
                        }
                        if let Err(error) = channel.data(&bytes[..]).await {
                            break PumpEnd::Failed(format!("writing to the channel failed: {error}"));
                        }
                    }
                    Some(SessionInput::Resize { cols, rows }) => {
                        if let Err(error) = channel
                            .window_change(u32::from(cols), u32::from(rows), 0, 0)
                            .await
                        {
                            debug!(%error, "window change failed");
                        }
                    }
                    Some(SessionInput::Close) | None => {
                        // Ask the server to end the channel, then keep reading
                        // until it confirms or the drain deadline passes.
                        let _ = channel.eof().await;
                        let _ = channel.close().await;
                        close_deadline = Some(Instant::now() + CLOSE_DRAIN_TIMEOUT);
                    }
                }
            }
            message = channel.wait() => {
                match message {
                    Some(ChannelMsg::Data { data }) => pending.extend_from_slice(&data),
                    Some(ChannelMsg::ExtendedData { data, .. }) => pending.extend_from_slice(&data),
                    Some(ChannelMsg::ExitStatus { .. }) | Some(ChannelMsg::ExitSignal { .. }) => {}
                    Some(ChannelMsg::Close) | None => break PumpEnd::Closed,
                    Some(_) => {}
                }
            }
            () = sleep_until(flush_at.unwrap_or_else(Instant::now)), if flush_at.is_some() => {
                emit_chunk(inner, shared, session_id, &mut pending);
                flush_at = None;
            }
            () = sleep_until(close_deadline.unwrap_or_else(Instant::now)), if close_deadline.is_some() => {
                break PumpEnd::Closed;
            }
        }

        if pending.len() >= OUTPUT_FLUSH_BYTES {
            emit_chunk(inner, shared, session_id, &mut pending);
            flush_at = None;
        } else if !pending.is_empty() && flush_at.is_none() {
            flush_at = Some(Instant::now() + OUTPUT_FLUSH_INTERVAL);
        }
    };

    emit_chunk(inner, shared, session_id, &mut pending);
    end
}

/// Sequences, stores and publishes buffered output as one chunk.
fn emit_chunk(
    inner: &ManagerInner,
    shared: &SessionShared,
    session_id: &SshSessionId,
    pending: &mut Vec<u8>,
) {
    if pending.is_empty() {
        return;
    }
    let bytes = std::mem::take(pending);
    let seq = {
        let mut info = lock(shared.info.as_ref());
        info.last_seq += 1;
        info.last_seq
    };
    let chunk = SshDataChunk {
        session_id: session_id.clone(),
        seq,
        data_base64: STANDARD.encode(&bytes),
    };
    lock(&shared.scrollback).push(chunk.clone());
    inner.events.publish(DomainEvent::SshData { chunk });
}

fn update_session(
    inner: &ManagerInner,
    shared: &SessionShared,
    apply: impl FnOnce(&mut SshSessionInfo),
) {
    let session = {
        let mut info = lock(shared.info.as_ref());
        apply(&mut info);
        info.clone()
    };
    inner
        .events
        .publish(DomainEvent::SshSessionChanged { session });
}

fn record_history(inner: &ManagerInner, shared: &SessionShared, line: &str) {
    let host_id = shared.snapshot().host_id;
    let history = inner.history.clone();
    let command = line.to_owned();
    tokio::spawn(async move {
        let _ = history
            .record(&host_id, TerminalHistoryKind::Command, &command, utc_now())
            .await;
        if let Some(path) = path_from_cd(&command) {
            let _ = history
                .record(&host_id, TerminalHistoryKind::Path, &path, utc_now())
                .await;
        }
    });
}

/// Pushes each watch's config again so channel edits made while the host was
/// offline — a rotated webhook, a renamed group — take effect.
async fn sync_watch_env(inner: &ManagerInner, handle: &Handle<TrustOnFirstUse>, host_id: &HostId) {
    let watches = match inner.watches.list_for_host(host_id).await {
        Ok(items) if !items.is_empty() => items,
        _ => return,
    };
    let host = match inner.hosts.get(host_id).await {
        Ok(Some(host)) => host,
        _ => return,
    };
    let channels = match inner.channels.list().await {
        Ok(channels) => channels,
        Err(error) => {
            warn!(%error, "failed to read notification channels for the watch sync");
            return;
        }
    };
    let mut entries = Vec::new();
    for watch in &watches {
        let Some(channel) = channels.iter().find(|item| item.id == watch.channel_id) else {
            continue;
        };
        entries.push(SyncEntry {
            hash: watch_hash(watch.kind, &watch.target),
            body: watch_conf_body(&WatchConf {
                kind: watch.kind,
                target: &watch.target,
                scope: watch.scope.as_deref(),
                label: &watch.label,
                host_name: &host.name,
                host_address: &format!("{}:{}", host.address, host.port),
                channel_name: &channel.name,
                webhook: &channel.webhook_url,
                secret: channel.secret.as_deref(),
            }),
        });
    }
    if entries.is_empty() {
        return;
    }
    let script = sync_confs_script(&entries);
    let output = exec_command(
        handle,
        "sh -s",
        Some(script.as_bytes()),
        Duration::from_secs(30),
    )
    .await;
    let error = match output {
        Ok(output) => parse_action_output(&output.stdout_text(), "sync").err(),
        Err(reason) => Some(reason),
    };
    let now = utc_now();
    match error {
        Some(reason) => {
            warn!(%reason, "failed to refresh remote watch configs");
            let message = format!("{WATCH_SYNC_ERROR_PREFIX}{reason}");
            for watch in watches {
                if let Err(error) = inner
                    .watches
                    .set_last_error(&watch.id, Some(message.clone()), now.clone())
                    .await
                {
                    warn!(%error, "failed to record watch sync error");
                }
            }
        }
        None => {
            // Only a previous sync failure is ours to clear; install warnings
            // (linger, cron) stay until the watch is re-enabled.
            for watch in watches.iter().filter(|watch| {
                watch
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.starts_with(WATCH_SYNC_ERROR_PREFIX))
            }) {
                if let Err(error) = inner
                    .watches
                    .set_last_error(&watch.id, None, now.clone())
                    .await
                {
                    warn!(%error, "failed to clear watch sync error");
                }
            }
        }
    }
}

/// Signals a process as the login user and, when that is refused, through
/// sudo: the processes worth ending from the console are usually root's.
/// Whatever the last attempt complained about becomes the error.
fn kill_script(pid: u32, signal: &str, sudo: Option<&str>) -> String {
    let prelude = sudo_prelude(sudo);
    let pid = posix_single_quote(&pid.to_string());
    format!(
        r#"
{prelude}
ctr kill -s {signal} {pid} && exit 0
cat "$pc_err" >&2
exit 1
"#
    )
}

fn fail_session(inner: &ManagerInner, shared: &SessionShared, reason: String) {
    warn!(reason = %reason, "SSH session failed");
    lock(&shared.scrollback).shrink_to(ENDED_SCROLLBACK_LIMIT_BYTES);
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
    use super::kill_script;
    use crate::ssh::elevate::sh_check::assert_parses;

    #[test]
    fn kill_goes_through_sudo_when_the_login_user_is_refused() {
        let script = kill_script(4242, "KILL", Some("pw"));
        assert!(
            script.contains("ctr kill -s KILL '4242' && exit 0"),
            "{script}"
        );
        // Whatever the last attempt complained about is the error shown.
        assert!(script.contains("cat \"$pc_err\" >&2"), "{script}");
        assert!(script.contains("PC_SUDO_PW='pw'"), "{script}");
        assert_parses("kill.sh", &script);
        assert_parses("kill-plain.sh", &kill_script(1, "TERM", None));
    }
}
