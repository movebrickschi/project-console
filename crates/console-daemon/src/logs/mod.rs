//! Bounded per-run log capture, rolling persistence, and authoritative tail reads.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use console_proto::{
    CommandId, DomainEvent, LogBatch, LogEntry, LogGap, LogRetentionSettings, LogStream, RunId,
    TailLogsResult,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{io::AsyncRead, io::AsyncReadExt, task};
use tracing::warn;

use crate::{clock::utc_now, events::DomainEventBus};

const MAX_LINE_BYTES: usize = 64 * 1024;
const MAX_DISK_RECORD_BYTES: usize = 512 * 1024;
/// Serialized budget for one `logs.tail` reply.
///
/// Entry counts alone do not bound the frame: 5 000 ANSI-coloured lines (every
/// ESC becomes a six-byte `\u001b` in JSON) easily pass the 1 MiB IPC frame
/// limit, and an oversized reply used to be dropped, leaving the caller waiting
/// for its full request timeout.
const TAIL_REPLY_BYTE_LIMIT: usize = 512 * 1024;
const MAX_RING_ENTRIES: usize = 2_048;
const MAX_RING_BYTES: usize = 4 * 1024 * 1024;
const WRITER_CHANNEL_CAPACITY: usize = 256;
const WRITER_BATCH_SIZE: usize = 128;
const WRITER_FLUSH_INTERVAL: Duration = Duration::from_millis(100);
const MAX_TAIL_LIMIT: u32 = 10_000;
const MIN_FILE_BYTES: u64 = 1_024;

const DEFAULT_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const DEFAULT_MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const DEFAULT_MAX_FILES_PER_COMMAND: u32 = 64;

pub(crate) type LogManagerResult<T> = Result<T, LogManagerError>;

#[derive(Debug, Error)]
pub(crate) enum LogManagerError {
    #[error("invalid {field}: {message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("log I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("log worker task failed: {0}")]
    Task(String),
}

#[derive(Clone)]
pub(crate) struct LogManager {
    inner: Arc<LogManagerInner>,
}

struct LogManagerInner {
    root: PathBuf,
    /// Replaced when the user saves new settings, so a change takes effect
    /// without restarting the daemon.
    retention: Mutex<LogRetentionSettings>,
    events: DomainEventBus,
    sessions: Mutex<HashMap<RunId, Weak<LogSessionInner>>>,
    cleanup_lock: Arc<Mutex<()>>,
}

#[derive(Clone)]
pub(crate) struct LogSession {
    inner: Arc<LogSessionInner>,
}

struct LogSessionInner {
    run_id: RunId,
    state: Mutex<SessionState>,
    metadata: Arc<WriterMetadata>,
    events: DomainEventBus,
    sender: Mutex<Option<SyncSender<WriterMessage>>>,
    writer: Mutex<Option<JoinHandle<io::Result<()>>>>,
    run_directory: PathBuf,
    retention: LogRetentionSettings,
    cleanup_lock: Arc<Mutex<()>>,
    closed: AtomicBool,
}

struct SessionState {
    next_seq: u64,
    ring: VecDeque<LogEntry>,
    ring_bytes: usize,
}

struct SessionSnapshot {
    entries: Vec<LogEntry>,
    max_seq: u64,
}

struct WriterMetadata {
    max_seq: AtomicU64,
}

enum WriterMessage {
    Entry(LogEntry),
    Flush(mpsc::Sender<io::Result<()>>),
}

struct RollingWriter {
    run_directory: PathBuf,
    retention: LogRetentionSettings,
    metadata: Arc<WriterMetadata>,
    cleanup_lock: Arc<Mutex<()>>,
    current: Option<CurrentSegment>,
    segment_index: u64,
}

struct CurrentSegment {
    writer: BufWriter<File>,
    active_path: PathBuf,
    bytes: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogManifest {
    max_seq: u64,
}

#[derive(Clone)]
struct RetainedFile {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

pub(crate) fn default_retention() -> LogRetentionSettings {
    LogRetentionSettings {
        max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
        max_files_per_command: DEFAULT_MAX_FILES_PER_COMMAND,
    }
}

impl LogManager {
    pub(crate) fn new(
        root: PathBuf,
        retention: LogRetentionSettings,
        events: DomainEventBus,
    ) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        recover_active_segments(&root)?;
        let retention = normalize_retention(retention);
        cleanup_retention(&root, &retention)?;
        Ok(Self {
            inner: Arc::new(LogManagerInner {
                root,
                retention: Mutex::new(retention),
                events,
                sessions: Mutex::new(HashMap::new()),
                cleanup_lock: Arc::new(Mutex::new(())),
            }),
        })
    }

