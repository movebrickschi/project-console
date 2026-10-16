//! Concurrent authenticated IPC server and system RPC handlers.

use std::{
    future::Future,
    io,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use console_proto::{
    AckResult, DaemonHealth, DaemonHealthState, DaemonInfo, DomainEvent, EmptyParams, ErrorCode,
    GrantLocalPathsParams, GrantLocalPathsResult, HelloParams, HelloResult, JsonRpcRequest,
    JsonRpcResponse, PROTOCOL_VERSION, PingResult, RequestId, RpcError, RpcMethod, RuntimeInfo,
    SessionId, ShutdownParams, SystemInfoResult, UtcTimestamp,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::BufReader,
    sync::mpsc,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, debug, info, info_span, warn};
use uuid::Uuid;

use crate::diagnostics::{HEARTBEAT_INTERVAL, SessionRecord};
use crate::events::DomainEventBus;
use crate::instance::InstanceGuard;
use crate::local_path::LocalPathAllowlist;
use crate::logs::{LogManager, default_retention};
use crate::process::ProcessManager;
use crate::rpc;
use crate::runtime_file::RuntimeFileGuard;
use crate::services::{CommandService, HostService, ProjectService, mutation_lock};
use crate::session::{self, ClientSession, OUTBOUND_CAPACITY, Outbound};
use crate::shell::ShellSessionManager;
use crate::ssh::{HostSecretStore, SftpSessionManager, SshSessionManager};
use crate::{
    AppPaths, CommandRepository, DaemonError, DaemonResult, HostRepository,
    NotifyChannelRepository, ProcessWatchRepository, ProjectRepository, RunRepository,
    SettingsRepository, SshKnownHostRepository, Storage, TerminalHistoryRepository, framing,
    transport,
};

const RUNTIME_SCHEMA_VERSION: u32 = 1;
const ACCEPT_FAILURE_LIMIT: u32 = 8;
const ACCEPT_BACKOFF_BASE: Duration = Duration::from_millis(50);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(2);
const CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECTION_ABORT_TIMEOUT: Duration = Duration::from_secs(2);
const SESSION_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a closing connection waits for requests it already accepted.
const IN_FLIGHT_DRAIN_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_RECONCILE_TIMEOUT: Duration = Duration::from_secs(5);

struct ServerState {
    token: String,
    _storage: Storage,
    projects: ProjectService,
    commands: CommandService,
    runs: ProcessManager,
    logs: LogManager,
    hosts: HostService,
    ssh: SshSessionManager,
    shell: ShellSessionManager,
    sftp: SftpSessionManager,
    local_paths: LocalPathAllowlist,
    settings: SettingsRepository,
    channels: NotifyChannelRepository,
    events: DomainEventBus,
    base_info: DaemonInfo,
    started: Instant,
    shutdown: CancellationToken,
    shutdown_force: AtomicBool,
    next_connection_id: AtomicU64,
}

impl ServerState {
    fn daemon_info(&self) -> DaemonInfo {
        let mut info = self.base_info.clone();
        info.uptime_ms = self
            .started
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        info
    }

    fn health(&self) -> DaemonHealth {
        DaemonHealth {
            state: if self.shutdown.is_cancelled() {
                DaemonHealthState::Stopping
            } else {
                DaemonHealthState::Ready
            },
            message: None,
        }
    }
}

/// Cloneable handle used by OS signal tasks to request a graceful shutdown.
#[derive(Clone)]
pub struct DaemonShutdown {
    token: CancellationToken,
}

impl DaemonShutdown {
    /// Signals the accept loop and all active client sessions to stop.
    pub fn request(&self) {
        self.token.cancel();
    }
}

/// A bound and published daemon server.
pub struct RunningDaemon {
    runtime_info: RuntimeInfo,
    shutdown: CancellationToken,
    join: Option<JoinHandle<DaemonResult<()>>>,
}

impl RunningDaemon {
    /// Acquires the per-user lock, binds IPC, publishes discovery data, and starts serving.
    pub async fn start(paths: AppPaths) -> DaemonResult<Self> {
        paths.prepare()?;
        let instance_guard = InstanceGuard::acquire(&paths)?;
        // Migrations must complete before the IPC endpoint becomes discoverable.
        let storage = Storage::open(paths.database_file())?;
        let events = DomainEventBus::default();
        let mutations = mutation_lock();
        let project_repository = ProjectRepository::new(storage.clone());
        let command_repository = CommandRepository::new(storage.clone());
        let run_repository = RunRepository::new(storage.clone());
        let settings_repository = SettingsRepository::new(storage.clone());
        let retention = settings_repository
            .get()
            .await?
            .map(|settings| settings.log_retention)
            .unwrap_or_else(default_retention);
        let logs = LogManager::new(
            paths.log_directory().to_path_buf(),
            retention,
            events.clone(),
        )?;
        let projects = ProjectService::new(
            project_repository.clone(),
            command_repository.clone(),
            events.clone(),
            mutations.clone(),
        );
        let commands = CommandService::new(
            command_repository.clone(),
            project_repository.clone(),
            events.clone(),
            mutations.clone(),
        );
        let host_repository = HostRepository::new(storage.clone());
        let known_host_repository = SshKnownHostRepository::new(storage.clone());
        let secrets = HostSecretStore::new();
        let hosts = HostService::new(
            host_repository.clone(),
            known_host_repository.clone(),
            secrets.clone(),
            mutations.clone(),
        );
        let history_repository = TerminalHistoryRepository::new(storage.clone());
        let watch_repository = ProcessWatchRepository::new(storage.clone());
        let channel_repository = NotifyChannelRepository::new(storage.clone());
        let ssh = SshSessionManager::new(
            host_repository.clone(),
            known_host_repository.clone(),
            secrets.clone(),
            history_repository,
            channel_repository.clone(),
            watch_repository,
            events.clone(),
        );
        let shell = ShellSessionManager::new(events.clone());
        let sftp = SftpSessionManager::new(
            host_repository,
            known_host_repository,
            secrets,
            events.clone(),
        );
        let event_bus = events.clone();
        let runs = ProcessManager::new(
            run_repository,
            command_repository,
            project_repository,
            settings_repository.clone(),
            events,
            logs.clone(),
            mutations,
        );
        let token = generate_token()?;
        let endpoint = transport::endpoint_for(&paths, &token);
        let listener = transport::LocalListener::bind(&endpoint)?;
        if let Err(error) = runs.initialize().await {
            runs.shutdown(true).await;
            logs.shutdown().await;
            transport::cleanup_endpoint(&endpoint);
            return Err(DaemonError::ProcessInitialization(error.to_string()));
        }
        let started_at = utc_now();

        let runtime_info = RuntimeInfo {
            schema_version: RUNTIME_SCHEMA_VERSION,
            protocol_version: PROTOCOL_VERSION,
            pid: std::process::id(),
            endpoint: endpoint.clone(),
            token: token.clone(),
            started_at: started_at.clone(),
        };

        let runtime_guard = match RuntimeFileGuard::publish(&paths, &runtime_info) {
            Ok(guard) => guard,
            Err(error) => {
                runs.shutdown(true).await;
                logs.shutdown().await;
                transport::cleanup_endpoint(&endpoint);
                return Err(error);
            }
        };
        // Detached on purpose, and only now that clients can discover the
        // daemon; see `spawn_autostarts`.
        drop(runs.spawn_autostarts());

        // Claimed only once startup can no longer fail, so a marker left open
        // always means the process died rather than declined to start.
        let session = SessionRecord::begin(&paths);

        let shutdown = CancellationToken::new();
        let state = Arc::new(ServerState {
            token,
            _storage: storage,
            projects,
            commands,
            runs,
            logs,
            hosts,
            ssh,
            shell,
            sftp,
            local_paths: LocalPathAllowlist::new(),
            settings: settings_repository,
            channels: channel_repository,
            events: event_bus,
            base_info: DaemonInfo {
                daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
                protocol_version: PROTOCOL_VERSION,
                pid: std::process::id(),
                started_at,
                uptime_ms: 0,
                database_path: paths.database_file().to_string_lossy().into_owned(),
                log_directory: paths.log_directory().to_string_lossy().into_owned(),
            },
            started: Instant::now(),
            shutdown: shutdown.clone(),
            shutdown_force: AtomicBool::new(false),
            next_connection_id: AtomicU64::new(1),
        });

        let join = tokio::spawn(serve(
            listener,
            endpoint,
            state,
            session,
            instance_guard,
            runtime_guard,
        ));

        Ok(Self {
            runtime_info,
            shutdown,
            join: Some(join),
        })
    }

    /// Returns the native discovery record. Callers must not expose its token to a WebView.
    pub fn runtime_info(&self) -> &RuntimeInfo {
        &self.runtime_info
    }

    /// Returns a cloneable graceful-shutdown handle.
    pub fn shutdown_handle(&self) -> DaemonShutdown {
        DaemonShutdown {
            token: self.shutdown.clone(),
        }
    }

    /// Requests shutdown and waits for connection and runtime-file cleanup.
    pub async fn shutdown(mut self) -> DaemonResult<()> {
        self.shutdown.cancel();
        self.join_server().await
    }

    /// Waits until an authenticated RPC or external handle requests shutdown.
    pub async fn wait(mut self) -> DaemonResult<()> {
        self.join_server().await
    }

    async fn join_server(&mut self) -> DaemonResult<()> {
        let join = self
            .join
            .take()
            .expect("daemon server task can only be joined once");
        join.await?
    }
}

impl Drop for RunningDaemon {
    fn drop(&mut self) {
        if self.join.is_some() {
            self.shutdown.cancel();
        }
    }
}

/// Source of inbound client connections, abstracted so the accept loop's
/// failure handling can be exercised without a real endpoint.
trait AcceptStream {
    type Stream;

    fn accept(&mut self) -> impl Future<Output = DaemonResult<Self::Stream>> + Send;
}

impl AcceptStream for transport::LocalListener {
    type Stream = transport::ServerStream;

    fn accept(&mut self) -> impl Future<Output = DaemonResult<Self::Stream>> + Send {
        transport::LocalListener::accept(self)
    }
}

/// How long the accept loop keeps retrying before it treats the endpoint as lost.
#[derive(Clone, Copy)]
struct AcceptPolicy {
    failure_limit: u32,
    backoff_base: Duration,
    backoff_max: Duration,
}

impl Default for AcceptPolicy {
    fn default() -> Self {
        Self {
            failure_limit: ACCEPT_FAILURE_LIMIT,
            backoff_base: ACCEPT_BACKOFF_BASE,
            backoff_max: ACCEPT_BACKOFF_MAX,
        }
    }
}

impl AcceptPolicy {
    fn backoff(&self, consecutive_failures: u32) -> Duration {
        let exponent = consecutive_failures.saturating_sub(1).min(16);
        self.backoff_base
            .saturating_mul(1_u32 << exponent)
            .min(self.backoff_max)
    }
}

/// Accepts clients until shutdown.
///
/// A single failed accept is transient far more often than it is fatal, so the
/// loop keeps serving the connections it already has and only gives up once
/// `failure_limit` attempts fail in a row. Backing off between attempts keeps a
/// persistent failure from spinning a core.
async fn accept_connections<L, F>(
    listener: &mut L,
    shutdown: &CancellationToken,
    policy: AcceptPolicy,
    mut on_connection: F,
) -> DaemonResult<()>
where
    L: AcceptStream,
    F: FnMut(L::Stream),
{
    let mut consecutive_failures = 0_u32;

    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => return Ok(()),
            accepted = listener.accept() => accepted,
        };

        match accepted {
            Ok(stream) => {
                consecutive_failures = 0;
                on_connection(stream);
            }
            Err(error) => {
                consecutive_failures += 1;
                if consecutive_failures >= policy.failure_limit {
                    warn!(
                        %error,
                        attempts = consecutive_failures,
                        "the IPC endpoint failed repeatedly; stopping the daemon"
                    );
                    return Err(error);
                }
                let backoff = policy.backoff(consecutive_failures);
                warn!(
                    %error,
                    attempts = consecutive_failures,
                    backoff_ms = backoff.as_millis(),
                    "accepting a client failed; retrying"
                );
                tokio::select! {
                    () = shutdown.cancelled() => return Ok(()),
                    () = sleep(backoff) => {}
                }
            }
        }
    }
}

