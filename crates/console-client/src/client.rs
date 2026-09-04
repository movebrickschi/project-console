//! Supervised daemon connection with request correlation and reconnect backoff.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use console_proto::{
    AppPaths, ConnectionState, ConnectionStatus, EVENT_NOTIFICATION_METHOD, ErrorCode,
    EventNotification, HelloParams, HelloResult, JsonRpcNotification, JsonRpcRequest,
    PROTOCOL_VERSION, RpcError, RpcMethod, RuntimeInfo,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncBufRead, AsyncWrite, BufReader},
    runtime::Handle,
    sync::{Notify, broadcast, mpsc, oneshot},
    time::timeout,
};
use tracing::{debug, info, warn};

use crate::{ClientError, framing, launch, transport};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const RUNTIME_WAIT_TIMEOUT: Duration = Duration::from_secs(8);
const RUNTIME_POLL_INTERVAL: Duration = Duration::from_millis(50);
const INITIAL_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const OUTBOUND_CAPACITY: usize = 256;
const EVENT_CAPACITY: usize = 2_048;
const STATUS_CAPACITY: usize = 64;

/// Static configuration of one managed daemon connection.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    /// Locations used to discover the daemon runtime record.
    pub paths: AppPaths,
    /// Reported to the daemon during the handshake.
    pub client_version: String,
    /// Sidecar binary started when no daemon is reachable.
    pub daemon_program: Option<PathBuf>,
    /// Hard ceiling for one request round trip.
    pub request_timeout: Duration,
}

impl ClientConfig {
    /// Builds a configuration with default timeouts and no sidecar launch.
    pub fn new(paths: AppPaths, client_version: impl Into<String>) -> Self {
        Self {
            paths,
            client_version: client_version.into(),
            daemon_program: None,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }

    /// Enables automatic sidecar launch using `program`.
    pub fn with_daemon_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.daemon_program = Some(program.into());
        self
    }

    /// Overrides the request timeout.
    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }
}

struct Shared {
    status: ConnectionStatus,
    next_id: i64,
    pending: HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>,
    writer: Option<mpsc::Sender<Vec<u8>>>,
}

struct Inner {
    config: ClientConfig,
    shared: Mutex<Shared>,
    events: broadcast::Sender<EventNotification>,
    statuses: broadcast::Sender<ConnectionStatus>,
    wake: Notify,
    stopped: AtomicBool,
}

/// A cloneable handle to the supervised daemon connection.
#[derive(Clone)]
pub struct DaemonClient {
    inner: Arc<Inner>,
}

