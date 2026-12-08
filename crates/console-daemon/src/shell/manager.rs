//! Daemon-owned local PTY consoles.
//!
//! Same contract as SSH sessions: the WebView can close and come back, then
//! replay missed output from the scrollback buffer via `shell.attach`.

use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    DomainEvent, ShellDataChunk, ShellSessionId, ShellSessionInfo, SshSessionState,
};
use portable_pty::{CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem};
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::clock::utc_now;
use crate::events::DomainEventBus;
use crate::shell::scrollback::ScrollbackBuffer;
use crate::shell::{ShellError, ShellResult};

const SCROLLBACK_LIMIT_BYTES: usize = 2 * 1024 * 1024;
/// What an ended console keeps: enough for the last screens and the error that
/// ended it, without holding the full buffer until the tab is dismissed.
const ENDED_SCROLLBACK_LIMIT_BYTES: usize = 128 * 1024;
const OUTPUT_FLUSH_INTERVAL: Duration = Duration::from_millis(8);
const OUTPUT_FLUSH_BYTES: usize = 32 * 1024;
/// Serialized size budget for the chunks of one attach page. Half the IPC
/// frame limit leaves ample room for the session snapshot and the envelope.
const ATTACH_REPLY_BYTE_LIMIT: usize = console_proto::MAX_FRAME_BYTES / 2;
const INPUT_QUEUE_CAPACITY: usize = 256;
const INPUT_SEND_TIMEOUT: Duration = Duration::from_secs(2);
const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

enum SessionInput {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close,
}

struct SessionShared {
    info: Mutex<ShellSessionInfo>,
    scrollback: Mutex<ScrollbackBuffer>,
}

impl SessionShared {
    fn snapshot(&self) -> ShellSessionInfo {
        lock(&self.info).clone()
    }
}

struct SessionEntry {
    shared: Arc<SessionShared>,
    input: mpsc::Sender<SessionInput>,
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
}

struct ManagerInner {
    sessions: Mutex<HashMap<ShellSessionId, SessionEntry>>,
    events: DomainEventBus,
}

#[derive(Clone)]
pub(crate) struct ShellSessionManager {
    inner: Arc<ManagerInner>,
}

