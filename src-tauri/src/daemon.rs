//! Tauri-managed daemon client: sidecar discovery, lifecycle and event bridging.

use std::{
    env,
    path::{Path, PathBuf},
    time::Duration,
};

use console_client::{ClientConfig, ClientError, ConnectionStatus, DaemonClient};
use console_proto::{AppPaths, RpcError, RpcMethod};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter as _, Manager as _, Runtime, State};
use tracing::{debug, warn};

/// WebView event carrying one daemon notification.
pub const DAEMON_EVENT: &str = "daemon-event";
/// WebView event carrying one connection status transition.
pub const DAEMON_STATUS_EVENT: &str = "daemon-status";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
const SIDECAR_NAME: &str = "project-console-daemon";
const TARGET_TRIPLE: &str = env!("PROJECT_CONSOLE_TARGET_TRIPLE");

/// Managed state holding the single shared daemon connection.
pub struct DaemonClientManager {
    client: DaemonClient,
}

impl DaemonClientManager {
    fn new(client: DaemonClient) -> Self {
        Self { client }
    }

    fn client(&self) -> &DaemonClient {
        &self.client
    }
}

/// Error shape returned to the WebView; mirrors the JSON-RPC error contract.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl From<ClientError> for CommandError {
    fn from(error: ClientError) -> Self {
        Self::from(error.to_rpc_error())
    }
}

impl From<RpcError> for CommandError {
    fn from(error: RpcError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            data: error.data,
        }
    }
}

impl CommandError {
    /// Reports a host-side failure that has no daemon error behind it.
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: console_proto::ErrorCode::InternalError.value(),
            message: message.into(),
            data: None,
        }
    }

    fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: console_proto::ErrorCode::ServerUnavailable.value(),
            message: message.into(),
            data: None,
        }
    }
}

/// Starts the managed client and bridges its streams into the WebView.
pub fn initialize<R: Runtime>(app: &AppHandle<R>) -> Result<(), ClientError> {
    let paths = AppPaths::discover()?;
    // The GUI never writes into the data directory; only discovery needs it.
    let mut config =
        ClientConfig::new(paths, env!("CARGO_PKG_VERSION")).with_request_timeout(REQUEST_TIMEOUT);
    match resolve_sidecar() {
        Some(program) => {
            debug!(program = %program.display(), "resolved daemon sidecar");
            config = config.with_daemon_program(program);
        }
        None => warn!("daemon sidecar binary was not found; automatic launch is disabled"),
    }

    // `setup` is synchronous on the UI thread. Enter the Tauri Tokio runtime so
    // the supervisor task is spawned onto its worker pool, then drop the guard.
    // `block_on(spawn)` is the wrong tool here: it only drives the spawn future
    // itself and is easy to mistake for "the supervisor ran to completion".
    let handle = tauri::async_runtime::handle();
    let _runtime = handle.inner().enter();
    let client = DaemonClient::spawn(config);
    drop(_runtime);
    forward_events(app.clone(), &client);
    forward_status(app.clone(), &client);
    app.manage(DaemonClientManager::new(client));
    Ok(())
}

fn forward_events<R: Runtime>(app: AppHandle<R>, client: &DaemonClient) {
    let mut events = client.subscribe_events();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(notification) => {
                    if let Err(error) = app.emit(DAEMON_EVENT, &notification) {
                        debug!(%error, "failed to forward a daemon notification");
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                    // The frontend reloads snapshots when it sees a gap report.
                    warn!(count, "the WebView bridge fell behind the daemon stream");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn forward_status<R: Runtime>(app: AppHandle<R>, client: &DaemonClient) {
    let mut statuses = client.subscribe_status();
    tauri::async_runtime::spawn(async move {
        loop {
            match statuses.recv().await {
                Ok(status) => {
                    if let Err(error) = app.emit(DAEMON_STATUS_EVENT, &status) {
                        debug!(%error, "failed to forward a connection status");
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

/// Locates the sidecar next to the executable, then in the dev sidecar folder.
fn resolve_sidecar() -> Option<PathBuf> {
    let suffix = env::consts::EXE_SUFFIX;
    let mut candidates = Vec::new();

    if let Ok(executable) = env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join(format!("{SIDECAR_NAME}{suffix}")));
            candidates.push(directory.join(format!("{SIDECAR_NAME}-{TARGET_TRIPLE}{suffix}")));
        }
    }

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    candidates.push(
        manifest
            .join("binaries")
            .join(format!("{SIDECAR_NAME}-{TARGET_TRIPLE}{suffix}")),
    );

    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// Asks the daemon to stop every managed process and exit.
///
/// Used by the tray, which has no WebView to route the RPC through.
pub async fn request_shutdown<R: Runtime>(app: &AppHandle<R>) -> Result<(), CommandError> {
    client_of(app)?
        .call(RpcMethod::SystemShutdown, json!({ "force": false }))
        .await
        .map(|_| ())
        .map_err(CommandError::from)
}

/// Resolves a project's root directory through the daemon.
///
/// The host never accepts a path from the WebView: only a directory the daemon
/// already has on file can be handed to the file manager or a terminal.
pub async fn project_root<R: Runtime>(
    app: &AppHandle<R>,
    project_id: &str,
) -> Result<PathBuf, CommandError> {
    let result = client_of(app)?
        .call(RpcMethod::ProjectsGet, json!({ "projectId": project_id }))
        .await
        .map_err(CommandError::from)?;
    result
        .get("project")
        .and_then(|project| project.get("rootPath"))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| CommandError::internal("the daemon returned a project without a root path"))
}

fn client_of<R: Runtime>(app: &AppHandle<R>) -> Result<DaemonClient, CommandError> {
    app.try_state::<DaemonClientManager>()
        .map(|manager| manager.client().clone())
        .ok_or_else(|| CommandError::unavailable("the daemon client was never initialized"))
}

/// Returns the current connection status without touching the daemon.
#[tauri::command]
pub fn daemon_status(manager: State<'_, DaemonClientManager>) -> ConnectionStatus {
    manager.client().status()
}

/// Retries discovery and connection immediately.
#[tauri::command]
pub fn daemon_reconnect(manager: State<'_, DaemonClientManager>) {
    manager.client().request_reconnect();
}

/// Performs one validated RPC on behalf of the WebView.
#[tauri::command]
pub async fn daemon_call(
    manager: State<'_, DaemonClientManager>,
    method: String,
    params: Value,
) -> Result<Value, CommandError> {
    // Every method string from the WebView is revalidated against the contract,
    // and the handshake stays unreachable so the session token never leaks.
    let method = method.parse::<RpcMethod>().map_err(|_| CommandError {
        code: console_proto::ErrorCode::MethodNotFound.value(),
        message: format!("unknown RPC method: {method}"),
        data: None,
    })?;
    if method == RpcMethod::SystemHello {
        return Err(CommandError {
            code: console_proto::ErrorCode::InvalidRequest.value(),
            message: "the daemon handshake is owned by the desktop host".to_owned(),
            data: None,
        });
    }
    let params = if params.is_null() {
        Value::Object(serde_json::Map::new())
    } else {
        params
    };
    manager
        .client()
        .call(method, params)
        .await
        .map_err(CommandError::from)
}