impl DaemonClient {
    /// Starts the supervisor task and returns immediately.
    ///
    /// Must be called from a Tokio runtime context. Without one the client stays
    /// in [`ConnectionState::Unavailable`] with an explanatory message instead of
    /// panicking, so a GUI can still open and report the failure.
    pub fn spawn(config: ClientConfig) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let (statuses, _) = broadcast::channel(STATUS_CAPACITY);
        let inner = Arc::new(Inner {
            config,
            shared: Mutex::new(Shared {
                status: ConnectionStatus::default(),
                next_id: 1,
                pending: HashMap::new(),
                writer: None,
            }),
            events,
            statuses,
            wake: Notify::new(),
            stopped: AtomicBool::new(false),
        });
        let supervisor = Arc::clone(&inner);
        match Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move { supervise(supervisor).await });
            }
            Err(error) => {
                warn!(%error, "no async runtime is available for the daemon client");
                inner.set_state(
                    ConnectionState::Unavailable,
                    0,
                    Some("the desktop host has no async runtime".to_owned()),
                );
            }
        }
        Self { inner }
    }

    /// Returns the last published connection status.
    pub fn status(&self) -> ConnectionStatus {
        lock(&self.inner.shared).status.clone()
    }

    /// Subscribes to daemon notifications.
    pub fn subscribe_events(&self) -> broadcast::Receiver<EventNotification> {
        self.inner.events.subscribe()
    }

    /// Subscribes to connection status transitions.
    pub fn subscribe_status(&self) -> broadcast::Receiver<ConnectionStatus> {
        self.inner.statuses.subscribe()
    }

    /// Asks the supervisor to retry immediately instead of waiting out the backoff.
    pub fn request_reconnect(&self) {
        self.inner.wake.notify_waiters();
    }

    /// Stops the supervisor. The daemon and its managed processes keep running.
    pub fn stop(&self) {
        self.inner.stopped.store(true, Ordering::Release);
        self.inner.wake.notify_waiters();
        // `notify_waiters` only reaches tasks already parked. The stored permit
        // from `notify_one` also covers a supervisor caught between two waits,
        // which would otherwise sit on a live connection until it dropped.
        self.inner.wake.notify_one();
    }

    /// Sends one request and waits for its correlated response.
    pub async fn call(&self, method: RpcMethod, params: Value) -> Result<Value, ClientError> {
        if method == RpcMethod::SystemHello {
            return Err(ClientError::Protocol(
                "the handshake is owned by the daemon client".to_owned(),
            ));
        }
        self.wait_until_ready().await?;
        let (id, receiver, writer) = {
            let mut shared = lock(&self.inner.shared);
            let writer = shared.writer.clone().ok_or(ClientError::Disconnected)?;
            let id = shared.next_id;
            shared.next_id = shared.next_id.wrapping_add(1);
            let (sender, receiver) = oneshot::channel();
            shared.pending.insert(id, sender);
            (id, receiver, writer)
        };

        let request = JsonRpcRequest::new(id, method.as_str(), params);
        let frame = match framing::encode_frame(&request) {
            Ok(frame) => frame,
            Err(error) => {
                self.inner.take_pending(id);
                return Err(error);
            }
        };
        if writer.send(frame).await.is_err() {
            self.inner.take_pending(id);
            return Err(ClientError::Disconnected);
        }

        match timeout(self.inner.config.request_timeout, receiver).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(error))) => Err(ClientError::Rpc(error)),
            Ok(Err(_)) => Err(ClientError::Disconnected),
            Err(_) => {
                self.inner.take_pending(id);
                Err(ClientError::Timeout(self.inner.config.request_timeout))
            }
        }
    }

    /// Sends one typed request and decodes its result.
    pub async fn call_typed<P, R>(&self, method: RpcMethod, params: &P) -> Result<R, ClientError>
    where
        P: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        let params = serde_json::to_value(params)?;
        let result = self.call(method, params).await?;
        Ok(serde_json::from_value(result)?)
    }

    /// Holds the first RPC until the opening handshake finishes.
    ///
    /// The WebView mounts immediately and fires snapshot requests while the
    /// sidecar is still coming up. Failing those as "not connected" made Retry
    /// look broken: it issued the same call against a client that was still in
    /// `Connecting`. Later reconnect attempts fail fast so a missing daemon
    /// does not stall every click for the full wait.
    async fn wait_until_ready(&self) -> Result<(), ClientError> {
        const READY_WAIT: Duration = Duration::from_secs(15);
        let deadline = tokio::time::Instant::now() + READY_WAIT;
        loop {
            {
                let shared = lock(&self.inner.shared);
                if shared.writer.is_some() {
                    return Ok(());
                }
                if shared.status.incompatible {
                    return Err(ClientError::IncompatibleProtocol {
                        expected: PROTOCOL_VERSION,
                        actual: shared.status.protocol_version.unwrap_or(0),
                    });
                }
                if self.inner.stopped() {
                    return Err(ClientError::Disconnected);
                }
                match shared.status.state {
                    ConnectionState::Connecting => {}
                    ConnectionState::Connected => {}
                    ConnectionState::Reconnecting | ConnectionState::Unavailable => {
                        return Err(ClientError::Disconnected);
                    }
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ClientError::Disconnected);
            }
            self.inner.sleep_or_wake(Duration::from_millis(50)).await;
        }
    }
}