impl ShellSessionManager {
    pub(crate) fn new(events: DomainEventBus) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                sessions: Mutex::new(HashMap::new()),
                events,
            }),
        }
    }

    pub(crate) fn open(
        &self,
        cols: u16,
        rows: u16,
        cwd: Option<String>,
    ) -> ShellResult<ShellSessionInfo> {
        let cwd = resolve_cwd(cwd.as_deref())?;
        let (program, args, title) = default_shell();
        let session_id = ShellSessionId::new(Uuid::new_v4().to_string());
        let info = ShellSessionInfo {
            id: session_id.clone(),
            title,
            shell: program.clone(),
            cwd: cwd.display().to_string(),
            state: SshSessionState::Connecting,
            started_at: utc_now(),
            ended_at: None,
            error: None,
            last_seq: 0,
        };
        let shared = Arc::new(SessionShared {
            info: Mutex::new(info.clone()),
            scrollback: Mutex::new(ScrollbackBuffer::new(SCROLLBACK_LIMIT_BYTES)),
        });
        let (input_tx, input_rx) = mpsc::channel(INPUT_QUEUE_CAPACITY);
        self.inner.events.publish(DomainEvent::ShellSessionChanged {
            session: info.clone(),
        });

        let task = tokio::spawn(run_session(
            Arc::clone(&self.inner),
            Arc::clone(&shared),
            program,
            args,
            cwd,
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
            },
        );
        Ok(info)
    }

    pub(crate) async fn write(
        &self,
        session_id: &ShellSessionId,
        data: Vec<u8>,
    ) -> ShellResult<()> {
        let sender = self.active_input(session_id)?;
        match timeout(INPUT_SEND_TIMEOUT, sender.send(SessionInput::Data(data))).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(ShellError::SessionNotActive(session_id.clone())),
            Err(_) => Err(ShellError::Busy),
        }
    }

    pub(crate) async fn resize(
        &self,
        session_id: &ShellSessionId,
        cols: u16,
        rows: u16,
    ) -> ShellResult<()> {
        let sender = self.active_input(session_id)?;
        match timeout(
            INPUT_SEND_TIMEOUT,
            sender.send(SessionInput::Resize { cols, rows }),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(ShellError::SessionNotActive(session_id.clone())),
            Err(_) => Err(ShellError::Busy),
        }
    }

    pub(crate) async fn close(&self, session_id: &ShellSessionId) -> ShellResult<()> {
        let entry = lock(&self.inner.sessions)
            .remove(session_id)
            .ok_or_else(|| ShellError::SessionNotFound(session_id.clone()))?;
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

    pub(crate) fn rename(
        &self,
        session_id: &ShellSessionId,
        title: String,
    ) -> ShellResult<ShellSessionInfo> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| ShellError::SessionNotFound(session_id.clone()))?;
        let session = {
            let mut info = lock(&entry.shared.info);
            info.title = title;
            info.clone()
        };
        self.inner.events.publish(DomainEvent::ShellSessionChanged {
            session: session.clone(),
        });
        Ok(session)
    }

    pub(crate) fn list(&self) -> Vec<ShellSessionInfo> {
        let mut sessions: Vec<ShellSessionInfo> = lock(&self.inner.sessions)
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

    pub(crate) fn attach(
        &self,
        session_id: &ShellSessionId,
        after_seq: Option<u64>,
    ) -> ShellResult<(ShellSessionInfo, Vec<ShellDataChunk>, Option<u64>, bool)> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| ShellError::SessionNotFound(session_id.clone()))?;
        let scrollback = lock(&entry.shared.scrollback);
        let (chunks, more) = scrollback.chunks_after(after_seq, ATTACH_REPLY_BYTE_LIMIT);
        let first_available = scrollback.first_available_seq();
        Ok((entry.shared.snapshot(), chunks, first_available, more))
    }

    pub(crate) async fn shutdown(&self) {
        let entries: Vec<SessionEntry> = lock(&self.inner.sessions)
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        if entries.is_empty() {
            return;
        }
        info!(
            count = entries.len(),
            "closing local shell sessions for shutdown"
        );
        for entry in &entries {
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
            warn!("aborting local shell sessions that exceeded the shutdown timeout");
            for task in &tasks {
                task.abort();
            }
        }
    }

    fn active_input(&self, session_id: &ShellSessionId) -> ShellResult<mpsc::Sender<SessionInput>> {
        let sessions = lock(&self.inner.sessions);
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| ShellError::SessionNotFound(session_id.clone()))?;
        if !entry.shared.snapshot().state.is_active() {
            return Err(ShellError::SessionNotActive(session_id.clone()));
        }
        Ok(entry.input.clone())
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_session(
    inner: Arc<ManagerInner>,
    shared: Arc<SessionShared>,
    program: String,
    args: Vec<String>,
    cwd: PathBuf,
    input_rx: mpsc::Receiver<SessionInput>,
    cols: u16,
    rows: u16,
) {
    let session_id = shared.snapshot().id;
    let spawn_started = Instant::now();
    let spawned =
        tokio::task::spawn_blocking(move || spawn_pty(&program, &args, &cwd, cols, rows)).await;
    debug!(
        session = %session_id,
        elapsed_ms = spawn_started.elapsed().as_millis(),
        "local PTY process started"
    );

    let pty = match spawned {
        Ok(Ok(pty)) => pty,
        Ok(Err(error)) => {
            fail_session(&inner, &shared, error.to_string());
            return;
        }
        Err(error) => {
            fail_session(
                &inner,
                &shared,
                format!("failed to spawn the PTY worker: {error}"),
            );
            return;
        }
    };

    update_session(&inner, &shared, |info| {
        info.state = SshSessionState::Connected;
        info.error = None;
    });

    let end = pump(&inner, &shared, &session_id, pty, input_rx).await;
    lock(&shared.scrollback).shrink_to(ENDED_SCROLLBACK_LIMIT_BYTES);
    match end {
        PumpEnd::Closed => update_session(&inner, &shared, |info| {
            info.state = SshSessionState::Closed;
            info.ended_at = Some(utc_now());
        }),
        PumpEnd::Failed(reason) => update_session(&inner, &shared, |info| {
            info.state = SshSessionState::Failed;
            info.error = Some(reason);
            info.ended_at = Some(utc_now());
        }),
    }
    debug!(session = %session_id, "local shell session ended");
}

