//! SSH session RPC parameter decoding, result encoding, and error mapping.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    AckResult, AttachSshSessionParams, AttachSshSessionResult, ClearTerminalHistoryParams,
    CloseSshSessionParams, EmptyParams, ErrorCode, GetHostMonitorParams, HostMonitorResult,
    KillHostProcessParams, ListHostConnectionsParams, ListHostConnectionsResult,
    ListHostPathsParams, ListHostPathsResult, ListHostProcessesParams, ListHostProcessesResult,
    ListSshSessionsResult, ListTerminalHistoryParams, ListTerminalHistoryResult,
    OpenSshSessionParams, RecordTerminalHistoryParams, ResizeSshSessionParams, RpcError, RpcMethod,
    SshSessionResult, TerminalHistoryResult, WriteSshSessionParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::ssh::{SshError, SshSessionManager};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    manager: &SshSessionManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::SshOpen => {
            let params: OpenSshSessionParams = parse(params)?;
            if params.cols == 0 || params.rows == 0 {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "terminal dimensions must not be zero",
                )
                .with_data(json!({ "field": "cols" })));
            }
            let session = manager
                .open(&params.host_id, params.cols, params.rows)
                .await
                .map_err(map_error)?;
            serialize(SshSessionResult { session })
        }
        RpcMethod::SshWrite => {
            let params: WriteSshSessionParams = parse(params)?;
            let data = STANDARD.decode(&params.data_base64).map_err(|error| {
                RpcError::new(ErrorCode::Validation, "terminal input is not valid base64")
                    .with_data(json!({ "field": "dataBase64", "reason": error.to_string() }))
            })?;
            manager
                .write(&params.session_id, data)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshResize => {
            let params: ResizeSshSessionParams = parse(params)?;
            if params.cols == 0 || params.rows == 0 {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "terminal dimensions must not be zero",
                )
                .with_data(json!({ "field": "cols" })));
            }
            manager
                .resize(&params.session_id, params.cols, params.rows)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshClose => {
            let params: CloseSshSessionParams = parse(params)?;
            manager.close(&params.session_id).await.map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshList => {
            let _: EmptyParams = parse(params)?;
            serialize(ListSshSessionsResult {
                items: manager.list(),
            })
        }
        RpcMethod::SshAttach => {
            let params: AttachSshSessionParams = parse(params)?;
            let (session, chunks, first_available_seq, more) = manager
                .attach(&params.session_id, params.after_seq)
                .map_err(map_error)?;
            serialize(AttachSshSessionResult {
                session,
                chunks,
                first_available_seq,
                more,
            })
        }
        RpcMethod::SshMonitor => {
            let params: GetHostMonitorParams = parse(params)?;
            let snapshot = manager.monitor(&params.session_id).map_err(map_error)?;
            serialize(HostMonitorResult { snapshot })
        }
        RpcMethod::SshProcesses => {
            let params: ListHostProcessesParams = parse(params)?;
            let items = manager
                .processes(&params.session_id)
                .await
                .map_err(map_error)?;
            serialize(ListHostProcessesResult { items })
        }
        RpcMethod::SshConnections => {
            let params: ListHostConnectionsParams = parse(params)?;
            let items = manager
                .connections(&params.session_id)
                .await
                .map_err(map_error)?;
            serialize(ListHostConnectionsResult { items })
        }
        RpcMethod::SshKillProcess => {
            let params: KillHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            manager
                .kill_process(&params.session_id, params.pid, params.signal.as_deref())
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshListPaths => {
            let params: ListHostPathsParams = parse(params)?;
            if params.path.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "path must not be empty")
                        .with_data(json!({ "field": "path" })),
                );
            }
            let (path, entries) = manager
                .list_paths(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(ListHostPathsResult { path, entries })
        }
        RpcMethod::SshHistoryList => {
            let params: ListTerminalHistoryParams = parse(params)?;
            let items = manager
                .history_list(
                    &params.host_id,
                    params.kind,
                    params.query.as_deref(),
                    params.limit,
                )
                .await
                .map_err(map_error)?;
            serialize(ListTerminalHistoryResult { items })
        }
        RpcMethod::SshHistoryRecord => {
            let params: RecordTerminalHistoryParams = parse(params)?;
            let entry = manager
                .history_record(&params.host_id, params.kind, &params.value)
                .await
                .map_err(map_error)?;
            serialize(TerminalHistoryResult {
                entry: entry.ok_or_else(|| {
                    RpcError::new(ErrorCode::Validation, "history value is empty or too long")
                        .with_data(json!({ "field": "value" }))
                })?,
            })
        }
        RpcMethod::SshHistoryClear => {
            let params: ClearTerminalHistoryParams = parse(params)?;
            manager
                .history_clear(&params.host_id, params.kind)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not an SSH RPC",
        )),
    }
}

fn parse<T>(params: Value) -> Result<T, RpcError>
where
    T: DeserializeOwned,
{
    serde_json::from_value(params).map_err(|error| {
        RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn serialize<T>(result: T) -> Result<Value, RpcError>
where
    T: Serialize,
{
    serde_json::to_value(result).map_err(|error| {
        RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn map_error(error: SshError) -> RpcError {
    match error {
        SshError::HostNotFound(host_id) => RpcError::new(ErrorCode::NotFound, "host was not found")
            .with_data(json!({ "entity": "host", "hostId": host_id })),
        SshError::SessionNotFound(session_id) => {
            RpcError::new(ErrorCode::NotFound, "SSH session was not found")
                .with_data(json!({ "entity": "sshSession", "sessionId": session_id }))
        }
        SshError::SessionNotActive(session_id) => {
            RpcError::new(ErrorCode::SshFailure, "SSH session is no longer active")
                .with_data(json!({ "sessionId": session_id }))
        }
        SshError::MissingSecret => RpcError::new(
            ErrorCode::Validation,
            "no password is stored for this host; edit the host to add one",
        )
        .with_data(json!({ "field": "secret" })),
        SshError::InvalidKey(reason) => {
            RpcError::new(ErrorCode::Validation, "private key is unusable")
                .with_data(json!({ "field": "privateKeyPath", "reason": reason }))
        }
        SshError::AuthenticationFailed => {
            RpcError::new(ErrorCode::SshFailure, "SSH authentication failed")
        }
        SshError::Connect(reason) => RpcError::new(ErrorCode::SshFailure, "SSH connection failed")
            .with_data(json!({ "reason": reason })),
        SshError::Busy => RpcError::new(
            ErrorCode::SshFailure,
            "session input queue is full; retry shortly",
        ),
        SshError::Remote(reason) => RpcError::new(ErrorCode::SshFailure, "remote command failed")
            .with_data(json!({ "reason": reason })),
        SshError::Storage(_) => {
            RpcError::new(ErrorCode::StorageFailure, "SSH storage operation failed")
        }
        SshError::Secret(error) => {
            RpcError::new(ErrorCode::SshFailure, "credential store operation failed")
                .with_data(json!({ "reason": error.to_string() }))
        }
    }
}