impl Inner {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn take_pending(&self, id: i64) -> Option<oneshot::Sender<Result<Value, RpcError>>> {
        lock(&self.shared).pending.remove(&id)
    }

    fn publish_status(&self, status: ConnectionStatus) {
        lock(&self.shared).status = status.clone();
        let _ = self.statuses.send(status);
    }

    fn set_state(&self, state: ConnectionState, attempt: u32, message: Option<String>) {
        self.publish_status(ConnectionStatus {
            state,
            attempt,
            protocol_version: None,
            daemon_version: None,
            session_id: None,
            daemon_pid: None,
            incompatible: false,
            message,
        });
    }

    fn set_incompatible(&self, attempt: u32, expected: u32, actual: u32, message: String) {
        self.publish_status(ConnectionStatus {
            state: ConnectionState::Unavailable,
            attempt,
            protocol_version: Some(actual),
            daemon_version: None,
            session_id: None,
            daemon_pid: None,
            incompatible: true,
            message: Some(message),
        });
        debug!(expected, actual, "daemon protocol is incompatible");
    }

    fn set_connected(&self, runtime: &RuntimeInfo, hello: HelloResult) {
        self.publish_status(ConnectionStatus {
            state: ConnectionState::Connected,
            attempt: 0,
            protocol_version: Some(hello.protocol_version),
            daemon_version: Some(hello.daemon_version),
            session_id: Some(hello.session_id),
            daemon_pid: Some(runtime.pid),
            incompatible: false,
            message: None,
        });
    }

    /// Fails every in-flight request so callers never hang on a dead socket.
    fn drop_connection(&self) {
        let pending = {
            let mut shared = lock(&self.shared);
            shared.writer = None;
            std::mem::take(&mut shared.pending)
        };
        for (_, sender) in pending {
            let _ = sender.send(Err(RpcError::new(
                ErrorCode::ServerUnavailable,
                "the daemon connection closed before the response arrived",
            )));
        }
    }

    fn dispatch(&self, frame: &[u8]) {
        let Ok(value) = serde_json::from_slice::<Value>(frame) else {
            warn!("ignored an unparsable daemon frame");
            return;
        };

        if value.get("method").and_then(Value::as_str) == Some(EVENT_NOTIFICATION_METHOD) {
            match serde_json::from_value::<JsonRpcNotification<EventNotification>>(value) {
                Ok(notification) => {
                    // No subscriber is a normal state while the GUI boots.
                    let _ = self.events.send(notification.params);
                }
                Err(error) => warn!(%error, "ignored an unparsable daemon notification"),
            }
            return;
        }

        let Some(id) = value.get("id").and_then(Value::as_i64) else {
            warn!("ignored a daemon response without a numeric id");
            return;
        };
        let Some(sender) = self.take_pending(id) else {
            debug!(id, "ignored a response for an unknown or timed-out request");
            return;
        };
        let outcome = match value.get("error") {
            Some(error) => match serde_json::from_value::<RpcError>(error.clone()) {
                Ok(error) => Err(error),
                Err(error) => Err(RpcError::new(
                    ErrorCode::InternalError,
                    format!("malformed daemon error object: {error}"),
                )),
            },
            None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = sender.send(outcome);
    }

    async fn sleep_or_wake(&self, delay: Duration) {
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = self.wake.notified() => {}
        }
    }
}

