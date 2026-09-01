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
    DomainEvent, Host, HostConnection, HostId, HostMonitorSnapshot, HostProcess, RemotePathEntry,
    SshAuthMethod, SshDataChunk, SshSessionId, SshSessionInfo, SshSessionState,
    TerminalHistoryEntry, TerminalHistoryKind,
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
    POSIX_CONNECTIONS, POSIX_PROCESSES, parse_connections, parse_path_listing, parse_pcm1,
    posix_list_paths_command,
};
use crate::ssh::connect::{TrustOnFirstUse, authenticate, connect_with_retry};
use crate::ssh::exec::exec_command;
use crate::ssh::input::{InputLineParser, path_from_cd};
use crate::ssh::monitor;
use crate::ssh::scrollback::ScrollbackBuffer;
use crate::ssh::secret::HostSecretStore;
use crate::ssh::{SshError, SshResult};
use crate::storage::{HostRepository, SshKnownHostRepository, TerminalHistoryRepository};

/// Encoded scrollback retained per session for re-attachment.
const SCROLLBACK_LIMIT_BYTES: usize = 2 * 1024 * 1024;
/// Output younger than this is held back so bursts become one chunk.
const OUTPUT_FLUSH_INTERVAL: Duration = Duration::from_millis(8);
/// Output larger than this is flushed immediately.
const OUTPUT_FLUSH_BYTES: usize = 32 * 1024;
/// Encoded payload budget for one `ssh.attach` reply, far below the frame cap.
const ATTACH_REPLY_BASE64_LIMIT: usize = 512 * 1024;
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
}

struct ManagerInner {
    sessions: Mutex<HashMap<SshSessionId, SessionEntry>>,
    snapshots: Arc<Mutex<HashMap<SshSessionId, HostMonitorSnapshot>>>,
    hosts: HostRepository,
    known_hosts: SshKnownHostRepository,
    secrets: HostSecretStore,
    history: TerminalHistoryRepository,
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

        let secret = self.inner.secrets.get(host_id).await?;
        if host.auth_method == SshAuthMethod::Password && secret.is_none() {
            return Err(SshError::MissingSecret);
        }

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
            },
        );
        Ok(info)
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
        let (chunks, more) = scrollback.chunks_after(after_seq, ATTACH_REPLY_BASE64_LIMIT);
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

    pub(crate) async fn processes(&self, session_id: &SshSessionId) -> SshResult<Vec<HostProcess>> {
        let handle = self.live_handle(session_id)?;
        let output = exec_command(
            handle.as_ref(),
            "sh -s",
            Some(POSIX_PROCESSES.as_bytes()),
            Duration::from_secs(10),
        )
        .await
        .map_err(SshError::Remote)?;
        let mut text = String::from("PCM1\n");
        text.push_str(&output.stdout_text());
        Ok(parse_pcm1(&text).processes)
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
        let handle = self.live_handle(session_id)?;
        let signal = match signal {
            Some(value) if value.eq_ignore_ascii_case("KILL") => "KILL",
            _ => "TERM",
        };
        let command = format!("kill -s {signal} {pid}");
        let output = exec_command(handle.as_ref(), &command, None, Duration::from_secs(5))
            .await
            .map_err(SshError::Remote)?;
        if output.status != 0 {
            let reason = String::from_utf8_lossy(&output.stderr);
            return Err(SshError::Remote(if reason.trim().is_empty() {
                format!("kill {pid} failed with status {}", output.status)
            } else {
                reason.trim().to_owned()
            }));
        }
        Ok(())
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
        Ok(parse_path_listing(&output.stdout_text()))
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

fn fail_session(inner: &ManagerInner, shared: &SessionShared, reason: String) {
    warn!(reason = %reason, "SSH session failed");
    update_session(inner, shared, |info| {
        info.state = SshSessionState::Failed;
        info.error = Some(reason.clone());
        info.ended_at = Some(utc_now());
    });
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