    /// Adopts a new retention policy and prunes what it already excludes.
    ///
    /// Writers that are already running keep the size limit they started with;
    /// they are handed the new one when their run ends and the sweep below runs
    /// against the whole log root anyway.
    pub(crate) async fn set_retention(&self, retention: LogRetentionSettings) -> io::Result<()> {
        let retention = normalize_retention(retention);
        *lock(&self.inner.retention) = retention.clone();

        let root = self.inner.root.clone();
        let cleanup_lock = Arc::clone(&self.inner.cleanup_lock);
        task::spawn_blocking(move || {
            let _guard = lock(&cleanup_lock);
            cleanup_retention(&root, &retention)
        })
        .await
        .map_err(io::Error::other)?
    }

    pub(crate) fn open_run(&self, command_id: CommandId, run_id: RunId) -> LogSession {
        let mut sessions = lock(&self.inner.sessions);
        sessions.retain(|_, session| session.strong_count() > 0);
        if let Some(session) = sessions.get(&run_id).and_then(Weak::upgrade) {
            return LogSession { inner: session };
        }

        let run_directory = run_directory(&self.inner.root, &command_id, &run_id);
        let metadata = Arc::new(WriterMetadata {
            max_seq: AtomicU64::new(0),
        });
        let (sender, receiver) = mpsc::sync_channel(WRITER_CHANNEL_CAPACITY);
        let writer_directory = run_directory.clone();
        // One snapshot for the whole session: the writer thread and the session
        // must agree on the limits even if the user saves new ones mid-run.
        let session_retention = lock(&self.inner.retention).clone();
        let writer_retention = session_retention.clone();
        let writer_metadata = Arc::clone(&metadata);
        let writer_cleanup_lock = Arc::clone(&self.inner.cleanup_lock);
        let thread_name = format!("log-writer-{}", run_id);
        let writer = thread::Builder::new().name(thread_name).spawn(move || {
            writer_loop(
                receiver,
                RollingWriter {
                    run_directory: writer_directory,
                    retention: writer_retention,
                    metadata: writer_metadata,
                    cleanup_lock: writer_cleanup_lock,
                    current: None,
                    segment_index: 0,
                },
            )
        });

        let (sender, writer) = match writer {
            Ok(writer) => (Some(sender), Some(writer)),
            Err(error) => {
                warn!(%run_id, %error, "failed to start log writer; retaining logs in memory only");
                (None, None)
            }
        };
        let inner = Arc::new(LogSessionInner {
            run_id: run_id.clone(),
            state: Mutex::new(SessionState {
                next_seq: 1,
                ring: VecDeque::new(),
                ring_bytes: 0,
            }),
            metadata,
            events: self.inner.events.clone(),
            sender: Mutex::new(sender),
            writer: Mutex::new(writer),
            run_directory,
            retention: session_retention,
            cleanup_lock: Arc::clone(&self.inner.cleanup_lock),
            closed: AtomicBool::new(false),
        });
        sessions.insert(run_id, Arc::downgrade(&inner));
        LogSession { inner }
    }

    pub(crate) fn session(&self, run_id: &RunId) -> Option<LogSession> {
        let mut sessions = lock(&self.inner.sessions);
        sessions.retain(|_, session| session.strong_count() > 0);
        sessions
            .get(run_id)
            .and_then(Weak::upgrade)
            .map(|inner| LogSession { inner })
    }

    pub(crate) async fn tail(
        &self,
        command_id: CommandId,
        run_id: RunId,
        after_seq: Option<u64>,
        limit: u32,
    ) -> LogManagerResult<TailLogsResult> {
        if limit == 0 || limit > MAX_TAIL_LIMIT {
            return Err(LogManagerError::Validation {
                field: "limit",
                message: format!("must be between 1 and {MAX_TAIL_LIMIT}"),
            });
        }

        let snapshot = self.session(&run_id).map(|session| session.snapshot());
        let directory = run_directory(&self.inner.root, &command_id, &run_id);
        task::spawn_blocking(move || tail_from_disk(directory, run_id, after_seq, limit, snapshot))
            .await
            .map_err(|error| LogManagerError::Task(error.to_string()))?
            .map_err(LogManagerError::Io)
    }

    /// Deletes the stored log segments of one pruned run.
    ///
    /// Called after the run row is removed so history retention also reclaims
    /// the disk space of the runs it drops.
    pub(crate) async fn remove_run(&self, command_id: &CommandId, run_id: &RunId) {
        let directory = run_directory(&self.inner.root, command_id, run_id);
        if !directory.exists() {
            return;
        }
        let cleanup_lock = Arc::clone(&self.inner.cleanup_lock);
        let removal = task::spawn_blocking(move || {
            let _guard = lock(&cleanup_lock);
            fs::remove_dir_all(&directory)
        })
        .await;
        match removal {
            Ok(Ok(())) => {}
            Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(Err(error)) => {
                warn!(%command_id, %run_id, %error, "failed to remove run log directory");
            }
            Err(error) => {
                warn!(%command_id, %run_id, %error, "run log directory removal task failed");
            }
        }
    }