async fn supervise(inner: Arc<Inner>) {
    let mut attempt = 0_u32;
    let mut ever_connected = false;
    loop {
        if inner.stopped() {
            break;
        }
        // Only the very first attempt is "connecting"; everything after a
        // successful session is a reconnect the GUI can distinguish.
        let state = if attempt == 0 && !ever_connected {
            ConnectionState::Connecting
        } else {
            ConnectionState::Reconnecting
        };
        inner.set_state(state, attempt, None);

        match establish(&inner).await {
            Ok(mut closed) => {
                attempt = 0;
                ever_connected = true;
                // A `stop` while the session is healthy has to be acted on here;
                // waiting for the daemon to hang up would leave the GUI holding
                // a connection it has already given up on.
                loop {
                    if inner.stopped() {
                        break;
                    }
                    tokio::select! {
                        _ = &mut closed => break,
                        () = inner.wake.notified() => {}
                    }
                }
                inner.drop_connection();
                if inner.stopped() {
                    break;
                }
                info!("daemon connection closed; reconnecting");
                inner.set_state(
                    ConnectionState::Reconnecting,
                    0,
                    Some("the daemon connection closed".to_owned()),
                );
            }
            Err(error) => {
                attempt = attempt.saturating_add(1);
                match &error {
                    ClientError::IncompatibleProtocol { expected, actual } => {
                        inner.set_incompatible(attempt, *expected, *actual, error.to_string());
                    }
                    _ => {
                        debug!(%error, attempt, "daemon connection attempt failed");
                        inner.set_state(
                            ConnectionState::Reconnecting,
                            attempt,
                            Some(error.to_string()),
                        );
                    }
                }
                inner.sleep_or_wake(backoff(attempt)).await;
            }
        }
    }

    inner.drop_connection();
    inner.set_state(
        ConnectionState::Unavailable,
        0,
        Some("the daemon client stopped".to_owned()),
    );
    debug!("daemon client supervisor stopped");
}

fn backoff(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(8);
    let delay = INITIAL_BACKOFF.saturating_mul(1_u32 << exponent);
    delay.min(MAX_BACKOFF)
}

/// Connects, authenticates and installs the reader and writer tasks.
async fn establish(inner: &Arc<Inner>) -> Result<oneshot::Receiver<()>, ClientError> {
    let published = read_runtime_info(inner.config.paths.runtime_file());

    if let Some(runtime) = published.clone() {
        match transport::connect(&runtime.endpoint, CONNECT_TIMEOUT).await {
            // Something answers, so this record describes the daemon actually
            // in charge and a version mismatch is a real incompatibility.
            Ok(stream) => {
                check_protocol(&runtime)?;
                return handshake(inner, runtime, stream).await;
            }
            // Nothing is listening: the record outlived its daemon. The version
            // it names is then meaningless, so it must not be allowed to fail
            // the attempt — a record left by an older build would otherwise
            // wedge the GUI until someone deleted the file by hand.
            Err(error) => debug!(%error, "published daemon endpoint is unavailable"),
        }
    }

    let Some(program) = inner.config.daemon_program.clone() else {
        return Err(ClientError::Discovery(
            "no daemon is running and sidecar launch is disabled".to_owned(),
        ));
    };

    let pid = launch::spawn_daemon(&program, inner.config.paths.data_directory())?;
    info!(pid, program = %program.display(), "launched the daemon sidecar");
    let runtime = wait_for_runtime(inner, published.map(|runtime| runtime.token)).await?;
    check_protocol(&runtime)?;
    let stream = transport::connect(&runtime.endpoint, CONNECT_TIMEOUT).await?;
    handshake(inner, runtime, stream).await
}

fn check_protocol(runtime: &RuntimeInfo) -> Result<(), ClientError> {
    if runtime.protocol_version == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(ClientError::IncompatibleProtocol {
            expected: PROTOCOL_VERSION,
            actual: runtime.protocol_version,
        })
    }
}

/// Waits for a runtime record that differs from a known stale one.
async fn wait_for_runtime(
    inner: &Arc<Inner>,
    stale_token: Option<String>,
) -> Result<RuntimeInfo, ClientError> {
    let deadline = tokio::time::Instant::now() + RUNTIME_WAIT_TIMEOUT;
    loop {
        if let Some(runtime) = read_runtime_info(inner.config.paths.runtime_file()) {
            let is_stale = stale_token
                .as_ref()
                .is_some_and(|token| *token == runtime.token);
            if !is_stale {
                return Ok(runtime);
            }
        }
        if tokio::time::Instant::now() >= deadline || inner.stopped() {
            return Err(ClientError::Discovery(
                "the daemon sidecar did not publish a runtime record".to_owned(),
            ));
        }
        tokio::time::sleep(RUNTIME_POLL_INTERVAL).await;
    }
}