async fn serve(
    mut listener: transport::LocalListener,
    endpoint: String,
    state: Arc<ServerState>,
    session: SessionRecord,
    _instance_guard: InstanceGuard,
    _runtime_guard: RuntimeFileGuard,
) -> DaemonResult<()> {
    info!(endpoint, "daemon IPC server is ready");
    // Outlives the shutdown token on purpose: a daemon that dies while stopping
    // managed processes is exactly the case the marker has to date correctly.
    let session = Arc::new(Mutex::new(session));
    let heartbeat = tokio::spawn(beat_session(Arc::clone(&session)));
    state.events.publish(DomainEvent::DaemonHealth {
        health: DaemonHealth {
            state: DaemonHealthState::Ready,
            message: None,
        },
    });
    let mut connections = JoinSet::new();

    let accept_result = accept_connections(
        &mut listener,
        &state.shutdown,
        AcceptPolicy::default(),
        |stream| {
            // Reap sessions that already ended; the set otherwise keeps one
            // entry per connection for the life of the daemon.
            while connections.try_join_next().is_some() {}
            let connection_id = state.next_connection_id.fetch_add(1, Ordering::Relaxed);
            let connection_state = Arc::clone(&state);
            connections.spawn(async move {
                if let Err(error) = handle_connection(stream, connection_state)
                    .instrument(info_span!("ipc_connection", connection_id))
                    .await
                {
                    debug!(%error, "client session ended with an error");
                }
            });
        },
    )
    .await;

    state.runs.begin_shutdown();
    // Best-effort: sessions still draining learn the daemon is going away.
    state.events.publish(DomainEvent::DaemonHealth {
        health: DaemonHealth {
            state: DaemonHealthState::Stopping,
            message: None,
        },
    });
    state.shutdown.cancel();
    let drained = timeout(CONNECTION_DRAIN_TIMEOUT, async {
        while let Some(result) = connections.join_next().await {
            if let Err(error) = result {
                warn!(%error, "client task panicked or was cancelled");
            }
        }
    })
    .await;
    if drained.is_err() {
        warn!("aborting client tasks that exceeded the shutdown timeout");
        connections.abort_all();
        if timeout(CONNECTION_ABORT_TIMEOUT, async {
            while connections.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            warn!("client task cancellation exceeded the abort timeout");
        }
    }
    // Dropping the JoinSet aborts any task that still has not reached a
    // cancellation point; there is no unbounded post-deadline drain.
    drop(connections);

    match timeout(SHUTDOWN_RECONCILE_TIMEOUT, state.runs.reconcile_ownerless()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            warn!(%error, "failed to reconcile ownerless runs during shutdown");
        }
        Err(_) => warn!("ownerless run reconciliation exceeded the shutdown timeout"),
    }
    state
        .runs
        .shutdown(state.shutdown_force.load(Ordering::Acquire))
        .await;
    state.ssh.shutdown().await;
    state.shell.shutdown().await;
    state.sftp.shutdown().await;
    state.logs.shutdown().await;
    transport::cleanup_endpoint(&endpoint);
    heartbeat.abort();
    let _ = heartbeat.await;
    lock(&session).end(match &accept_result {
        Ok(()) => "orderly shutdown".to_owned(),
        Err(error) => format!("the accept loop stopped with an error: {error}"),
    });
    info!("daemon IPC server stopped");
    accept_result
}