    /// Deletes every stored log segment of a command that no longer exists.
    ///
    /// Called after a command row is removed so deleting configuration also
    /// reclaims its disk space.
    pub(crate) async fn remove_command(&self, command_id: &CommandId) {
        let directory = self.inner.root.join(path_component(command_id.as_str()));
        if !directory.exists() {
            return;
        }
        let cleanup_lock = Arc::clone(&self.inner.cleanup_lock);
        let removal = task::spawn_blocking(move || {
            let _guard = lock(&cleanup_lock);
            fs::remove_dir_all(&directory)
        })
        .await;
        match removal {
            Ok(Ok(())) => {}
            Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(Err(error)) => {
                warn!(%command_id, %error, "failed to remove command log directory");
            }
            Err(error) => {
                warn!(%command_id, %error, "log directory removal task failed");
            }
        }
    }

    pub(crate) async fn shutdown(&self) {
        let sessions = {
            let mut registered = lock(&self.inner.sessions);
            let sessions = registered
                .values()
                .filter_map(Weak::upgrade)
                .map(|inner| LogSession { inner })
                .collect::<Vec<_>>();
            registered.clear();
            sessions
        };
        for session in sessions {
            if let Err(error) = session.close().await {
                warn!(run_id = %session.inner.run_id, %error, "failed to close log session");
            }
        }
    }
}

impl LogSession {
    pub(crate) fn run_id(&self) -> &RunId {
        &self.inner.run_id
    }

    pub(crate) fn append(&self, stream: LogStream, text: String) {
        if self.inner.closed.load(Ordering::Acquire) {
            return;
        }

        let mut state = lock(&self.inner.state);
        if self.inner.closed.load(Ordering::Acquire) {
            return;
        }
        let seq = state.next_seq;
        let Some(next_seq) = seq.checked_add(1) else {
            warn!(run_id = %self.inner.run_id, "log sequence space was exhausted");
            return;
        };
        state.next_seq = next_seq;
        let entry = LogEntry {
            run_id: self.inner.run_id.clone(),
            seq,
            occurred_at: utc_now(),
            stream,
            text,
        };
        state.ring_bytes = state.ring_bytes.saturating_add(entry.text.len());
        state.ring.push_back(entry.clone());
        while state.ring.len() > MAX_RING_ENTRIES || state.ring_bytes > MAX_RING_BYTES {
            if let Some(removed) = state.ring.pop_front() {
                state.ring_bytes = state.ring_bytes.saturating_sub(removed.text.len());
            } else {
                break;
            }
        }
        self.inner.metadata.max_seq.store(seq, Ordering::Release);

        let mut sender = lock(&self.inner.sender);
        if let Some(active_sender) = sender.as_ref() {
            match active_sender.try_send(WriterMessage::Entry(entry.clone())) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => {
                    sender.take();
                }
            }
        }
        self.inner.events.publish(DomainEvent::LogAppended {
            batch: LogBatch {
                run_id: self.inner.run_id.clone(),
                entries: vec![entry],
            },
        });
    }

    pub(crate) async fn flush(&self) -> io::Result<()> {
        let Some(sender) = lock(&self.inner.sender).as_ref().cloned() else {
            return Ok(());
        };
        let (reply, receiver) = mpsc::channel();
        task::spawn_blocking(move || {
            sender.send(WriterMessage::Flush(reply)).map_err(|_| {
                io::Error::new(io::ErrorKind::BrokenPipe, "log writer stopped before flush")
            })?;
            receiver.recv().map_err(|_| {
                io::Error::new(io::ErrorKind::BrokenPipe, "log writer dropped flush reply")
            })?
        })
        .await
        .map_err(io::Error::other)?
    }

    pub(crate) async fn close(&self) -> io::Result<()> {
        if self.inner.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        lock(&self.inner.sender).take();
        let writer = lock(&self.inner.writer).take();
        let writer_result = if let Some(writer) = writer {
            task::spawn_blocking(move || {
                writer
                    .join()
                    .map_err(|_| io::Error::other("log writer thread panicked"))?
            })
            .await
            .map_err(io::Error::other)?
        } else {
            Ok(())
        };

        let run_directory = self.inner.run_directory.clone();
        let max_seq = self.inner.metadata.max_seq.load(Ordering::Acquire);
        let retention = self.inner.retention.clone();
        let cleanup_lock = Arc::clone(&self.inner.cleanup_lock);
        let finalize_result = task::spawn_blocking(move || {
            finalize_run_metadata(&run_directory, max_seq, &retention, &cleanup_lock)
        })
        .await
        .map_err(io::Error::other)?;

        writer_result.and(finalize_result)
    }

    fn snapshot(&self) -> SessionSnapshot {
        let state = lock(&self.inner.state);
        SessionSnapshot {
            entries: state.ring.iter().cloned().collect(),
            max_seq: self.inner.metadata.max_seq.load(Ordering::Acquire),
        }
    }
}

impl Drop for LogSessionInner {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        lock(&self.sender).take();
        // A detached writer still drains the bounded queue and finalizes its
        // active segment. Normal actor and daemon shutdown paths explicitly join it.
        lock(&self.writer).take();
    }
}