async fn handshake(
    inner: &Arc<Inner>,
    runtime: RuntimeInfo,
    stream: transport::ClientStream,
) -> Result<oneshot::Receiver<()>, ClientError> {
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    // The handshake runs before correlation is installed, so the token never
    // travels through the shared request path or into the WebView.
    let request = JsonRpcRequest::new(
        0_i64,
        RpcMethod::SystemHello.as_str(),
        HelloParams {
            protocol_version: PROTOCOL_VERSION,
            client_version: inner.config.client_version.clone(),
            token: runtime.token.clone(),
        },
    );
    framing::write_frame(&mut write_half, &framing::encode_frame(&request)?).await?;

    let frame = timeout(HANDSHAKE_TIMEOUT, framing::read_frame(&mut reader))
        .await
        .map_err(|_| ClientError::Timeout(HANDSHAKE_TIMEOUT))??
        .ok_or_else(|| {
            ClientError::Protocol(
                "the daemon closed the connection during the handshake".to_owned(),
            )
        })?;
    let hello = parse_hello(&frame)?;
    if hello.protocol_version != PROTOCOL_VERSION {
        return Err(ClientError::IncompatibleProtocol {
            expected: PROTOCOL_VERSION,
            actual: hello.protocol_version,
        });
    }

    let (outbound, outbound_receiver) = mpsc::channel::<Vec<u8>>(OUTBOUND_CAPACITY);
    let (closed_sender, closed_receiver) = oneshot::channel();
    tokio::spawn(write_loop(write_half, outbound_receiver));
    tokio::spawn(read_loop(reader, Arc::clone(inner), closed_sender));

    lock(&inner.shared).writer = Some(outbound);
    inner.set_connected(&runtime, hello);
    inner.wake.notify_waiters();
    info!(pid = runtime.pid, "daemon session established");
    Ok(closed_receiver)
}

fn parse_hello(frame: &[u8]) -> Result<HelloResult, ClientError> {
    let value: Value = serde_json::from_slice(frame)?;
    if let Some(error) = value.get("error") {
        let error: RpcError = serde_json::from_value(error.clone())?;
        if error.code == ErrorCode::IncompatibleProtocol.value() {
            let actual = error
                .data
                .as_ref()
                .and_then(|data| data.get("expected"))
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(PROTOCOL_VERSION));
            return Err(ClientError::IncompatibleProtocol {
                expected: PROTOCOL_VERSION,
                actual: u32::try_from(actual).unwrap_or(u32::MAX),
            });
        }
        return Err(ClientError::Rpc(error));
    }
    let result = value
        .get("result")
        .ok_or_else(|| ClientError::Protocol("handshake response has no result".to_owned()))?;
    Ok(serde_json::from_value(result.clone())?)
}

async fn write_loop<W>(mut writer: W, mut receiver: mpsc::Receiver<Vec<u8>>)
where
    W: AsyncWrite + Unpin,
{
    while let Some(frame) = receiver.recv().await {
        if let Err(error) = framing::write_frame(&mut writer, &frame).await {
            debug!(%error, "daemon request write failed");
            break;
        }
    }
}

async fn read_loop<R>(mut reader: R, inner: Arc<Inner>, closed: oneshot::Sender<()>)
where
    R: AsyncBufRead + Unpin,
{
    loop {
        match framing::read_frame(&mut reader).await {
            Ok(Some(frame)) => inner.dispatch(&frame),
            Ok(None) => break,
            Err(error) => {
                debug!(%error, "daemon read failed");
                break;
            }
        }
    }
    let _ = closed.send(());
}

/// Reads the private daemon discovery record, ignoring a missing or invalid file.
fn read_runtime_info(path: &std::path::Path) -> Option<RuntimeInfo> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