type SharedChild = Arc<Mutex<Box<dyn portable_pty::Child + Send + Sync>>>;

struct LivePty {
    master: Box<dyn MasterPty + Send>,
    writer: Mutex<Box<dyn Write + Send>>,
    output: mpsc::Receiver<Vec<u8>>,
    child: SharedChild,
}

impl Drop for LivePty {
    /// Kills the shell and collects its exit status.
    ///
    /// On Unix a child that is killed but never waited on stays in the process
    /// table as a zombie for as long as its parent lives, and the daemon lives
    /// for weeks. Doing it here rather than at the end of `pump` also covers
    /// the session being aborted for overrunning the close timeout. The wait
    /// blocks, so it is handed to a blocking thread.
    fn drop(&mut self) {
        let child = Arc::clone(&self.child);
        let reap = move || {
            let mut child = lock(&child);
            let _ = child.kill();
            let _ = child.wait();
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(reap)),
            // No runtime during teardown; a short blocking wait is acceptable.
            Err(_) => reap(),
        }
    }
}

fn spawn_pty(
    program: &str,
    args: &[String],
    cwd: &Path,
    cols: u16,
    rows: u16,
) -> ShellResult<LivePty> {
    let system = NativePtySystem::default();
    let pair = system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| ShellError::Spawn(error.to_string()))?;

    // Reader and writer must be live before `spawn_command`. portable-pty 0.9
    // creates ConPTY with `PSEUDOCONSOLE_INHERIT_CURSOR`, so conhost writes
    // CSI 6n during setup and blocks the child until it reads a cursor report.
    // Starting those pipes after spawn left the session blank for the host
    // timeout (several seconds).
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| ShellError::Spawn(error.to_string()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| ShellError::Spawn(error.to_string()))?;

    let (output_tx, output_rx) = mpsc::channel(64);
    std::thread::Builder::new()
        .name("shell-pty-reader".to_owned())
        .spawn(move || {
            let mut buffer = [0_u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        if output_tx.blocking_send(buffer[..count].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|error| ShellError::Spawn(error.to_string()))?;

    #[cfg(windows)]
    let writer = {
        let mut writer = writer;
        acknowledge_conpty_inherit_cursor(&mut writer);
        writer
    };

    let mut command = CommandBuilder::new(program);
    for arg in args {
        command.arg(arg);
    }
    command.cwd(cwd);
    // GUI-hosted PTY: inherit may carry NO_COLOR/TERM=dumb from the agent/IDE
    // launcher. Strip those and force colour so CLIs (Grok, etc.) match a normal
    // terminal. SSH sessions do not inherit this process env on the remote side.
    command.env_remove("NO_COLOR");
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("FORCE_COLOR", "1");
    command.env("CLICOLOR_FORCE", "1");

    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| ShellError::Spawn(error.to_string()))?;
    drop(pair.slave);

    Ok(LivePty {
        master: pair.master,
        writer: Mutex::new(writer),
        output: output_rx,
        child: Arc::new(Mutex::new(child)),
    })
}

/// Unblocks ConPTY when `portable-pty` requests the inherited cursor.
///
/// A GUI console always starts at the origin, so `1;1` is the correct report.
#[cfg(windows)]
fn acknowledge_conpty_inherit_cursor(writer: &mut impl Write) {
    const CURSOR_POSITION_REPORT: &[u8] = b"\x1b[1;1R";
    if let Err(error) = writer
        .write_all(CURSOR_POSITION_REPORT)
        .and_then(|()| writer.flush())
    {
        debug!(%error, "failed to acknowledge ConPTY inherit-cursor query");
    }
}

enum PumpEnd {
    Closed,
    Failed(String),
}

async fn pump(
    inner: &ManagerInner,
    shared: &SessionShared,
    session_id: &ShellSessionId,
    mut pty: LivePty,
    mut input_rx: mpsc::Receiver<SessionInput>,
) -> PumpEnd {
    let mut pending: Vec<u8> = Vec::new();
    let mut flush_at: Option<Instant> = None;
    let mut closing = false;

    let end = loop {
        tokio::select! {
            input = input_rx.recv(), if !closing => {
                match input {
                    Some(SessionInput::Data(bytes)) => {
                        if let Err(error) = write_pty(&pty.writer, &bytes) {
                            break PumpEnd::Failed(format!("writing to the PTY failed: {error}"));
                        }
                    }
                    Some(SessionInput::Resize { cols, rows }) => {
                        if let Err(error) = pty.master.resize(PtySize {
                            rows,
                            cols,
                            pixel_width: 0,
                            pixel_height: 0,
                        }) {
                            debug!(%error, "PTY resize failed");
                        }
                    }
                    Some(SessionInput::Close) | None => {
                        closing = true;
                        let _ = lock(&pty.child).kill();
                    }
                }
            }
            output = pty.output.recv() => {
                match output {
                    Some(bytes) => pending.extend_from_slice(&bytes),
                    None => break PumpEnd::Closed,
                }
            }
            () = sleep_until(flush_at.unwrap_or_else(Instant::now)), if flush_at.is_some() => {
                emit_chunk(inner, shared, session_id, &mut pending);
                flush_at = None;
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
    // Dropping the PTY kills the shell and reaps it; see `LivePty::drop`.
    drop(pty);
    end
}

fn write_pty(writer: &Mutex<Box<dyn Write + Send>>, bytes: &[u8]) -> std::io::Result<()> {
    let mut guard = lock(writer);
    guard.write_all(bytes)?;
    guard.flush()
}

fn emit_chunk(
    inner: &ManagerInner,
    shared: &SessionShared,
    session_id: &ShellSessionId,
    pending: &mut Vec<u8>,
) {
    if pending.is_empty() {
        return;
    }
    let bytes = std::mem::take(pending);
    let seq = {
        let mut info = lock(&shared.info);
        info.last_seq += 1;
        info.last_seq
    };
    let chunk = ShellDataChunk {
        session_id: session_id.clone(),
        seq,
        data_base64: STANDARD.encode(&bytes),
    };
    lock(&shared.scrollback).push(chunk.clone());
    inner.events.publish(DomainEvent::ShellData { chunk });
}

fn update_session(
    inner: &ManagerInner,
    shared: &SessionShared,
    apply: impl FnOnce(&mut ShellSessionInfo),
) {
    let session = {
        let mut info = lock(&shared.info);
        apply(&mut info);
        info.clone()
    };
    inner
        .events
        .publish(DomainEvent::ShellSessionChanged { session });
}

fn fail_session(inner: &ManagerInner, shared: &SessionShared, reason: String) {
    warn!(reason = %reason, "local shell session failed");
    lock(&shared.scrollback).shrink_to(ENDED_SCROLLBACK_LIMIT_BYTES);
    update_session(inner, shared, |info| {
        info.state = SshSessionState::Failed;
        info.error = Some(reason);
        info.ended_at = Some(utc_now());
    });
}

fn default_shell() -> (String, Vec<String>, String) {
    #[cfg(windows)]
    {
        (
            windows_powershell_exe(),
            vec!["-NoLogo".to_owned()],
            "PowerShell".to_owned(),
        )
    }
    #[cfg(not(windows))]
    {
        let program = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_owned());
        let title = Path::new(&program)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("shell")
            .to_owned();
        (program, Vec::new(), title)
    }
}

/// Absolute `powershell.exe` so ConPTY does not walk a PATH that may contain
/// slow or unreachable entries before System32.
#[cfg(windows)]
fn windows_powershell_exe() -> String {
    let system_root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"));
    if let Some(root) = system_root {
        let candidate = PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    "powershell.exe".to_owned()
}

fn resolve_cwd(requested: Option<&str>) -> ShellResult<PathBuf> {
    if let Some(value) = requested.filter(|value| !value.trim().is_empty()) {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return Ok(path);
        }
        return Err(ShellError::InvalidCwd(value.to_owned()));
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    if home.is_dir() {
        Ok(home)
    } else {
        std::env::current_dir().map_err(|error| ShellError::InvalidCwd(error.to_string()))
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::DomainEventBus;

    #[cfg(windows)]
    #[test]
    fn inherit_cursor_report_is_origin() {
        let mut buf = Vec::new();
        acknowledge_conpty_inherit_cursor(&mut buf);
        assert_eq!(buf, b"\x1b[1;1R");
    }

    #[cfg(windows)]
    #[test]
    fn conpty_spawn_does_not_block_on_inherit_cursor() {
        let started = std::time::Instant::now();
        let pty = spawn_pty(
            "cmd.exe",
            &["/d".to_owned(), "/c".to_owned(), "echo ready".to_owned()],
            Path::new("."),
            80,
            24,
        )
        .expect("spawn");
        let elapsed = started.elapsed();
        drop(pty);
        assert!(
            elapsed < Duration::from_secs(2),
            "spawn_pty took {elapsed:?}; ConPTY is likely still waiting for inherit-cursor"
        );
    }

    #[cfg(windows)]
    #[test]
    fn powershell_prompt_arrives_after_cursor_report() {
        let started = std::time::Instant::now();
        let mut pty = spawn_pty(
            &windows_powershell_exe(),
            &["-NoLogo".to_owned()],
            Path::new("."),
            80,
            24,
        )
        .expect("spawn");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "PowerShell CreateProcess hung on ConPTY inherit-cursor: {:?}",
            started.elapsed()
        );

        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        let mut output = Vec::new();
        let mut answered = false;
        while std::time::Instant::now() < deadline {
            match pty.output.try_recv() {
                Ok(bytes) => {
                    if !answered && bytes.windows(4).any(|window| window == b"\x1b[6n") {
                        write_pty(&pty.writer, b"\x1b[1;1R").expect("cursor report");
                        answered = true;
                    }
                    output.extend_from_slice(&bytes);
                    if output.contains(&b'>') {
                        break;
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
        let elapsed = started.elapsed();
        drop(pty);
        let text = String::from_utf8_lossy(&output);
        assert!(
            text.contains('>') || text.contains("PS"),
            "no PowerShell prompt after {elapsed:?}: {text:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn local_pty_enables_color_env_and_passes_ansi() {
        let mut pty = spawn_pty(
            &windows_powershell_exe(),
            &[
                "-NoLogo".to_owned(),
                "-Command".to_owned(),
                concat!(
                    "Write-Output (\"TERM=$env:TERM|COLORTERM=$env:COLORTERM|",
                    "FORCE_COLOR=$env:FORCE_COLOR|CLICOLOR_FORCE=$env:CLICOLOR_FORCE|",
                    "NO_COLOR=$env:NO_COLOR\");",
                    "Write-Host -NoNewline \"$([char]27)[31mRED$([char]27)[0m\";",
                    "Start-Sleep -Milliseconds 200; exit 0"
                )
                .to_owned(),
            ],
            Path::new("."),
            120,
            30,
        )
        .expect("spawn");

        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut output = Vec::new();
        while std::time::Instant::now() < deadline {
            match pty.output.try_recv() {
                Ok(bytes) => {
                    output.extend_from_slice(&bytes);
                    let text = String::from_utf8_lossy(&output);
                    if text.contains("TERM=") && text.contains("RED") {
                        break;
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
        drop(pty);
        let text = String::from_utf8_lossy(&output);
        assert!(
            text.contains("TERM=xterm-256color"),
            "TERM missing/wrong: {text:?}"
        );
        assert!(
            text.contains("COLORTERM=truecolor"),
            "COLORTERM missing/wrong: {text:?}"
        );
        assert!(
            text.contains("FORCE_COLOR=1"),
            "FORCE_COLOR missing: {text:?}"
        );
        assert!(
            text.contains("CLICOLOR_FORCE=1"),
            "CLICOLOR_FORCE missing: {text:?}"
        );
        assert!(
            !text.contains("NO_COLOR=1"),
            "NO_COLOR should be unset for a GUI PTY: {text:?}"
        );
        let has_csi_red = output.windows(5).any(|window| window == b"\x1b[31m");
        assert!(
            has_csi_red,
            "ANSI red SGR missing from PTY output: {text:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_powershell_points_at_system32() {
        let path = PathBuf::from(windows_powershell_exe());
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("powershell.exe")
        );
        assert!(path.is_file(), "{}", path.display());
    }

    #[tokio::test]
    async fn rename_updates_the_tab_title() {
        let manager = ShellSessionManager::new(DomainEventBus::default());
        let opened = manager.open(80, 24, None).expect("open");
        let renamed = manager
            .rename(&opened.id, "构建机".to_owned())
            .expect("rename");
        assert_eq!(renamed.title, "构建机");
        assert_eq!(
            manager.list().first().map(|session| session.title.as_str()),
            Some("构建机")
        );
        manager.close(&opened.id).await.expect("close");
        manager.shutdown().await;
    }
}