pub(crate) async fn capture_pipe(
    mut stream: impl AsyncRead + Unpin,
    source: LogStream,
    session: LogSession,
) -> io::Result<()> {
    let mut decoder = LineDecoder::default();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            if let Some(line) = decoder.finish() {
                session.append(source, line);
            }
            return Ok(());
        }
        decoder.push(&buffer[..read], |line| session.append(source, line));
    }
}

#[derive(Default)]
struct LineDecoder {
    bytes: Vec<u8>,
    truncated: bool,
}

impl LineDecoder {
    fn push(&mut self, input: &[u8], mut emit: impl FnMut(String)) {
        for &byte in input {
            if byte == b'\n' {
                emit(self.take_line());
            } else if self.bytes.len() < MAX_LINE_BYTES {
                self.bytes.push(byte);
            } else {
                self.truncated = true;
            }
        }
    }

    fn finish(&mut self) -> Option<String> {
        if self.bytes.is_empty() && !self.truncated {
            None
        } else {
            Some(self.take_line())
        }
    }

    fn take_line(&mut self) -> String {
        if self.bytes.last() == Some(&b'\r') {
            self.bytes.pop();
        }
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if self.truncated {
            text.push_str(" … [truncated: line exceeded 65536 bytes]");
        }
        self.bytes.clear();
        self.truncated = false;
        text
    }
}

fn writer_loop(receiver: Receiver<WriterMessage>, mut writer: RollingWriter) -> io::Result<()> {
    loop {
        match receiver.recv_timeout(WRITER_FLUSH_INTERVAL) {
            Ok(message) => {
                process_writer_message(message, &mut writer)?;
                for _ in 1..WRITER_BATCH_SIZE {
                    match receiver.try_recv() {
                        Ok(message) => process_writer_message(message, &mut writer)?,
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return writer.finish(),
                    }
                }
                writer.flush()?;
            }
            Err(RecvTimeoutError::Timeout) => writer.flush()?,
            Err(RecvTimeoutError::Disconnected) => return writer.finish(),
        }
    }
}

fn process_writer_message(message: WriterMessage, writer: &mut RollingWriter) -> io::Result<()> {
    match message {
        WriterMessage::Entry(entry) => writer.write(entry),
        WriterMessage::Flush(reply) => match writer.flush() {
            Ok(()) => {
                let _ = reply.send(Ok(()));
                Ok(())
            }
            Err(error) => {
                let reply_error = io::Error::new(error.kind(), error.to_string());
                let _ = reply.send(Err(reply_error));
                Err(error)
            }
        },
    }
}

impl RollingWriter {
    fn write(&mut self, entry: LogEntry) -> io::Result<()> {
        let mut record = serde_json::to_vec(&entry).map_err(io::Error::other)?;
        record.push(b'\n');
        let record_bytes = u64::try_from(record.len()).unwrap_or(u64::MAX);
        if self.current.as_ref().is_some_and(|segment| {
            segment.bytes > 0
                && segment.bytes.saturating_add(record_bytes) > self.retention.max_file_bytes
        }) {
            self.close_current()?;
        }
        if self.current.is_none() {
            self.open_segment(entry.seq)?;
        }
        let segment = self
            .current
            .as_mut()
            .expect("a segment is opened before writing");
        segment.writer.write_all(&record)?;
        segment.bytes = segment.bytes.saturating_add(record_bytes);
        Ok(())
    }

    fn open_segment(&mut self, start_seq: u64) -> io::Result<()> {
        fs::create_dir_all(&self.run_directory)?;
        loop {
            let name = format!("segment-{start_seq:020}-{:06}.active", self.segment_index);
            self.segment_index = self.segment_index.saturating_add(1);
            let active_path = self.run_directory.join(name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&active_path)
            {
                Ok(file) => {
                    self.current = Some(CurrentSegment {
                        writer: BufWriter::new(file),
                        active_path,
                        bytes: 0,
                    });
                    return Ok(());
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(segment) = self.current.as_mut() {
            segment.writer.flush()?;
        }
        if self.metadata.max_seq.load(Ordering::Acquire) > 0 {
            fs::create_dir_all(&self.run_directory)?;
            write_manifest(
                &self.run_directory,
                self.metadata.max_seq.load(Ordering::Acquire),
            )?;
        }
        Ok(())
    }

    fn close_current(&mut self) -> io::Result<()> {
        let Some(mut segment) = self.current.take() else {
            return Ok(());
        };
        segment.writer.flush()?;
        drop(segment.writer);
        let closed_path = segment.active_path.with_extension("ndjson");
        fs::rename(segment.active_path, closed_path)?;
        let _guard = lock(&self.cleanup_lock);
        let root = self
            .run_directory
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("invalid log run directory"))?;
        cleanup_retention(root, &self.retention)
    }

    fn finish(mut self) -> io::Result<()> {
        self.flush()?;
        self.close_current()?;
        if self.metadata.max_seq.load(Ordering::Acquire) > 0 {
            write_manifest(
                &self.run_directory,
                self.metadata.max_seq.load(Ordering::Acquire),
            )?;
        }
        let _guard = lock(&self.cleanup_lock);
        let root = self
            .run_directory
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("invalid log run directory"))?;
        cleanup_retention(root, &self.retention)
    }
}

fn tail_from_disk(
    run_directory: PathBuf,
    run_id: RunId,
    after_seq: Option<u64>,
    limit: u32,
    snapshot: Option<SessionSnapshot>,
) -> io::Result<TailLogsResult> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let ring_length = snapshot
        .as_ref()
        .map_or(0, |snapshot| snapshot.entries.len());
    let candidate_capacity = limit.saturating_add(ring_length).max(limit);
    let mut candidates = BTreeMap::<u64, LogEntry>::new();
    let mut max_seq = read_manifest(&run_directory)?.unwrap_or(0);