/// Keeps the session marker's last-known-alive time current until aborted.
async fn beat_session(session: Arc<Mutex<SessionRecord>>) {
    loop {
        sleep(HEARTBEAT_INTERVAL).await;
        lock(&session).heartbeat();
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn handle_connection(
    stream: transport::ServerStream,
    state: Arc<ServerState>,
) -> DaemonResult<()> {
    let (read_half, write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let (outbound, outbound_receiver) = mpsc::channel::<Outbound>(OUTBOUND_CAPACITY);
    let writer = tokio::spawn(session::write_outbound(write_half, outbound_receiver));
    let client = ClientSession::new();
    let pump_shutdown = CancellationToken::new();
    let pump = tokio::spawn(session::pump_events(
        state.events.subscribe(),
        client.registry(),
        outbound.clone(),
        pump_shutdown.clone(),
    ));

    let result = read_requests(&mut reader, &outbound, &client, &state).await;

    // Per-client teardown never touches other sessions or the shared bus.
    pump_shutdown.cancel();
    drop(outbound);
    if timeout(SESSION_DRAIN_TIMEOUT, writer).await.is_err() {
        debug!("outbound writer did not drain before the session deadline");
    }
    if timeout(SESSION_DRAIN_TIMEOUT, pump).await.is_err() {
        debug!("event pump did not stop before the session deadline");
    }
    result
}

async fn read_requests<R>(
    reader: &mut R,
    outbound: &mpsc::Sender<Outbound>,
    client: &ClientSession,
    state: &Arc<ServerState>,
) -> DaemonResult<()>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let mut authenticated = false;
    // Requests that may wait on a remote host run here, off the read loop, so
    // a slow `ssh.processInspect` never holds up the keystrokes behind it.
    let mut in_flight = JoinSet::new();

    loop {
        let frame_result = tokio::select! {
            () = state.shutdown.cancelled() => break,
            result = framing::read_frame(reader) => result,
        };

        let frame = match frame_result {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(DaemonError::FrameTooLarge(limit)) => {
                let response = JsonRpcResponse::<Value>::failure(
                    None,
                    RpcError::new(ErrorCode::InvalidRequest, "IPC frame is too large")
                        .with_data(json!({ "maxBytes": limit })),
                );
                let _ = outbound.send(Outbound::Response(Box::new(response))).await;
                let _ = outbound.send(Outbound::Close).await;
                break;
            }
            Err(DaemonError::UnterminatedFrame) => {
                let response = JsonRpcResponse::<Value>::failure(
                    None,
                    RpcError::new(ErrorCode::ParseError, "unterminated NDJSON frame"),
                );
                let _ = outbound.send(Outbound::Response(Box::new(response))).await;
                let _ = outbound.send(Outbound::Close).await;
                break;
            }
            Err(DaemonError::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::UnexpectedEof
                ) =>
            {
                break;
            }
            Err(error) => return Err(error),
        };

        let request = match parse_frame(&frame) {
            Ok(request) => request,
            Err(dispatch) => {
                if outbound
                    .send(Outbound::Response(Box::new(dispatch.response)))
                    .await
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };

        // A JoinSet keeps every finished task until it is joined, so a long
        // session would otherwise hold one entry per request ever made.
        while in_flight.try_join_next().is_some() {}
        if authenticated && !runs_inline(request.method) {
            let state = Arc::clone(state);
            let outbound = outbound.clone();
            in_flight.spawn(async move {
                let dispatch = dispatch_service(request, &state).await;
                let _ = outbound
                    .send(Outbound::Response(Box::new(dispatch.response)))
                    .await;
            });
            continue;
        }

        let dispatch = dispatch_request(request, &mut authenticated, client, state).await;
        if outbound
            .send(Outbound::Response(Box::new(dispatch.response)))
            .await
            .is_err()
        {
            break;
        }
        for message in dispatch.follow_up {
            if outbound.send(message).await.is_err() {
                break;
            }
        }

        if dispatch.shutdown {
            // The acknowledgement is flushed before the daemon stops accepting.
            let _ = outbound.send(Outbound::Close).await;
            state.shutdown.cancel();
            break;
        }
    }

    // Requests already accepted still get to finish (and answer, if the
    // client is still there); a bounded wait keeps teardown from hanging.
    if !in_flight.is_empty()
        && timeout(IN_FLIGHT_DRAIN_TIMEOUT, async {
            while in_flight.join_next().await.is_some() {}
        })
        .await
        .is_err()
    {
        debug!("aborting requests that outlived their connection");
        in_flight.abort_all();
    }

    Ok(())
}

/// Whether `method` is answered on the connection task itself, in arrival
/// order, rather than as its own task.
///
/// Terminal input must not be reordered; `system.hello` gates everything
/// after it; the events methods mutate this client's subscription registry.
/// Everything else may wait on a remote host for seconds and answers whenever
/// it is done — the client matches responses by id, not by position.
fn runs_inline(method: RpcMethod) -> bool {
    matches!(
        method,
        RpcMethod::SystemHello
            | RpcMethod::SystemPing
            | RpcMethod::SystemInfo
            | RpcMethod::SystemShutdown
            | RpcMethod::EventsSubscribe
            | RpcMethod::EventsUnsubscribe
            | RpcMethod::SshWrite
            | RpcMethod::SshResize
            | RpcMethod::ShellWrite
            | RpcMethod::ShellResize
    )
}

struct Dispatch {
    response: JsonRpcResponse<Value>,
    follow_up: Vec<Outbound>,
    shutdown: bool,
}

/// A frame that decoded into a well-formed request for a known method.
struct ParsedRequest {
    id: RequestId,
    method: RpcMethod,
    params: Value,
}

fn parse_frame(frame: &[u8]) -> Result<ParsedRequest, Box<Dispatch>> {
    let value: Value = match serde_json::from_slice(frame) {
        Ok(value) => value,
        Err(error) => {
            return Err(Box::new(failure(
                None,
                RpcError::new(ErrorCode::ParseError, "invalid JSON")
                    .with_data(json!({ "reason": error.to_string() })),
            )));
        }
    };

    let request: JsonRpcRequest<Value> = match serde_json::from_value(value) {
        Ok(request) => request,
        Err(error) => {
            return Err(Box::new(failure(
                None,
                RpcError::new(ErrorCode::InvalidRequest, "invalid JSON-RPC request")
                    .with_data(json!({ "reason": error.to_string() })),
            )));
        }
    };

    let id = request.id;
    if request.jsonrpc != console_proto::JSON_RPC_VERSION {
        return Err(Box::new(failure(
            Some(id),
            RpcError::new(ErrorCode::InvalidRequest, "unsupported JSON-RPC version"),
        )));
    }

    let method = match request.method.parse::<RpcMethod>() {
        Ok(method) => method,
        Err(_) => {
            return Err(Box::new(failure(
                Some(id),
                RpcError::new(ErrorCode::MethodNotFound, "unknown RPC method"),
            )));
        }
    };

    Ok(ParsedRequest {
        id,
        method,
        params: request.params,
    })
}

/// Handles the session-level methods that need the connection's own state,
/// and hands everything else to [`dispatch_service`].
async fn dispatch_request(
    request: ParsedRequest,
    authenticated: &mut bool,
    client: &ClientSession,
    state: &ServerState,
) -> Dispatch {
    let id = request.id.clone();
    if !*authenticated && request.method != RpcMethod::SystemHello {
        return failure(
            Some(id),
            RpcError::new(
                ErrorCode::Unauthenticated,
                "system.hello must be called first",
            ),
        );
    }

    match request.method {
        RpcMethod::SystemHello => {
            if *authenticated {
                return failure(
                    Some(id),
                    RpcError::new(
                        ErrorCode::Conflict,
                        "client session is already authenticated",
                    ),
                );
            }
            let params = match parse_params::<HelloParams>(request.params, &id) {
                Ok(params) => params,
                Err(dispatch) => return *dispatch,
            };
            if !token_matches(&params.token, &state.token) {
                return failure(
                    Some(id),
                    RpcError::new(ErrorCode::Unauthenticated, "invalid daemon credential"),
                );
            }
            if params.protocol_version != PROTOCOL_VERSION {
                return failure(
                    Some(id),
                    RpcError::new(ErrorCode::IncompatibleProtocol, "protocol version mismatch")
                        .with_data(json!({
                            "expected": PROTOCOL_VERSION,
                            "received": params.protocol_version,
                        })),
                );
            }
            *authenticated = true;
            success(
                id,
                HelloResult {
                    protocol_version: PROTOCOL_VERSION,
                    daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
                    session_id: SessionId::new(Uuid::new_v4().to_string()),
                    // Every method the daemon dispatches; `dispatch_service`
                    // matches exhaustively, so the list cannot drift from it.
                    capabilities: RpcMethod::ALL
                        .iter()
                        .map(|method| method.as_str().to_owned())
                        .collect(),
                },
            )
        }
        RpcMethod::SystemShutdown => {
            let params = match parse_params::<ShutdownParams>(request.params, &id) {
                Ok(params) => params,
                Err(dispatch) => return *dispatch,
            };
            state
                .shutdown_force
                .fetch_or(params.force, Ordering::AcqRel);
            let mut dispatch = success(id, AckResult { accepted: true });
            dispatch.shutdown = true;
            dispatch
        }
        method @ (RpcMethod::EventsSubscribe | RpcMethod::EventsUnsubscribe) => {
            match rpc::events::dispatch(method, request.params, client, &state.health()) {
                Ok(dispatch) => {
                    let mut response = success(id, dispatch.result);
                    response.follow_up = dispatch.follow_up;
                    response
                }
                Err(error) => failure(Some(id), error),
            }
        }
        _ => dispatch_service(request, state).await,
    }
}

/// Answers a request that only needs shared daemon state. Runs either on the
/// connection task or, for methods that may block on a remote host, on its own.
async fn dispatch_service(request: ParsedRequest, state: &ServerState) -> Dispatch {
    let ParsedRequest { id, method, params } = request;
    match method {
        RpcMethod::SystemHello | RpcMethod::SystemShutdown => failure(
            Some(id),
            RpcError::new(
                ErrorCode::InternalError,
                "session method reached the service layer",
            ),
        ),
        RpcMethod::EventsSubscribe | RpcMethod::EventsUnsubscribe => failure(
            Some(id),
            RpcError::new(
                ErrorCode::InternalError,
                "events method reached the service layer",
            ),
        ),
        RpcMethod::SystemPing => {
            if let Err(dispatch) = parse_params::<EmptyParams>(params, &id) {
                return *dispatch;
            }
            success(
                id,
                PingResult {
                    server_time: utc_now(),
                },
            )
        }
        RpcMethod::SystemInfo => {
            if let Err(dispatch) = parse_params::<EmptyParams>(params, &id) {
                return *dispatch;
            }
            success(
                id,
                SystemInfoResult {
                    info: state.daemon_info(),
                },
            )
        }
        RpcMethod::SystemGrantLocalPaths => {
            let params = match parse_params::<GrantLocalPathsParams>(params, &id) {
                Ok(params) => params,
                Err(dispatch) => return *dispatch,
            };
            match state
                .local_paths
                .grant(&params.files, &params.dirs)
                .and_then(|granted| {
                    state.local_paths.grant_writable(&params.writable_files)?;
                    Ok(granted)
                }) {
                Ok((files, dirs)) => success(id, GrantLocalPathsResult { files, dirs }),
                Err(message) => failure(
                    Some(id),
                    RpcError::new(ErrorCode::Validation, message)
                        .with_data(json!({ "field": "paths" })),
                ),
            }
        }
        method @ (RpcMethod::ProjectsList
        | RpcMethod::ProjectsGet
        | RpcMethod::ProjectsCreate
        | RpcMethod::ProjectsUpdate
        | RpcMethod::ProjectsArchive
        | RpcMethod::ProjectsRestore
        | RpcMethod::ProjectsSetPinned
        | RpcMethod::ProjectsDelete) => {
            match rpc::projects::dispatch(method, params, &state.projects).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::CommandsList
        | RpcMethod::CommandsGet
        | RpcMethod::CommandsCreate
        | RpcMethod::CommandsUpdate
        | RpcMethod::CommandsDelete
        | RpcMethod::CommandsReorder
        | RpcMethod::CommandsDetect) => {
            match rpc::commands::dispatch(method, params, &state.commands, &state.logs).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::RunsList
        | RpcMethod::RunsGet
        | RpcMethod::RunsStart
        | RpcMethod::RunsStop
        | RpcMethod::RunsRestart) => match rpc::runs::dispatch(method, params, &state.runs).await {
            Ok(result) => success(id, result),
            Err(error) => failure(Some(id), error),
        },
        RpcMethod::LogsTail => {
            match rpc::logs::dispatch(method, params, &state.runs, &state.logs).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::HostsList
        | RpcMethod::HostsCreate
        | RpcMethod::HostsUpdate
        | RpcMethod::HostsDelete
        | RpcMethod::HostsForgetKey
        | RpcMethod::HostsRevealSecret) => {
            match rpc::hosts::dispatch(method, params, &state.hosts, &state.ssh, &state.sftp).await
            {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::SshOpen
        | RpcMethod::SshWrite
        | RpcMethod::SshResize
        | RpcMethod::SshClose
        | RpcMethod::SshList
        | RpcMethod::SshAttach
        | RpcMethod::SshMonitor
        | RpcMethod::SshProcesses
        | RpcMethod::SshConnections
        | RpcMethod::SshKillProcess
        | RpcMethod::SshProcessInspect
        | RpcMethod::SshProcessRestart
        | RpcMethod::SshContainerInspect
        | RpcMethod::SshContainerRestart
        | RpcMethod::SshProcessStop
        | RpcMethod::SshProcessReload
        | RpcMethod::SshContainerStop
        | RpcMethod::SshTailLog
        | RpcMethod::SshListPaths
        | RpcMethod::SshHistoryList
        | RpcMethod::SshHistoryRecord
        | RpcMethod::SshHistoryClear
        | RpcMethod::SshWatchProcess
        | RpcMethod::SshUnwatchProcess
        | RpcMethod::SshListProcessWatches) => {
            match rpc::ssh::dispatch(method, params, &state.ssh).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::NotifyListChannels
        | RpcMethod::NotifyCreateChannel
        | RpcMethod::NotifyUpdateChannel
        | RpcMethod::NotifyDeleteChannel) => {
            match rpc::notify::dispatch(method, params, &state.channels).await {
                Ok(result) => {
                    // Watches on connected hosts carry the old webhook until
                    // their conf is rewritten; do that now rather than at the
                    // next connect.
                    if method == RpcMethod::NotifyUpdateChannel {
                        state.ssh.resync_watches_on_live_hosts();
                    }
                    success(id, result)
                }
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::ShellOpen
        | RpcMethod::ShellWrite
        | RpcMethod::ShellResize
        | RpcMethod::ShellClose
        | RpcMethod::ShellList
        | RpcMethod::ShellAttach
        | RpcMethod::ShellRename) => {
            match rpc::shell::dispatch(method, params, &state.shell).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        method @ (RpcMethod::SftpOpen
        | RpcMethod::SftpSessions
        | RpcMethod::SftpList
        | RpcMethod::SftpRealpath
        | RpcMethod::SftpRead
        | RpcMethod::SftpWrite
        | RpcMethod::SftpUpload
        | RpcMethod::SftpDownload
        | RpcMethod::SftpPackUpload
        | RpcMethod::SftpPackDownload
        | RpcMethod::SftpDelete
        | RpcMethod::SftpCreate
        | RpcMethod::SftpRename
        | RpcMethod::SftpChmod
        | RpcMethod::SftpQuickDelete
        | RpcMethod::SftpCancelTransfer
        | RpcMethod::SftpClose) => {
            match rpc::sftp::dispatch(method, params, &state.sftp, &state.local_paths).await {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
        // Every protocol method is handled above; adding one to `RpcMethod`
        // intentionally breaks this match until the daemon implements it.
        method @ (RpcMethod::SettingsGet | RpcMethod::SettingsUpdate) => {
            match rpc::settings::dispatch(method, params, &state.settings, &state.logs, &state.runs)
                .await
            {
                Ok(result) => success(id, result),
                Err(error) => failure(Some(id), error),
            }
        }
    }
}

fn parse_params<T>(params: Value, id: &RequestId) -> Result<T, Box<Dispatch>>
where
    T: DeserializeOwned,
{
    serde_json::from_value(params).map_err(|error| {
        Box::new(failure(
            Some(id.clone()),
            RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
                .with_data(json!({ "reason": error.to_string() })),
        ))
    })
}

fn success<T>(id: RequestId, result: T) -> Dispatch
where
    T: Serialize,
{
    match serde_json::to_value(result) {
        Ok(result) => Dispatch {
            response: JsonRpcResponse::success(id, result),
            follow_up: Vec::new(),
            shutdown: false,
        },
        Err(error) => failure(
            Some(id),
            RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
                .with_data(json!({ "reason": error.to_string() })),
        ),
    }
}

fn failure(id: Option<RequestId>, error: RpcError) -> Dispatch {
    Dispatch {
        response: JsonRpcResponse::failure(id, error),
        follow_up: Vec::new(),
        shutdown: false,
    }
}

/// Compares the presented credential without returning early on the first
/// differing byte, so response timing does not leak a prefix of the token.
fn token_matches(presented: &str, expected: &str) -> bool {
    let presented = presented.as_bytes();
    let expected = expected.as_bytes();
    if presented.len() != expected.len() {
        return false;
    }
    presented
        .iter()
        .zip(expected)
        .fold(0_u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

fn generate_token() -> DaemonResult<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn utc_now() -> UtcTimestamp {
    let value = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .expect("the current UTC timestamp must be representable as RFC 3339");
    UtcTimestamp::new(value)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, VecDeque},
        fs,
        path::PathBuf,
        sync::atomic::AtomicUsize,
    };

    use console_proto::{
        ArchiveProjectParams, CommandId, CreateCommandParams, CreateProjectParams,
        DeleteCommandParams, DeleteProjectParams, DetectCommandsParams, EmptyParams, ExecutionMode,
        GetCommandParams, GetProjectParams, HelloParams, JsonRpcRequest, ListCommandsParams,
        ListProjectsParams, ProjectArchiveFilter, ProjectId, ProjectSort, ReorderCommandsParams,
        RestartPolicy, RpcMethod, ShutdownParams, UpdateCommandParams, UpdateProjectParams,
    };
    use serde::Serialize;
    use tokio::{
        io::{AsyncWriteExt, BufReader, ReadHalf, WriteHalf},
        time::{Duration, timeout},
    };

    use super::*;
    use crate::transport::{self, ClientStream};

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-daemon-test-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("test root should be created");
            Self(path)
        }

        fn paths(&self) -> AppPaths {
            AppPaths::from_root(&self.0)
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct TestClient {
        reader: BufReader<ReadHalf<ClientStream>>,
        writer: WriteHalf<ClientStream>,
    }

    impl TestClient {
        async fn connect(endpoint: &str) -> DaemonResult<Self> {
            let stream = transport::connect(endpoint).await?;
            let (read_half, write_half) = tokio::io::split(stream);
            Ok(Self {
                reader: BufReader::new(read_half),
                writer: write_half,
            })
        }

        async fn call<P>(&mut self, request: &JsonRpcRequest<P>) -> DaemonResult<Value>
        where
            P: Serialize,
        {
            framing::write_frame(&mut self.writer, request).await?;
            let frame = framing::read_frame(&mut self.reader)
                .await?
                .expect("server should return one response");
            Ok(serde_json::from_slice(&frame)?)
        }

        async fn hello(&mut self, token: &str) -> DaemonResult<Value> {
            self.call(&JsonRpcRequest::new(
                "hello",
                RpcMethod::SystemHello.as_str(),
                HelloParams {
                    protocol_version: PROTOCOL_VERSION,
                    client_version: "test".to_owned(),
                    token: token.to_owned(),
                },
            ))
            .await
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rejects_a_second_instance_and_cleans_runtime_file() {
        let root = TemporaryRoot::new();
        let paths = root.paths();
        let daemon = RunningDaemon::start(paths.clone())
            .await
            .expect("first daemon should start");
        assert!(paths.runtime_file().exists());

        let second = RunningDaemon::start(paths.clone()).await;
        assert!(matches!(second, Err(DaemonError::AlreadyRunning(_))));

        daemon.shutdown().await.expect("daemon should stop cleanly");
        assert!(!paths.runtime_file().exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn requires_authentication_before_ping() {
        let root = TemporaryRoot::new();
        let daemon = RunningDaemon::start(root.paths())
            .await
            .expect("daemon should start");
        let runtime = daemon.runtime_info().clone();
        let mut client = TestClient::connect(&runtime.endpoint)
            .await
            .expect("client should connect");

        let unauthenticated = client
            .call(&JsonRpcRequest::new(
                "ping-before-hello",
                RpcMethod::SystemPing.as_str(),
                EmptyParams {},
            ))
            .await
            .expect("server should respond");
        assert_eq!(
            unauthenticated["error"]["code"],
            ErrorCode::Unauthenticated.value()
        );

        let bad_hello = client
            .hello("wrong-token")
            .await
            .expect("server should respond");
        assert_eq!(
            bad_hello["error"]["code"],
            ErrorCode::Unauthenticated.value()
        );

        let hello = client
            .hello(&runtime.token)
            .await
            .expect("valid hello should work");
        assert_eq!(hello["result"]["protocolVersion"], PROTOCOL_VERSION);

        let ping = client
            .call(&JsonRpcRequest::new(
                "ping",
                RpcMethod::SystemPing.as_str(),
                EmptyParams {},
            ))
            .await
            .expect("ping should work");
        assert!(ping["result"]["serverTime"].is_string());

        daemon.shutdown().await.expect("daemon should stop");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn isolates_invalid_frames_and_concurrent_clients() {
        let root = TemporaryRoot::new();
        let daemon = RunningDaemon::start(root.paths())
            .await
            .expect("daemon should start");
        let runtime = daemon.runtime_info().clone();

        let stream = transport::connect(&runtime.endpoint)
            .await
            .expect("invalid client should connect");
        let (read_half, mut write_half) = tokio::io::split(stream);
        let mut reader = BufReader::new(read_half);
        write_half
            .write_all(b"{not-json}\n")
            .await
            .expect("invalid frame should be written");
        let response = framing::read_frame(&mut reader)
            .await
            .expect("server read should succeed")
            .expect("server should return an error");
        let response: Value = serde_json::from_slice(&response).expect("response should be JSON");
        assert_eq!(response["error"]["code"], ErrorCode::ParseError.value());

        let mut tasks = Vec::new();
        for index in 0..6 {
            let endpoint = runtime.endpoint.clone();
            let token = runtime.token.clone();
            tasks.push(tokio::spawn(async move {
                let mut client = TestClient::connect(&endpoint)
                    .await
                    .expect("concurrent client should connect");
                assert!(client.hello(&token).await.expect("hello")["result"].is_object());
                let ping = client
                    .call(&JsonRpcRequest::new(
                        format!("ping-{index}"),
                        RpcMethod::SystemPing.as_str(),
                        EmptyParams {},
                    ))
                    .await
                    .expect("ping should work");
                assert!(ping["result"]["serverTime"].is_string());
            }));
        }
        for task in tasks {
            task.await.expect("client task should complete");
        }

        daemon.shutdown().await.expect("daemon should stop");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn project_crud_rpc_validates_conflicts_and_lifecycle() {
        let root = TemporaryRoot::new();
        let project_directory = root.0.join("workspace");
        fs::create_dir_all(&project_directory).expect("project directory should be created");
        let daemon = RunningDaemon::start(root.paths())
            .await
            .expect("daemon should start");
        let runtime = daemon.runtime_info().clone();
        let mut client = TestClient::connect(&runtime.endpoint)
            .await
            .expect("client should connect");
        let hello = client
            .hello(&runtime.token)
            .await
            .expect("hello should work");
        assert!(
            hello["result"]["capabilities"]
                .as_array()
                .expect("capabilities should be an array")
                .iter()
                .any(|capability| capability == RpcMethod::ProjectsCreate.as_str())
        );

        let invalid = client
            .call(&JsonRpcRequest::new(
                "create-invalid",
                RpcMethod::ProjectsCreate.as_str(),
                CreateProjectParams {
                    name: "Invalid".to_owned(),
                    root_path: root.0.join("missing").to_string_lossy().into_owned(),
                    description: String::new(),
                    tags: Vec::new(),
                },
            ))
            .await
            .expect("invalid create should return an error");
        assert_eq!(invalid["error"]["code"], ErrorCode::Validation.value());
        assert_eq!(invalid["error"]["data"]["field"], "rootPath");

        let create_params = CreateProjectParams {
            name: "  Workspace  ".to_owned(),
            root_path: project_directory.to_string_lossy().into_owned(),
            description: "Primary project".to_owned(),
            tags: vec![" Rust ".to_owned(), "Desktop".to_owned()],
        };
        let created = client
            .call(&JsonRpcRequest::new(
                "create",
                RpcMethod::ProjectsCreate.as_str(),
                create_params.clone(),
            ))
            .await
            .expect("create should work");
        assert_eq!(created["result"]["project"]["name"], "Workspace");
        assert_eq!(created["result"]["project"]["tags"][0], "Rust");
        let project_id = created["result"]["project"]["id"]
            .as_str()
            .expect("project id should be a string")
            .to_owned();
        let project_id = ProjectId::new(project_id);

        let duplicate = client
            .call(&JsonRpcRequest::new(
                "create-duplicate",
                RpcMethod::ProjectsCreate.as_str(),
                CreateProjectParams {
                    name: "Duplicate".to_owned(),
                    ..create_params
                },
            ))
            .await
            .expect("duplicate create should return an error");
        assert_eq!(duplicate["error"]["code"], ErrorCode::Conflict.value());

        let fetched = client
            .call(&JsonRpcRequest::new(
                "get",
                RpcMethod::ProjectsGet.as_str(),
                GetProjectParams {
                    project_id: project_id.clone(),
                },
            ))
            .await
            .expect("get should work");
        let canonical_path = fetched["result"]["project"]["rootPath"]
            .as_str()
            .expect("root path should be a string")
            .to_owned();

        let updated = client
            .call(&JsonRpcRequest::new(
                "update",
                RpcMethod::ProjectsUpdate.as_str(),
                UpdateProjectParams {
                    project_id: project_id.clone(),
                    name: "Workspace Updated".to_owned(),
                    root_path: canonical_path,
                    description: "Updated description".to_owned(),
                    tags: vec!["desktop".to_owned(), "backend".to_owned()],
                },
            ))
            .await
            .expect("update should work");
        assert_eq!(updated["result"]["project"]["name"], "Workspace Updated");

        let listed = client
            .call(&JsonRpcRequest::new(
                "list",
                RpcMethod::ProjectsList.as_str(),
                ListProjectsParams {
                    query: Some("updated".to_owned()),
                    tags: vec!["DESKTOP".to_owned()],
                    archived: ProjectArchiveFilter::Active,
                    sort: ProjectSort::Name,
                    descending: false,
                    offset: 0,
                    limit: 20,
                },
            ))
            .await
            .expect("list should work");
        assert_eq!(listed["result"]["total"], 1);
        assert_eq!(listed["result"]["items"][0]["id"], project_id.as_str());

        let archived = client
            .call(&JsonRpcRequest::new(
                "archive",
                RpcMethod::ProjectsArchive.as_str(),
                ArchiveProjectParams {
                    project_id: project_id.clone(),
                },
            ))
            .await
            .expect("archive should work");
        assert_eq!(archived["result"]["project"]["archived"], true);

        let restored = client
            .call(&JsonRpcRequest::new(
                "restore",
                RpcMethod::ProjectsRestore.as_str(),
                ArchiveProjectParams {
                    project_id: project_id.clone(),
                },
            ))
            .await
            .expect("restore should work");
        assert_eq!(restored["result"]["project"]["archived"], false);

        let soft_deleted = client
            .call(&JsonRpcRequest::new(
                "soft-delete",
                RpcMethod::ProjectsDelete.as_str(),
                DeleteProjectParams {
                    project_id: project_id.clone(),
                    permanent: false,
                },
            ))
            .await
            .expect("soft delete should work");
        assert_eq!(soft_deleted["result"]["deleted"], false);

        let deleted = client
            .call(&JsonRpcRequest::new(
                "delete",
                RpcMethod::ProjectsDelete.as_str(),
                DeleteProjectParams {
                    project_id: project_id.clone(),
                    permanent: true,
                },
            ))
            .await
            .expect("permanent delete should work");
        assert_eq!(deleted["result"]["deleted"], true);

        let missing = client
            .call(&JsonRpcRequest::new(
                "get-missing",
                RpcMethod::ProjectsGet.as_str(),
                GetProjectParams { project_id },
            ))
            .await
            .expect("missing get should return an error");
        assert_eq!(missing["error"]["code"], ErrorCode::NotFound.value());

        daemon.shutdown().await.expect("daemon should stop");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn command_crud_rpc_validates_reorders_and_deletes() {
        let root = TemporaryRoot::new();
        let project_directory = root.0.join("command-workspace");
        let source_directory = project_directory.join("src");
        let outside_directory = root.0.join("outside");
        fs::create_dir_all(&source_directory).expect("source directory should be created");
        fs::create_dir_all(&outside_directory).expect("outside directory should be created");
        let daemon = RunningDaemon::start(root.paths())
            .await
            .expect("daemon should start");
        let runtime = daemon.runtime_info().clone();
        let mut client = TestClient::connect(&runtime.endpoint)
            .await
            .expect("client should connect");
        let hello = client
            .hello(&runtime.token)
            .await
            .expect("hello should work");
        assert!(
            hello["result"]["capabilities"]
                .as_array()
                .expect("capabilities should be an array")
                .iter()
                .any(|capability| capability == RpcMethod::CommandsCreate.as_str())
        );

        let project = client
            .call(&JsonRpcRequest::new(
                "create-command-project",
                RpcMethod::ProjectsCreate.as_str(),
                CreateProjectParams {
                    name: "Command Workspace".to_owned(),
                    root_path: project_directory.to_string_lossy().into_owned(),
                    description: String::new(),
                    tags: Vec::new(),
                },
            ))
            .await
            .expect("project create should work");
        let project_id = ProjectId::new(
            project["result"]["project"]["id"]
                .as_str()
                .expect("project id should be a string"),
        );

        let invalid_cwd = client
            .call(&JsonRpcRequest::new(
                "create-invalid-command",
                RpcMethod::CommandsCreate.as_str(),
                CreateCommandParams {
                    project_id: project_id.clone(),
                    name: "Invalid".to_owned(),
                    program: "cargo".to_owned(),
                    args: vec!["run".to_owned()],
                    cwd: Some("../outside".to_owned()),
                    env: BTreeMap::new(),
                    execution_mode: ExecutionMode::Direct,
                    autostart: false,
                    restart_policy: RestartPolicy::Never,
                    stop_timeout_ms: 5_000,
                },
            ))
            .await
            .expect("invalid cwd should return an error");
        assert_eq!(invalid_cwd["error"]["code"], ErrorCode::Validation.value());
        assert_eq!(invalid_cwd["error"]["data"]["field"], "cwd");

        let first_params = CreateCommandParams {
            project_id: project_id.clone(),
            name: "Dev Server".to_owned(),
            program: "cargo".to_owned(),
            args: vec!["run".to_owned(), "--bin".to_owned(), "server".to_owned()],
            cwd: Some("src".to_owned()),
            env: BTreeMap::from([("RUST_LOG".to_owned(), "info".to_owned())]),
            execution_mode: ExecutionMode::Direct,
            autostart: true,
            restart_policy: RestartPolicy::OnFailure,
            stop_timeout_ms: 8_000,
        };
        let first = client
            .call(&JsonRpcRequest::new(
                "create-first-command",
                RpcMethod::CommandsCreate.as_str(),
                first_params.clone(),
            ))
            .await
            .expect("first command should create");
        let first_id = CommandId::new(
            first["result"]["command"]["id"]
                .as_str()
                .expect("command id should be a string"),
        );
        assert_eq!(first["result"]["command"]["cwd"], "src");
        assert_eq!(first["result"]["command"]["sortOrder"], 0);

        let duplicate = client
            .call(&JsonRpcRequest::new(
                "create-duplicate-command",
                RpcMethod::CommandsCreate.as_str(),
                CreateCommandParams {
                    name: "dev server".to_owned(),
                    cwd: None,
                    ..first_params.clone()
                },
            ))
            .await
            .expect("duplicate command should return an error");
        assert_eq!(duplicate["error"]["code"], ErrorCode::Conflict.value());

        let second = client
            .call(&JsonRpcRequest::new(
                "create-second-command",
                RpcMethod::CommandsCreate.as_str(),
                CreateCommandParams {
                    name: "Tests".to_owned(),
                    args: vec!["test".to_owned()],
                    cwd: None,
                    autostart: false,
                    restart_policy: RestartPolicy::Never,
                    ..first_params
                },
            ))
            .await
            .expect("second command should create");
        let second_id = CommandId::new(
            second["result"]["command"]["id"]
                .as_str()
                .expect("command id should be a string"),
        );
        assert_eq!(second["result"]["command"]["sortOrder"], 1);

        let fetched = client
            .call(&JsonRpcRequest::new(
                "get-command",
                RpcMethod::CommandsGet.as_str(),
                GetCommandParams {
                    command_id: first_id.clone(),
                },
            ))
            .await
            .expect("command get should work");
        assert_eq!(fetched["result"]["command"]["name"], "Dev Server");

        let updated = client
            .call(&JsonRpcRequest::new(
                "update-command",
                RpcMethod::CommandsUpdate.as_str(),
                UpdateCommandParams {
                    command_id: first_id.clone(),
                    name: "Backend".to_owned(),
                    program: "cargo".to_owned(),
                    args: vec!["run".to_owned()],
                    cwd: None,
                    env: BTreeMap::new(),
                    execution_mode: ExecutionMode::Direct,
                    autostart: false,
                    restart_policy: RestartPolicy::Always,
                    stop_timeout_ms: 10_000,
                },
            ))
            .await
            .expect("command update should work");
        assert_eq!(updated["result"]["command"]["name"], "Backend");
        assert_eq!(updated["result"]["command"]["sortOrder"], 0);

        let reordered = client
            .call(&JsonRpcRequest::new(
                "reorder-commands",
                RpcMethod::CommandsReorder.as_str(),
                ReorderCommandsParams {
                    project_id: project_id.clone(),
                    command_ids: vec![second_id.clone(), first_id.clone()],
                },
            ))
            .await
            .expect("command reorder should work");
        assert_eq!(reordered["result"]["accepted"], true);

        let invalid_order = client
            .call(&JsonRpcRequest::new(
                "invalid-reorder-commands",
                RpcMethod::CommandsReorder.as_str(),
                ReorderCommandsParams {
                    project_id: project_id.clone(),
                    command_ids: vec![second_id.clone(), second_id.clone()],
                },
            ))
            .await
            .expect("invalid reorder should return an error");
        assert_eq!(
            invalid_order["error"]["code"],
            ErrorCode::Validation.value()
        );

        let listed = client
            .call(&JsonRpcRequest::new(
                "list-commands",
                RpcMethod::CommandsList.as_str(),
                ListCommandsParams {
                    project_id: project_id.clone(),
                },
            ))
            .await
            .expect("command list should work");
        assert_eq!(listed["result"]["items"][0]["id"], second_id.as_str());
        assert_eq!(listed["result"]["items"][1]["id"], first_id.as_str());

        // Suggestions are read from the project root on demand, so a manifest
        // written after the project was created still shows up.
        fs::write(
            project_directory.join("package.json"),
            r#"{ "scripts": { "dev": "vite" } }"#,
        )
        .expect("manifest should be written");
        let detected = client
            .call(&JsonRpcRequest::new(
                "detect-commands",
                RpcMethod::CommandsDetect.as_str(),
                DetectCommandsParams {
                    project_id: project_id.clone(),
                },
            ))
            .await
            .expect("command detection should work");
        assert_eq!(detected["result"]["items"][0]["name"], "dev");
        assert_eq!(detected["result"]["items"][0]["program"], "npm");
        assert_eq!(detected["result"]["items"][0]["source"], "package-json");

        let deleted = client
            .call(&JsonRpcRequest::new(
                "delete-command",
                RpcMethod::CommandsDelete.as_str(),
                DeleteCommandParams {
                    command_id: first_id.clone(),
                },
            ))
            .await
            .expect("command delete should work");
        assert_eq!(deleted["result"]["deleted"], true);
        let missing = client
            .call(&JsonRpcRequest::new(
                "get-deleted-command",
                RpcMethod::CommandsGet.as_str(),
                GetCommandParams {
                    command_id: first_id,
                },
            ))
            .await
            .expect("deleted command lookup should return an error");
        assert_eq!(missing["error"]["code"], ErrorCode::NotFound.value());

        daemon.shutdown().await.expect("daemon should stop");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn authenticated_shutdown_stops_the_server() {
        let root = TemporaryRoot::new();
        let paths = root.paths();
        let daemon = RunningDaemon::start(paths.clone())
            .await
            .expect("daemon should start");
        let runtime = daemon.runtime_info().clone();
        let mut client = TestClient::connect(&runtime.endpoint)
            .await
            .expect("client should connect");
        client
            .hello(&runtime.token)
            .await
            .expect("hello should work");

        let response = client
            .call(&JsonRpcRequest::new(
                "shutdown",
                RpcMethod::SystemShutdown.as_str(),
                ShutdownParams { force: false },
            ))
            .await
            .expect("shutdown should return an acknowledgement");
        assert_eq!(response["result"]["accepted"], true);

        timeout(Duration::from_secs(5), daemon.wait())
            .await
            .expect("daemon should stop before timeout")
            .expect("daemon should stop cleanly");
        assert!(!paths.runtime_file().exists());
    }

    #[derive(Clone, Copy)]
    enum ScriptedAccept {
        Ready,
        Fail,
    }

    struct ScriptedListener {
        script: VecDeque<ScriptedAccept>,
        attempts: Arc<AtomicUsize>,
    }

    impl ScriptedListener {
        fn new(
            script: impl IntoIterator<Item = ScriptedAccept>,
            attempts: Arc<AtomicUsize>,
        ) -> Self {
            Self {
                script: script.into_iter().collect(),
                attempts,
            }
        }
    }

    impl AcceptStream for ScriptedListener {
        type Stream = ();

        async fn accept(&mut self) -> DaemonResult<Self::Stream> {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            match self.script.pop_front() {
                Some(ScriptedAccept::Ready) => Ok(()),
                Some(ScriptedAccept::Fail) => Err(DaemonError::Io(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "transient accept failure",
                ))),
                // An exhausted script idles like an endpoint with no clients.
                None => std::future::pending().await,
            }
        }
    }

    fn fast_policy(failure_limit: u32) -> AcceptPolicy {
        AcceptPolicy {
            failure_limit,
            backoff_base: Duration::from_millis(1),
            backoff_max: Duration::from_millis(5),
        }
    }

    async fn wait_for(counter: &AtomicUsize, target: usize) {
        timeout(Duration::from_secs(10), async {
            while counter.load(Ordering::Relaxed) < target {
                sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the counter should reach the expected value");
    }

    #[test]
    fn accept_backoff_grows_and_stays_bounded() {
        let policy = AcceptPolicy::default();
        assert!(
            policy.failure_limit > 1,
            "one failed accept must not stop the daemon"
        );
        assert_eq!(policy.backoff(1), ACCEPT_BACKOFF_BASE);
        assert_eq!(policy.backoff(2), ACCEPT_BACKOFF_BASE * 2);
        assert_eq!(policy.backoff(policy.failure_limit), ACCEPT_BACKOFF_MAX);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn accept_loop_keeps_serving_after_transient_failures() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let mut listener = ScriptedListener::new(
            [
                ScriptedAccept::Fail,
                ScriptedAccept::Fail,
                ScriptedAccept::Fail,
                ScriptedAccept::Ready,
            ],
            Arc::clone(&attempts),
        );
        let shutdown = CancellationToken::new();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_connections = Arc::clone(&accepted);

        let (result, ()) = tokio::join!(
            accept_connections(&mut listener, &shutdown, fast_policy(8), move |()| {
                accepted_connections.fetch_add(1, Ordering::Relaxed);
            }),
            async {
                wait_for(&accepted, 1).await;
                shutdown.cancel();
            }
        );

        result.expect("transient failures must not stop the accept loop");
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert!(attempts.load(Ordering::Relaxed) >= 4);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_successful_accept_resets_the_failure_counter() {
        let attempts = Arc::new(AtomicUsize::new(0));
        // Four failures in total, but never enough in a row to reach the limit.
        let mut listener = ScriptedListener::new(
            [
                ScriptedAccept::Fail,
                ScriptedAccept::Fail,
                ScriptedAccept::Ready,
                ScriptedAccept::Fail,
                ScriptedAccept::Fail,
                ScriptedAccept::Ready,
            ],
            Arc::clone(&attempts),
        );
        let shutdown = CancellationToken::new();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_connections = Arc::clone(&accepted);

        let (result, ()) = tokio::join!(
            accept_connections(&mut listener, &shutdown, fast_policy(3), move |()| {
                accepted_connections.fetch_add(1, Ordering::Relaxed);
            }),
            async {
                wait_for(&accepted, 2).await;
                shutdown.cancel();
            }
        );

        result.expect("the loop should keep going while successes keep arriving");
        assert_eq!(accepted.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn accept_loop_stops_once_failures_reach_the_limit() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let mut listener = ScriptedListener::new([ScriptedAccept::Fail; 16], Arc::clone(&attempts));
        let shutdown = CancellationToken::new();

        let result = timeout(
            Duration::from_secs(10),
            accept_connections(&mut listener, &shutdown, fast_policy(4), |()| {
                panic!("a failing endpoint must not yield a connection");
            }),
        )
        .await
        .expect("the loop should stop without waiting for shutdown");

        assert!(matches!(result, Err(DaemonError::Io(_))));
        assert_eq!(attempts.load(Ordering::Relaxed), 4);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_interrupts_the_accept_backoff() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let mut listener = ScriptedListener::new([ScriptedAccept::Fail], Arc::clone(&attempts));
        let shutdown = CancellationToken::new();
        let policy = AcceptPolicy {
            failure_limit: 8,
            backoff_base: Duration::from_secs(30),
            backoff_max: Duration::from_secs(30),
        };
        let started = Instant::now();

        let (result, ()) = tokio::join!(
            accept_connections(&mut listener, &shutdown, policy, |()| {}),
            async {
                wait_for(&attempts, 1).await;
                shutdown.cancel();
            }
        );

        result.expect("shutdown during backoff should stop the loop cleanly");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "a pending backoff must not delay shutdown"
        );
    }
}