    for path in segment_paths(&run_directory)? {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let mut reader = BufReader::new(file);
        let mut record = Vec::new();
        loop {
            record.clear();
            let read = reader.read_until(b'\n', &mut record)?;
            if read == 0 {
                break;
            }
            if record.len() > MAX_DISK_RECORD_BYTES {
                continue;
            }
            while matches!(record.last(), Some(b'\n' | b'\r')) {
                record.pop();
            }
            let Ok(entry) = serde_json::from_slice::<LogEntry>(&record) else {
                continue;
            };
            if entry.run_id != run_id {
                continue;
            }
            max_seq = max_seq.max(entry.seq);
            insert_candidate(&mut candidates, entry, after_seq, candidate_capacity);
        }
    }

    if let Some(snapshot) = snapshot {
        max_seq = max_seq.max(snapshot.max_seq);
        for entry in snapshot.entries {
            insert_candidate(&mut candidates, entry, after_seq, candidate_capacity);
        }
    }

    let requested_start = match after_seq {
        Some(sequence) => sequence.checked_add(1),
        None if max_seq > 0 => Some(
            max_seq
                .saturating_sub(u64::try_from(limit.saturating_sub(1)).unwrap_or(u64::MAX))
                .max(1),
        ),
        None => None,
    };
    let mut entries = candidates.into_values().collect::<Vec<_>>();
    if let Some(start) = requested_start {
        entries.retain(|entry| entry.seq >= start);
    } else {
        entries.clear();
    }
    if after_seq.is_none() && entries.len() > limit {
        entries.drain(..entries.len() - limit);
    } else {
        entries.truncate(limit);
    }
    let byte_truncated = fit_reply_budget(&mut entries, after_seq.is_none(), TAIL_REPLY_BYTE_LIMIT);

    let first_seq = entries.first().map(|entry| entry.seq);
    let last_seq = entries.last().map(|entry| entry.seq);
    let gap = requested_start.and_then(|start| {
        if start > max_seq {
            return None;
        }
        let upper = if after_seq.is_some() && (entries.len() == limit || byte_truncated) {
            last_seq.unwrap_or(max_seq)
        } else {
            max_seq
        };
        first_gap(&run_id, start, upper, &entries)
    });

    Ok(TailLogsResult {
        entries,
        first_seq,
        last_seq,
        gap,
    })
}

/// Trims `entries` until their serialized size fits `budget`.
///
/// A latest-lines tail (`keep_newest`) drops the oldest entries, which then
/// show up as a gap; a forward page drops the newest so the caller continues
/// from the last returned sequence. At least one entry is always kept.
fn fit_reply_budget(entries: &mut Vec<LogEntry>, keep_newest: bool, budget: usize) -> bool {
    let sizes = entries
        .iter()
        .map(|entry| serde_json::to_vec(entry).map_or(0, |encoded| encoded.len() + 1))
        .collect::<Vec<_>>();
    let total: usize = sizes.iter().sum();
    if total <= budget || entries.len() <= 1 {
        return false;
    }
    let mut kept = 0_usize;
    let mut used = 0_usize;
    let order: Box<dyn Iterator<Item = &usize>> = if keep_newest {
        Box::new(sizes.iter().rev())
    } else {
        Box::new(sizes.iter())
    };
    for size in order {
        if kept > 0 && used + size > budget {
            break;
        }
        used += size;
        kept += 1;
    }
    if keep_newest {
        entries.drain(..entries.len() - kept);
    } else {
        entries.truncate(kept);
    }
    true
}

fn insert_candidate(
    candidates: &mut BTreeMap<u64, LogEntry>,
    entry: LogEntry,
    after_seq: Option<u64>,
    capacity: usize,
) {
    if after_seq.is_some_and(|sequence| entry.seq <= sequence) || capacity == 0 {
        return;
    }
    candidates.insert(entry.seq, entry);
    if candidates.len() <= capacity {
        return;
    }
    if after_seq.is_some() {
        candidates.pop_last();
    } else {
        candidates.pop_first();
    }
}

fn first_gap(run_id: &RunId, start: u64, upper: u64, entries: &[LogEntry]) -> Option<LogGap> {
    let mut expected = start;
    for entry in entries {
        if entry.seq < expected || entry.seq > upper {
            continue;
        }
        if entry.seq > expected {
            return Some(LogGap {
                run_id: run_id.clone(),
                first_missing_seq: expected,
                last_missing_seq: entry.seq - 1,
            });
        }
        expected = expected.saturating_add(1);
    }
    (expected <= upper).then(|| LogGap {
        run_id: run_id.clone(),
        first_missing_seq: expected,
        last_missing_seq: upper,
    })
}

fn segment_paths(run_directory: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(run_directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("active" | "ndjson")
            )
        })
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

fn run_directory(root: &Path, command_id: &CommandId, run_id: &RunId) -> PathBuf {
    root.join(path_component(command_id.as_str()))
        .join(path_component(run_id.as_str()))
}

fn path_component(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        value.to_owned()
    } else {
        format!("id-{}", URL_SAFE_NO_PAD.encode(value.as_bytes()))
    }
}

fn manifest_path(run_directory: &Path) -> PathBuf {
    run_directory.join("manifest.json")
}

fn read_manifest(run_directory: &Path) -> io::Result<Option<u64>> {
    match fs::read(manifest_path(run_directory)) {
        Ok(bytes) => Ok(serde_json::from_slice::<LogManifest>(&bytes)
            .ok()
            .map(|manifest| manifest.max_seq)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_manifest(run_directory: &Path, max_seq: u64) -> io::Result<()> {
    let path = manifest_path(run_directory);
    let temporary = run_directory.join("manifest.next");
    let bytes = serde_json::to_vec(&LogManifest { max_seq }).map_err(io::Error::other)?;
    fs::write(&temporary, bytes)?;
    match fs::rename(&temporary, &path) {
        Ok(()) => Ok(()),
        Err(_error) if path.exists() => {
            fs::remove_file(&path)?;
            fs::rename(temporary, path)
        }
        Err(error) => Err(error),
    }
}

fn finalize_run_metadata(
    run_directory: &Path,
    max_seq: u64,
    retention: &LogRetentionSettings,
    cleanup_lock: &Mutex<()>,
) -> io::Result<()> {
    if max_seq > 0 {
        fs::create_dir_all(run_directory)?;
        write_manifest(run_directory, max_seq)?;
    }
    let _guard = lock(cleanup_lock);
    let root = run_directory
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("invalid log run directory"))?;
    cleanup_retention(root, retention)
}

fn normalize_retention(mut retention: LogRetentionSettings) -> LogRetentionSettings {
    retention.max_file_bytes = retention.max_file_bytes.max(MIN_FILE_BYTES);
    retention.max_total_bytes = retention.max_total_bytes.max(retention.max_file_bytes);
    retention.max_files_per_command = retention.max_files_per_command.max(1);
    retention
}

fn recover_active_segments(root: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    collect_files(root, &mut files, |path| {
        path.extension().and_then(|extension| extension.to_str()) == Some("active")
    })?;
    for active in files {
        let mut closed = active.with_extension("ndjson");
        let mut suffix = 0_u64;
        while closed.exists() {
            suffix = suffix.saturating_add(1);
            let stem = active
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("segment");
            closed = active.with_file_name(format!("{stem}-recovered-{suffix}.ndjson"));
        }
        match fs::rename(&active, closed) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn cleanup_retention(root: &Path, retention: &LogRetentionSettings) -> io::Result<()> {
    let commands = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for command in commands {
        let command = command?;
        if !command.file_type()?.is_dir() {
            continue;
        }
        let mut files = retained_files(&command.path())?;
        files.sort_by(retention_order);
        let keep = usize::try_from(retention.max_files_per_command).unwrap_or(usize::MAX);
        let remove_count = files.len().saturating_sub(keep);
        for file in files.into_iter().take(remove_count) {
            remove_file_if_present(&file.path)?;
        }
    }

    let mut files = retained_files(root)?;
    files.sort_by(retention_order);
    let mut total = files
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.bytes));
    for file in files {
        if total <= retention.max_total_bytes {
            break;
        }
        remove_file_if_present(&file.path)?;
        total = total.saturating_sub(file.bytes);
    }
    Ok(())
}

fn retained_files(root: &Path) -> io::Result<Vec<RetainedFile>> {
    let mut paths = Vec::new();
    collect_files(root, &mut paths, |path| {
        path.extension().and_then(|extension| extension.to_str()) == Some("ndjson")
    })?;
    paths
        .into_iter()
        .filter_map(|path| match fs::metadata(&path) {
            Ok(metadata) => Some(Ok(RetainedFile {
                path,
                bytes: metadata.len(),
                modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            })),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

fn collect_files(
    root: &Path,
    files: &mut Vec<PathBuf>,
    include: impl Copy + Fn(&Path) -> bool,
) -> io::Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(&entry.path(), files, include)?;
        } else if file_type.is_file() && include(&entry.path()) {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn retention_order(left: &RetainedFile, right: &RetainedFile) -> std::cmp::Ordering {
    left.modified
        .cmp(&right.modified)
        .then_with(|| left.path.cmp(&right.path))
}

fn remove_file_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc, thread};

    use console_proto::{CommandId, LogEntry, LogStream, RunId, UtcTimestamp};
    use uuid::Uuid;

    use super::*;

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-log-unit-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary log root should be created");
            Self(path)
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn line_decoder_handles_chunks_crlf_invalid_utf8_truncation_and_eof() {
        let mut decoder = LineDecoder::default();
        let mut lines = Vec::new();
        decoder.push(b"alpha\r", |line| lines.push(line));
        decoder.push(b"\nbad-\xff\n", |line| lines.push(line));

        let mut oversized = vec![b'x'; MAX_LINE_BYTES + 128];
        oversized.extend_from_slice(b"\nfinal-fragment");
        decoder.push(&oversized, |line| lines.push(line));
        if let Some(line) = decoder.finish() {
            lines.push(line);
        }

        assert_eq!(lines[0], "alpha");
        assert_eq!(lines[1], "bad-�");
        assert!(lines[2].starts_with(&"x".repeat(MAX_LINE_BYTES)));
        assert!(lines[2].ends_with("[truncated: line exceeded 65536 bytes]"));
        assert_eq!(lines[3], "final-fragment");
    }

    #[test]
    fn tail_merges_disk_and_memory_and_reports_first_missing_range() {
        let root = TemporaryRoot::new();
        let command_id = CommandId::new("command");
        let run_id = RunId::new("run");
        let directory = run_directory(&root.0, &command_id, &run_id);
        fs::create_dir_all(&directory).expect("run directory should be created");
        let entries = [entry(&run_id, 1, "one"), entry(&run_id, 3, "three")];
        let mut bytes = Vec::new();
        for entry in entries {
            serde_json::to_writer(&mut bytes, &entry).expect("entry should serialize");
            bytes.push(b'\n');
        }
        fs::write(directory.join("segment-000.ndjson"), bytes).expect("segment should be written");
        write_manifest(&directory, 5).expect("manifest should be written");

        let result = tail_from_disk(
            directory,
            run_id.clone(),
            Some(0),
            10,
            Some(SessionSnapshot {
                entries: vec![entry(&run_id, 4, "four"), entry(&run_id, 5, "five")],
                max_seq: 5,
            }),
        )
        .expect("tail should succeed");

        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.seq)
                .collect::<Vec<_>>(),
            vec![1, 3, 4, 5]
        );
        assert_eq!(
            result.gap,
            Some(LogGap {
                run_id,
                first_missing_seq: 2,
                last_missing_seq: 2,
            })
        );
    }

    #[test]
    fn tail_reply_stays_under_the_byte_budget_for_coloured_lines() {
        let root = TemporaryRoot::new();
        let command_id = CommandId::new("command");
        let run_id = RunId::new("run");
        let directory = run_directory(&root.0, &command_id, &run_id);
        fs::create_dir_all(&directory).expect("run directory should be created");
        // ESC-heavy lines: every control byte becomes six bytes in JSON.
        let line = "\u{1b}[31m\u{1b}[1m".repeat(40) + &"x".repeat(200);
        let mut bytes = Vec::new();
        for seq in 1..=3_000 {
            serde_json::to_writer(&mut bytes, &entry(&run_id, seq, &line))
                .expect("entry should serialize");
            bytes.push(b'\n');
        }
        fs::write(directory.join("segment-000.ndjson"), bytes).expect("segment should be written");
        write_manifest(&directory, 3_000).expect("manifest should be written");

        let latest = tail_from_disk(directory.clone(), run_id.clone(), None, 2_000, None)
            .expect("latest tail should succeed");
        let encoded = serde_json::to_vec(&latest).expect("result should serialize");
        assert!(
            encoded.len() <= TAIL_REPLY_BYTE_LIMIT + 1024,
            "{} bytes",
            encoded.len()
        );
        assert!(encoded.len() < console_proto::MAX_FRAME_BYTES);
        assert_eq!(latest.last_seq, Some(3_000), "the newest lines are kept");
        assert!(latest.gap.is_some(), "trimmed history is reported as a gap");

        let forward = tail_from_disk(directory, run_id, Some(0), 5_000, None)
            .expect("forward tail should succeed");
        let encoded = serde_json::to_vec(&forward).expect("result should serialize");
        assert!(encoded.len() < console_proto::MAX_FRAME_BYTES);
        assert_eq!(
            forward.first_seq,
            Some(1),
            "a forward page keeps the oldest lines"
        );
        assert!(forward.entries.len() < 3_000);
        assert!(
            forward.gap.is_none(),
            "the rest is a continuation, not a gap"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_append_is_ordered_bounded_and_persisted() {
        let root = TemporaryRoot::new();
        let events = DomainEventBus::default();
        let manager = LogManager::new(root.0.clone(), default_retention(), events)
            .expect("log manager should start");
        let command_id = CommandId::new("command");
        let run_id = RunId::new("run");
        let session = manager.open_run(command_id.clone(), run_id.clone());
        let shared = Arc::new(session.clone());
        let workers = (0..4)
            .map(|worker| {
                let session = Arc::clone(&shared);
                thread::spawn(move || {
                    for index in 0..50 {
                        session.append(LogStream::Stdout, format!("{worker}:{index}"));
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().expect("append worker should finish");
        }

        let snapshot = session.snapshot();
        assert_eq!(snapshot.max_seq, 200);
        assert_eq!(snapshot.entries.len(), 200);
        assert_eq!(snapshot.entries.first().map(|entry| entry.seq), Some(1));
        assert_eq!(snapshot.entries.last().map(|entry| entry.seq), Some(200));

        drop(shared);
        session.close().await.expect("session should close");
        drop(session);
        let result = manager
            .tail(command_id.clone(), run_id, Some(0), 200)
            .await
            .expect("persisted logs should be readable");
        assert_eq!(result.entries.len(), 200);
        assert!(result.gap.is_none());
        assert!(
            result
                .entries
                .windows(2)
                .all(|entries| entries[1].seq == entries[0].seq + 1)
        );

        let bounded_run = RunId::new("bounded-run");
        let bounded = manager.open_run(command_id, bounded_run);
        for index in 0..3_000 {
            bounded.append(LogStream::Stdout, index.to_string());
        }
        let snapshot = bounded.snapshot();
        assert_eq!(snapshot.max_seq, 3_000);
        assert_eq!(snapshot.entries.len(), MAX_RING_ENTRIES);
        assert_eq!(snapshot.entries.first().map(|entry| entry.seq), Some(953));
        assert_eq!(snapshot.entries.last().map(|entry| entry.seq), Some(3_000));
        bounded.close().await.expect("bounded session should close");
        manager.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rolling_writer_enforces_retention_and_tail_exposes_gap() {
        let root = TemporaryRoot::new();
        let manager = LogManager::new(
            root.0.clone(),
            LogRetentionSettings {
                max_file_bytes: 1_024,
                max_total_bytes: 4_096,
                max_files_per_command: 2,
            },
            DomainEventBus::default(),
        )
        .expect("log manager should start");
        let command_id = CommandId::new("command");
        let run_id = RunId::new("run");
        let session = manager.open_run(command_id.clone(), run_id.clone());
        for sequence in 0..80 {
            session.append(LogStream::Stderr, format!("{sequence}-{}", "x".repeat(350)));
        }
        session.close().await.expect("session should close");
        drop(session);

        let directory = run_directory(&root.0, &command_id, &run_id);
        let segments = segment_paths(&directory).expect("segments should be listed");
        assert!(!segments.is_empty());
        assert!(segments.len() <= 2);
        assert!(segments.iter().all(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("ndjson")
        }));
        assert_eq!(
            read_manifest(&directory).expect("manifest should load"),
            Some(80)
        );

        let result = manager
            .tail(command_id, run_id.clone(), Some(0), 100)
            .await
            .expect("retained logs should be readable");
        assert!(!result.entries.is_empty());
        assert_eq!(result.last_seq, Some(80));
        assert_eq!(
            result.gap,
            Some(LogGap {
                run_id,
                first_missing_seq: 1,
                last_missing_seq: result.first_seq.expect("first retained sequence") - 1,
            })
        );
        manager.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saving_stricter_retention_prunes_without_a_restart() {
        let root = TemporaryRoot::new();
        let manager = LogManager::new(
            root.0.clone(),
            LogRetentionSettings {
                max_file_bytes: 1_024,
                max_total_bytes: 64 * 1024 * 1024,
                max_files_per_command: 64,
            },
            DomainEventBus::default(),
        )
        .expect("log manager should start");
        let command_id = CommandId::new("command");
        let run_id = RunId::new("run");
        let session = manager.open_run(command_id.clone(), run_id.clone());
        for sequence in 0..80 {
            session.append(LogStream::Stdout, format!("{sequence}-{}", "x".repeat(350)));
        }
        session.close().await.expect("session should close");
        drop(session);

        let directory = run_directory(&root.0, &command_id, &run_id);
        let before = segment_paths(&directory).expect("segments should be listed");
        assert!(
            before.len() > 2,
            "the generous policy should have kept more than two segments, got {}",
            before.len()
        );

        manager
            .set_retention(LogRetentionSettings {
                max_file_bytes: 1_024,
                max_total_bytes: 4_096,
                max_files_per_command: 2,
            })
            .await
            .expect("the new policy should apply");

        let after = segment_paths(&directory).expect("segments should be listed");
        assert!(
            after.len() <= 2,
            "saving the policy should prune immediately, got {}",
            after.len()
        );
        manager.shutdown().await;
    }

    fn entry(run_id: &RunId, seq: u64, text: &str) -> LogEntry {
        LogEntry {
            run_id: run_id.clone(),
            seq,
            occurred_at: UtcTimestamp::new("2026-07-30T00:00:00Z"),
            stream: LogStream::System,
            text: text.to_owned(),
        }
    }
}
